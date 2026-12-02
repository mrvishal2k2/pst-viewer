"""Assertions tied to the bundled public archive.

These only run when the default fixture is in use. Run them explicitly with:

    .venv/bin/python -m pytest backend/tests/test_pst_fixture.py -q
"""

from __future__ import annotations

import pytest

from backend.app.pst.reader import PstArchive


def _walk(folders: list[dict]):
    for folder in folders:
        yield folder
        yield from _walk(folder["children"])


@pytest.fixture(autouse=True)
def _require_bundled_fixture(uses_bundled_archive: bool) -> None:
    if not uses_bundled_archive:
        pytest.skip("fixture-specific assertions need the bundled libyal archive")


def test_fixture_indexes_two_welcome_messages(archive: PstArchive) -> None:
    status = archive.status()
    assert status["counts"]["all"] == 2
    assert status["counts"]["mail"] == 2
    assert status["counts"]["threads"] == 1
    assert status["indexed"] == status["total"] == 2
    assert status["warnings"] == 0


def test_fixture_folder_tree(archive: PstArchive) -> None:
    folders = {folder["path"]: folder for folder in _walk(archive.folder_tree())}
    assert {"Top of Personal Folders", "Inbox", "Recovered_Group2"} <= {
        folder["name"] for folder in folders.values()
    }
    inbox = folders["Top of Personal Folders/Inbox"]
    assert inbox["message_count"] == 1
    assert inbox["kind_counts"] == {"mail": 1}
    assert folders["Top of Personal Folders/Recovered_Group2"]["message_count"] == 1


def test_fixture_messages_share_a_conversation(archive: PstArchive) -> None:
    messages = archive.messages()
    assert len(messages) == 2
    assert {item.subject for item in messages} == {"Welcome to Microsoft Office Outlook 2003"}
    assert {item.sender_email for item in messages} == {"olteam@microsoft.com"}
    assert {item.conversation_key for item in messages} == {"conv:fcee07c012bddf21"}
    assert all(len(item.attachments) == 11 for item in messages)
    assert all(item.body_kind == "html" and "Outlook" in item.snippet for item in messages)
    assert all(
        detail is not None and "Outlook" in detail["body_text"]
        for detail in (archive.detail(item.id) for item in messages)
    )

    thread = archive.thread("conv:fcee07c012bddf21")
    assert len(thread) == 2


def test_fixture_search_results(archive: PstArchive) -> None:
    assert len(archive.threads(query="outlook")) == 1
    assert len(archive.messages(query="outlook")) == 2
    inbox = next(folder for folder in _walk(archive.folder_tree()) if folder["name"] == "Inbox")
    assert len(archive.messages(folder_id=inbox["id"])) == 1


def test_fixture_thread_and_attachment_routes(archive: PstArchive, client) -> None:
    response = client.get("/api/threads/conv:fcee07c012bddf21")
    assert response.status_code == 200
    payload = response.json()
    assert len(payload["messages"]) == 2

    record = archive.messages()[0]
    content = client.get(f"/api/messages/{record.id}/attachments/a0/content")
    assert content.status_code == 200
    assert content.content.startswith(b"\xff\xd8")

    download = client.get(f"/api/messages/{record.id}/attachments/a0/raw")
    assert download.status_code == 200
    assert download.headers["content-disposition"].startswith("attachment;")

    preview = client.get(f"/api/messages/{record.id}/attachments/a0/preview")
    assert preview.status_code == 415
