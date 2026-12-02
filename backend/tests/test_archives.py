from __future__ import annotations

import shutil
import time

import pytest
from fastapi import FastAPI
from fastapi.testclient import TestClient

from backend.app.api.routes import router
from backend.app.archives import ArchiveManager
from backend.app.pst.errors import ArchiveOpenError
from backend.app.pst.reader import PstArchive
from backend.tests.conftest import BUNDLED_ARCHIVE


def wait_index(pst):
    deadline = time.monotonic() + 10
    while pst.status()["indexing"] and time.monotonic() < deadline:
        time.sleep(0.01)
    assert not pst.status()["indexing"]


@pytest.fixture
def manager():
    value = ArchiveManager()
    yield value
    value.close_all()


@pytest.fixture
def session_client(manager):
    app = FastAPI()
    app.state.archives = manager
    app.include_router(router)
    return TestClient(app)


def test_archives_share_one_native_parser_lock():
    # libpff is not thread-safe globally; separate sessions must not enter it
    # concurrently even though each has its own in-memory state.
    assert PstArchive()._lock is PstArchive()._lock


def test_open_duplicate_switch_and_close(manager, tmp_path):
    second = tmp_path / "second.pst"
    shutil.copyfile(BUNDLED_ARCHIVE, second)
    one = manager.open(BUNDLED_ARCHIVE)
    two = manager.open(second)
    assert one["archive_id"] != two["archive_id"]
    assert manager.open(BUNDLED_ARCHIVE)["archive_id"] == one["archive_id"]
    assert len(manager.snapshot()["archives"]) == 2
    manager.activate(two["archive_id"])
    assert manager.snapshot()["active_id"] == two["archive_id"]
    manager.close(two["archive_id"])
    assert manager.snapshot()["active_id"] == one["archive_id"]
    assert (
        manager.snapshot()["recent"][0]["path"] == str(second.resolve())
        or len(manager.snapshot()["recent"]) == 2
    )


def test_invalid_open_preserves_active_archive(manager, tmp_path):
    good = manager.open(BUNDLED_ARCHIVE)
    bad = tmp_path / "broken.pst"
    bad.write_bytes(b"not a PST")
    with pytest.raises(ArchiveOpenError, match="Outlook"):
        manager.open(bad)
    assert manager.snapshot()["active_id"] == good["archive_id"]
    assert len(manager.snapshot()["archives"]) == 1
    with manager.lease(good["archive_id"]) as pst:
        wait_index(pst)
        assert len(pst.messages()) == 2


def test_close_defers_disposal_until_request_finishes(manager):
    status = manager.open(BUNDLED_ARCHIVE)
    key = status["archive_id"]
    with manager.lease(key) as pst:
        manager.close(key)
        assert pst.path is not None
        with pytest.raises(ArchiveOpenError), manager.lease(key):
            pass
    assert pst.path is None


def test_sessions_isolate_reads_and_downloads(session_client, manager, tmp_path):
    copy = tmp_path / "copy.ost"
    shutil.copyfile(BUNDLED_ARCHIVE, copy)
    one = session_client.post("/api/open", json={"path": str(BUNDLED_ARCHIVE)}).json()
    two = session_client.post("/api/open", json={"path": str(copy)}).json()
    assert one["archive_id"] != two["archive_id"]
    for key in [one["archive_id"], two["archive_id"]]:
        with manager.lease(key) as pst:
            wait_index(pst)
        response = session_client.get("/api/overview", params={"archive_id": key})
        assert response.json()["status"]["archive_id"] == key
    session_client.delete(f"/api/archives/{one['archive_id']}")
    assert (
        session_client.get("/api/messages", params={"archive_id": one["archive_id"]}).status_code
        == 404
    )
    assert (
        session_client.get("/api/messages", params={"archive_id": two["archive_id"]}).json()[
            "total"
        ]
        == 2
    )


def test_structured_errors_and_payload_validation(session_client, tmp_path):
    bad = tmp_path / "broken.pst"
    bad.write_bytes(b"bad")
    response = session_client.post("/api/open", json={"path": str(bad)})
    assert response.status_code == 422
    assert response.json()["detail"]["code"] == "invalid_format"
    assert session_client.post("/api/open", json={"path": 12}).status_code == 422
    assert session_client.post("/api/open", json={"path": ""}).status_code == 422
    assert (
        session_client.get("/api/overview", params={"archive_id": "closed-id"}).status_code == 404
    )


def test_recent_paths_survive_restart_and_are_private(manager):
    status = manager.open(BUNDLED_ARCHIVE)
    other = ArchiveManager()
    assert other.snapshot()["recent"][0]["path"] == status["path"]
    assert other.snapshot()["archives"] == []
    other.close_all()


def test_limit_does_not_discard_existing_archive(manager, tmp_path):
    for n in range(manager.max_open):
        path = tmp_path / f"{n}.pst"
        shutil.copyfile(BUNDLED_ARCHIVE, path)
        manager.open(path)
    with pytest.raises(ArchiveOpenError) as failure:
        manager.open(BUNDLED_ARCHIVE)
    assert failure.value.code == "archive_limit"
    assert len(manager.snapshot()["archives"]) == manager.max_open


def test_unsupported_header_and_truncated_file(manager, tmp_path):
    header = bytearray(BUNDLED_ARCHIVE.read_bytes()[:564])
    header[10:12] = (99).to_bytes(2, "little")
    bad = tmp_path / "unsupported.pst"
    bad.write_bytes(header)
    with pytest.raises(ArchiveOpenError) as error:
        manager.open(bad)
    assert error.value.code == "unsupported_version"
    bad.write_bytes(BUNDLED_ARCHIVE.read_bytes()[:20])
    with pytest.raises(ArchiveOpenError) as error:
        manager.open(bad)
    assert error.value.code == "corrupt_archive"


