"""Archive-level tests that run against any readable PST/OST.

The bundled CC-BY-4.0 fixture is the default, so these tests run in CI without a
private mailbox. Set ``PST_PATH`` to point at another archive; assertions here
must stay independent of one archive's exact contents. Fixture-specific
assertions live in ``test_pst_fixture.py``.
"""

from __future__ import annotations

import csv
import email
import io
import mailbox
import re
import tempfile
import time
import zipfile
from datetime import datetime

import pytest

from backend.app.pst.reader import PstArchive


def _walk(folders: list[dict]):
    for folder in folders:
        yield folder
        yield from _walk(folder["children"])


def test_status_reports_a_clean_index(archive: PstArchive) -> None:
    status = archive.status()
    assert status["open"] is True
    assert status["error"] is None
    assert status["indexed"] == status["total"] == status["counts"]["all"]
    kinds = sum(
        status["counts"][kind]
        for kind in ("mail", "meeting", "appointment", "contact", "task", "note", "other")
    )
    assert kinds == status["counts"]["all"]
    assert status["counts"]["threads"] <= status["counts"]["mail"] + status["counts"]["meeting"]


def test_folder_counts_are_consistent(archive: PstArchive) -> None:
    folders = list(_walk(archive.folder_tree()))
    assert folders
    for folder in folders:
        assert folder["message_count"] >= sum(folder["kind_counts"].values())
        assert 0 <= folder["unread_count"] <= folder["message_count"]


def test_folder_filter_returns_its_subtree(archive: PstArchive) -> None:
    folder = next((item for item in _walk(archive.folder_tree()) if item["message_count"]), None)
    if folder is None:
        pytest.skip("the archive has no indexed messages")
    expected = set(archive.descendant_ids(folder["id"]))
    items = archive.messages(folder_id=folder["id"])
    assert len(items) >= folder["message_count"]
    assert {item.folder_id for item in items} <= expected


def test_messages_and_threads_are_newest_first(archive: PstArchive) -> None:
    messages = archive.messages()
    assert messages
    dated = [item.sent_at or item.received_at for item in messages if item.sent_at or item.received_at]
    assert dated == sorted(dated, reverse=True)

    threads = archive.threads()
    thread_dates = [
        datetime.fromisoformat(item["latest_at"])
        for item in threads
        if item["latest_at"]
    ]
    assert thread_dates == sorted(thread_dates, reverse=True)
    assert sum(item["message_count"] for item in threads) <= len(messages)


def test_invalid_date_filters_are_rejected(client) -> None:
    for path in ("/api/threads?date_from=not-a-date", "/api/messages?date_to=2026-13-99"):
        response = client.get(path)
        assert response.status_code == 422


def test_search_finds_a_known_subject(archive: PstArchive) -> None:
    records = archive.messages(kinds={"mail", "meeting"})
    if not records:
        pytest.skip("the archive has no mail")
    record = next(
        (item for item in records if re.search(r"[A-Za-z]{4,}", item.subject)),
        None,
    )
    if record is None:
        pytest.skip("no subject has a searchable word")
    token = re.search(r"[A-Za-z]{4,}", record.subject).group(0)  # type: ignore[union-attr]
    assert any(item.id == record.id for item in archive.messages(query=token))
    assert archive.threads(query=token)


