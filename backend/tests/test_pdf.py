from __future__ import annotations

import io

import pytest
from pypdf import PdfReader

from backend.app.pst import pdf


def detail(**overrides):
    return {
        "id": "m1",
        "subject": "Quarterly <report> & café",
        "kind": "mail",
        "folder_path": "Inbox",
        "sender_name": "Alice",
        "sender_email": "alice@example.com",
        "to": ["Bob <bob@example.com>"],
        "cc": [],
        "sent_at": "2026-11-17T10:00:00+00:00",
        "body_text": "First paragraph.\nSecond paragraph.",
        "quoted_text": "Earlier reply.",
        "attachments": [{"name": "report.xlsx", "size": 1234, "inline": False}],
        **overrides,
    }


def build(items):
    target = io.BytesIO()
    pdf.write_pdf(items, target, title="Mail export", archive_name="example.pst")
    target.seek(0)
    return PdfReader(target)


def test_pdf_contains_headers_body_quotes_and_attachment_inventory():
    reader = build([detail()])
    text = "\n".join(page.extract_text() for page in reader.pages)
    for value in [
        "Quarterly <report> & café",
        "alice@example.com",
        "bob@example.com",
        "First paragraph.",
        "Earlier reply.",
        "report.xlsx",
        "example.pst",
        "Inbox",
    ]:
        assert value in text
    assert reader.metadata.title == "Mail export"
    assert reader.trailer["/Root"].get("/OpenAction") is None
    assert reader.trailer["/Root"].get("/Names") is None


def test_pdf_paginates_long_unbroken_text_and_multiple_messages():
    reader = build(
        [detail(body_text=("Long line " * 90 + "\n") * 120), detail(subject="Last message")]
    )
    assert len(reader.pages) > 3
    assert "Last message" in reader.pages[-1].extract_text()
    assert "Page " in reader.pages[-1].extract_text()


def test_pdf_escapes_html_and_does_not_fetch_remote_resources(monkeypatch):
    def forbidden(*args, **kwargs):
        pytest.fail("PDF export must never fetch remote resources")

    monkeypatch.setattr("urllib.request.urlopen", forbidden)
    reader = build(
        [detail(body_text='<img src="https://tracker.example/pixel"> <script>alert(1)</script>')]
    )
    assert "<script>alert(1)</script>" in reader.pages[0].extract_text()
    assert not reader.pages[0].get("/Annots")


def test_pdf_unicode_names_and_body_are_preserved():
    reader = build([detail(subject="Résumé Ελληνικά Москва 中文", body_text="नमस्ते दुनिया")])
    text = "\n".join(page.extract_text() for page in reader.pages)
    assert "Résumé Ελληνικά Москва 中文" in text
    # HarfBuzz shaping changes glyph order, but the font must be embedded.
    assert all(
        font.get_object().get("/Subtype") != "/Type3"
        for font in reader.pages[0]["/Resources"]["/Font"].values()
    )


def test_pdf_includes_unavailable_notice_and_event_contact_fields():
    reader = build(
        [
            detail(unavailable=True, start_at="2026-11-17", location="Room 4"),
            detail(kind="contact", contact_name="Alice", contact_phone="123456"),
        ]
    )
    text = "\n".join(page.extract_text() for page in reader.pages)
    for value in ["unavailable", "Room 4", "123456"]:
        assert value in text


def test_pdf_rejects_large_exports_instead_of_silently_truncating(monkeypatch):
    monkeypatch.setattr(pdf, "MAX_ITEMS", 1)
    with pytest.raises(pdf.PdfLimitError):
        build([detail(), detail()])
    monkeypatch.setattr(pdf, "MAX_TEXT_CHARS", 20)
    with pytest.raises(pdf.PdfLimitError):
        build([detail(body_text="x" * 100)])


def test_pdf_message_conversation_and_filtered_routes(archive, client):
    record = archive.messages()[0]
    for route in [
        f"/api/messages/{record.id}/pdf",
        f"/api/threads/{record.conversation_key}/pdf",
        "/api/export?format=pdf&query=outlook",
    ]:
        response = client.get(route)
        assert response.status_code == 200, response.text[:300]
        assert response.headers["content-type"].startswith("application/pdf")
        assert ".pdf" in response.headers["content-disposition"]
        assert response.headers["cache-control"] == "no-store"
        reader = PdfReader(io.BytesIO(response.content))
        assert len(reader.pages) > 0
    assert client.get("/api/export?format=pdf&query=zzzzzz-no-match").status_code == 404
    assert client.get("/api/messages/missing/pdf").status_code == 404


def test_pdf_route_reports_limits_and_indexing_errors(archive, client, monkeypatch):
    monkeypatch.setattr(pdf, "MAX_ITEMS", 1)
    assert client.get("/api/export?format=pdf").status_code == 413
    assert client.get("/api/export?format=pdf&limit=1").status_code == 413
    monkeypatch.setattr(archive, "status", lambda: {"indexing": True})
    assert client.get("/api/export?format=pdf").status_code == 409


def test_pdf_task_progress_and_non_mail_metadata():
    reader = build(
        [
            detail(
                kind="task",
                subject="Audit dependency licenses",
                sender_name="Unknown sender",
                sender_email="",
                to=[],
                task_status="In progress",
                task_percent=60.0,
                task_owner="Bob Patel",
                organizer="Bob Patel",
            ),
            detail(
                kind="mail",
                subject="Self-addressed",
                sender_name="alice@example.com",
                sender_email="alice@example.com",
            ),
        ]
    )
    task_text = reader.pages[0].extract_text()
    assert "Progress: 60%" in task_text
    assert "6000%" not in task_text
    assert "Unknown sender" not in task_text
    assert "Owner: Bob Patel" in task_text
    assert "Organizer: Bob Patel" not in task_text

    mail_text = reader.pages[1].extract_text()
    assert "From: alice@example.com" in mail_text
    assert "alice@example.com alice@example.com" not in mail_text