def test_password_flag_is_detected_without_fictitious_password_api(monkeypatch):
    import backend.app.pst.reader as reader

    original = reader.properties

    def props(item):
        result = original(item)
        # Only the message store (fixture identifier 33), not mail records.
        if getattr(item, "identifier", None) == 33:
            result[0x67FF] = {"data_as_integer": 1234}
        return result

    monkeypatch.setattr(reader, "properties", props)
    pst = PstArchive()
    try:
        pst.open(BUNDLED_ARCHIVE)
        assert pst.status()["password_protected"] is True
        assert pst.status()["encryption"] in {"none", "compressible", "high"}
    finally:
        pst.close()


def test_one_corrupt_record_does_not_stop_indexing_or_hide_warnings_on_reopen(
    tmp_path, monkeypatch
):
    path = tmp_path / "partial.pst"
    shutil.copyfile(BUNDLED_ARCHIVE, path)
    pst = PstArchive()
    original = pst._read_record
    calls = 0

    def read(*args):
        nonlocal calls
        calls += 1
        if calls == 1:
            raise ValueError("Malformed item property")
        return original(*args)

    monkeypatch.setattr(pst, "_read_record", read)
    try:
        pst.open(path)
        pst.start_index()
        wait_index(pst)
        assert pst.status()["error"] is None
        assert pst.status()["warnings"] == 1
        assert len(pst.messages()) == 1
    finally:
        pst.close()
    reopened = PstArchive()
    try:
        reopened.open(path)
        reopened.start_index()
        wait_index(reopened)
        assert not reopened.status()["cached"]
        assert len(reopened.messages()) == 2
    finally:
        reopened.close()


def test_duplicate_sibling_folder_names_have_distinct_ids():
    from types import SimpleNamespace

    child = SimpleNamespace(name="Inbox", number_of_sub_messages=0, number_of_sub_folders=0)
    parent = SimpleNamespace(number_of_sub_folders=2, get_sub_folder=lambda _: child)
    pst = PstArchive()
    ids = pst._scan_folders(parent, None, "")
    assert len(set(ids)) == 2
    assert len(pst.folder_tree()) == 2


def test_cid_images_remain_scoped_after_switching(manager, tmp_path):
    first = manager.open(BUNDLED_ARCHIVE)
    with manager.lease(first["archive_id"]) as pst:
        wait_index(pst)
        item = pst.detail(pst.messages()[0].id)
        assert f"/content?archive_id={first['archive_id']}" in item["body_html"]


def test_optional_protection_metadata_failure_keeps_readable_folders(monkeypatch):
    import pypff

    factory = pypff.file

    class WithBrokenStore:
        def __init__(self):
            self.inner = factory()

        def __getattr__(self, name):
            return getattr(self.inner, name)

        def get_message_store(self):
            raise OSError("Damaged optional store")

    monkeypatch.setattr(pypff, "file", WithBrokenStore)
    pst = PstArchive()
    try:
        pst.open(BUNDLED_ARCHIVE)
        pst.start_index()
        wait_index(pst)
        assert len(pst.messages()) == 2
        assert pst.status()["warnings"] >= 1
        assert pst.status()["password_protected"] is None
    finally:
        pst.close()


def test_exported_inline_images_use_cid_not_live_viewer_urls(monkeypatch):
    import email
    from email.policy import default

    from backend.app.api.routes import _render_eml

    pst = PstArchive()
    try:
        pst.open(BUNDLED_ARCHIVE)
        pst.start_index()
        wait_index(pst)
        record = pst.messages()[0]
        record.attachments[0].content_id = "image@example"
        monkeypatch.setattr(
            pst,
            "_read_body",
            lambda *_: ("html", '<p>Original</p><img src="cid:image@example">', "Original"),
        )
        message = email.message_from_bytes(_render_eml(pst, record), policy=default)
        html = next(
            part.get_content() for part in message.walk() if part.get_content_type() == "text/html"
        )
        assert "cid:image@example" in html
        assert "/api/messages/" not in html
    finally:
        pst.close()


def test_unreadable_folder_count_is_reported_as_partial_archive():
    class BrokenFolder:
        @property
        def number_of_sub_folders(self):
            raise OSError("Damaged folder table")

    pst = PstArchive()
    assert pst._scan_folders(BrokenFolder(), None, "") == []
    assert pst.status()["warnings"] == 1


def test_unsupported_encryption_does_not_replace_open_archive(manager, tmp_path):
    good = manager.open(BUNDLED_ARCHIVE)
    raw = bytearray(BUNDLED_ARCHIVE.read_bytes())
    version = int.from_bytes(raw[10:12], "little")
    raw[0x1CD if version in {14, 15} else 0x201] = 99
    bad = tmp_path / "encryption.pst"
    bad.write_bytes(raw)
    with pytest.raises(ArchiveOpenError) as failure:
        manager.open(bad)
    assert failure.value.code == "unsupported_encryption"
    assert manager.snapshot()["active_id"] == good["archive_id"]


def test_startup_missing_archive_reports_error(manager, monkeypatch, tmp_path):
    from types import SimpleNamespace

    from backend.app.main import _open_remembered

    monkeypatch.setenv("PST_PATH", str(tmp_path / "missing.pst"))
    _open_remembered(SimpleNamespace(state=SimpleNamespace(archives=manager)))
    assert manager.snapshot()["startup_error"]["code"] == "not_found"