def test_date_filters_exclude_undated_items(archive: PstArchive) -> None:
    dated = sorted(
        item.sent_at or item.received_at
        for item in archive.messages()
        if item.sent_at or item.received_at
    )
    if len(dated) < 2:
        pytest.skip("not enough dated items")
    cutoff = dated[len(dated) // 2]
    assert cutoff is not None
    filtered = archive.messages(date_from=cutoff)
    assert filtered
    assert all(
        (item.sent_at or item.received_at) is not None
        and (item.sent_at or item.received_at) >= cutoff
        for item in filtered
    )


def test_reference_headers_link_replies(archive: PstArchive) -> None:
    records = archive.messages()
    with_references = [item for item in records if item.references]
    if not with_references:
        pytest.skip("the archive has no reference headers")
    by_message_id = {
        item.internet_message_id: item for item in records if item.internet_message_id
    }
    resolved = [
        item
        for item in with_references
        if any(reference in by_message_id for reference in item.references)
    ]
    if not resolved:
        pytest.skip("no reference points at a message in the archive")
    for item in resolved[:20]:
        parent = by_message_id[
            next(reference for reference in item.references if reference in by_message_id)
        ]
        assert item.conversation_key == parent.conversation_key


def test_second_open_uses_the_index_cache(archive: PstArchive, archive_file) -> None:
    first_counts = archive.status()["counts"]
    second = PstArchive()
    second.open(archive_file)
    try:
        second.start_index()
        deadline = time.time() + 180
        while second.status()["indexing"] and time.time() < deadline:
            time.sleep(0.05)
        status = second.status()
        assert status["cached"] is True
        assert status["counts"] == first_counts
    finally:
        second.close()


def test_eml_export_carries_headers_and_body(archive: PstArchive, client) -> None:
    record = next(
        (
            item
            for item in archive.messages()
            if item.kind in {"mail", "meeting"} and item.body_kind != "empty"
        ),
        None,
    )
    if record is None:
        pytest.skip("the archive has no readable mail")
    response = client.get(f"/api/messages/{record.id}/eml")
    assert response.status_code == 200
    assert response.headers["content-type"].startswith("message/rfc822")
    parsed = email.message_from_bytes(response.content)
    assert parsed["Subject"] == record.subject
    assert parsed.get_payload() is not None


def test_batch_exports_current_view(archive: PstArchive, client) -> None:
    total = len(archive.messages(kinds={"mail", "meeting"}))
    if total == 0:
        pytest.skip("the archive has no mail to export")

    index = client.get("/api/export?format=csv&limit=5")
    assert index.status_code == 200
    rows = list(csv.reader(io.StringIO(index.content.decode("utf-8-sig"))))
    assert rows[0][0] == "id"
    assert len(rows) == min(total, 5) + 1

    bundle_response = client.get("/api/export?format=eml-zip&limit=2")
    assert bundle_response.status_code == 200
    bundle = zipfile.ZipFile(io.BytesIO(bundle_response.content))
    names = bundle.namelist()
    assert len(names) == min(total, 2)
    assert all(name.endswith(".eml") for name in names)
    parsed = email.message_from_bytes(bundle.read(names[0]))
    assert parsed["Subject"]

    mbox_response = client.get("/api/export?format=mbox&limit=2")
    assert mbox_response.status_code == 200
    with tempfile.NamedTemporaryFile(suffix=".mbox") as temporary:
        temporary.write(mbox_response.content)
        temporary.flush()
        box = mailbox.mbox(temporary.name)
        assert len(box) == min(total, 2)
        assert box[0]["Subject"]
        box.close()


def test_attachment_content_and_zip(archive: PstArchive, client) -> None:
    record = attachment = None
    content = None
    for candidate in archive.messages():
        for item in candidate.attachments:
            result = archive.attachment(candidate.id, item.id)
            if result is not None:
                record, attachment, content = candidate, item, result
                break
        if record is not None:
            break
    if record is None or attachment is None or content is None:
        pytest.skip("the archive has no readable attachment")
    name, mime_type, data = content
    assert name == attachment.name
    assert mime_type == attachment.mime_type
    assert data

    response = client.get(f"/api/messages/{record.id}/attachments.zip")
    assert response.status_code == 200
    bundle = zipfile.ZipFile(io.BytesIO(response.content))
    assert bundle.namelist()


def test_office_preview_when_present(archive: PstArchive, client) -> None:
    candidates = [
        (item, attachment)
        for item in archive.messages()
        for attachment in item.attachments
        if attachment.name.lower().endswith((".xlsx", ".docx", ".pptx"))
    ]
    if not candidates:
        pytest.skip("the archive has no Office attachments")
    for item, attachment in candidates[:5]:
        response = client.get(f"/api/messages/{item.id}/attachments/{attachment.id}/preview")
        if response.status_code == 200:
            assert response.json()["text"].strip()
            return
    pytest.skip("no Office attachment produced a text preview")


def test_detail_html_is_sanitized(archive: PstArchive) -> None:
    record = next((item for item in archive.messages() if item.body_kind == "html"), None)
    if record is None:
        pytest.skip("the archive has no HTML bodies")
    detail = archive.detail(record.id)
    assert detail is not None
    html = detail["body_html"] + detail["quoted_html"]
    assert "<script" not in html.casefold()
    assert "javascript:" not in html.casefold()
    for source in re.findall(r'(?<!-)src="([^"]*)"', html):
        assert not re.match(r"\s*(?:https?:)?//", source, re.IGNORECASE), source


def test_non_mail_items_have_readable_details(archive: PstArchive) -> None:
    for kind in ("contact", "task", "note"):
        for item in archive.messages(kinds={kind})[:3]:
            detail = archive.detail(item.id)
            assert detail is not None
            assert "\x00" not in detail["body_text"]
