from __future__ import annotations

import csv
import email
import io
import os
import zipfile
from datetime import UTC, datetime

import pytest
from fastapi import FastAPI
from fastapi.testclient import TestClient

from backend.app.api.routes import _parse_date, _render_eml, is_inline_preview
from backend.app.api.routes import router as api_router
from backend.app.pst import batch, cache, export, preview
from backend.app.pst.model import AttachmentSummary, MessageRecord, ThreadGroup
from backend.app.security import fetch_site_allowed, host_allowed, origin_allowed


def _zip(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, text in files.items():
            archive.writestr(name, text)
    return buffer.getvalue()


def test_docx_preview_reads_paragraphs() -> None:
    data = _zip(
        {
            "word/document.xml": (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                "<w:body><w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p>"
                "<w:p><w:r><w:t>Revenue</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>42</w:t></w:r></w:p>"
                "</w:body></w:document>"
            )
        }
    )
    text = preview.extract_text("report.docx", "application/octet-stream", data)
    assert text is not None
    assert "Quarterly report" in text
    assert "Revenue\t42" in text


def test_xlsx_preview_reads_shared_strings_and_numbers() -> None:
    data = _zip(
        {
            "xl/sharedStrings.xml": (
                '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                "<si><t>Name</t></si><si><t>Alice</t></si></sst>"
            ),
            "xl/worksheets/sheet2.xml": (
                '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                '<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>'
                "</sheetData></worksheet>"
            ),
            "xl/worksheets/sheet10.xml": (
                '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                '<sheetData><row r="2"><c r="A2"><v>7</v></c><c r="B2"><v>8</v></c></row>'
                "</sheetData></worksheet>"
            ),
        }
    )
    text = preview.extract_text("book.xlsx", "application/octet-stream", data)
    assert text is not None
    assert text.index("Name\tAlice") < text.index("7\t8")


def test_xlsx_preview_ignores_absurd_cell_references() -> None:
    data = _zip(
        {
            "xl/worksheets/sheet1.xml": (
                '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                '<sheetData><row r="1"><c r="ZZZZZZZ1"><v>1</v></c></row>'
                '<row r="2"><c r="A2"><v>2</v></c></row></sheetData></worksheet>'
            )
        }
    )
    text = preview.extract_text("wide.xlsx", "application/octet-stream", data)
    assert text is not None
    assert "2" in text
    assert len(text) < 1_000


def test_large_attachment_preview_is_rejected() -> None:
    from types import SimpleNamespace

    from backend.app.api import routes

    class _Stub:
        def record(self, message_id: str):
            return SimpleNamespace(
                attachments=[
                    AttachmentSummary(
                        id="a0",
                        name="huge.pdf",
                        size=routes.MAX_PREVIEW_BYTES + 1,
                        mime_type="application/pdf",
                        content_id="",
                        inline=False,
                    )
                ]
            )

    app = FastAPI()
    app.state.archive = _Stub()
    app.include_router(api_router)
    response = TestClient(app).get("/api/messages/m1/attachments/a0/preview")
    assert response.status_code == 413


def test_office_preview_route_reads_a_generated_workbook() -> None:
    data = _zip(
        {
            "xl/sharedStrings.xml": (
                '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                "<si><t>Name</t></si><si><t>Alice</t></si></sst>"
            ),
            "xl/worksheets/sheet1.xml": (
                '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                '<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c>'
                '<c r="B1" t="s"><v>1</v></c></row></sheetData></worksheet>'
            ),
        }
    )

    class _StubArchive:
        def record(self, message_id: str):
            from types import SimpleNamespace

            return SimpleNamespace(
                attachments=[
                    AttachmentSummary(
                        id="a0",
                        name="book.xlsx",
                        size=len(data),
                        mime_type="application/octet-stream",
                        content_id="",
                        inline=False,
                    )
                ]
            )

        def attachment(self, message_id: str, attachment_id: str):
            return ("book.xlsx", "application/octet-stream", data)

    app = FastAPI()
    app.state.archive = _StubArchive()
    app.include_router(api_router)
    response = TestClient(app).get("/api/messages/m1/attachments/a0/preview")
    assert response.status_code == 200
    assert "Name\tAlice" in response.json()["text"]


def test_xlsx_preview_stops_at_the_cell_budget(monkeypatch) -> None:
    monkeypatch.setattr(preview, "MAX_CELLS", 2)
    data = _zip(
        {
            "xl/worksheets/sheet1.xml": (
                '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                '<sheetData><row r="1"><c r="A1"><v>1</v></c></row>'
                '<row r="2"><c r="A2"><v>2</v></c></row>'
                '<row r="3"><c r="A3"><v>3</v></c></row></sheetData></worksheet>'
            )
        }
    )
    text = preview.extract_text("long.xlsx", "application/octet-stream", data)
    assert text is not None
    assert "1" in text
    assert "3" not in text


def test_pptx_preview_reads_slide_text() -> None:
    data = _zip(
        {
            "ppt/slides/slide1.xml": (
                '<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
                ' xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                "<a:t>Welcome</a:t><a:t>Agenda</a:t></p:sld>"
            ),
            "ppt/slides/slide2.xml": (
                '<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
                ' xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                "<a:t>Closing</a:t></p:sld>"
            ),
        }
    )
    text = preview.extract_text("deck.pptx", "application/octet-stream", data)
    assert text is not None
    assert "Slide 1" in text and "Welcome" in text
    assert "Slide 2" in text and "Closing" in text


def test_docx_preview_stops_at_the_paragraph_budget(monkeypatch) -> None:
    monkeypatch.setattr(preview, "MAX_PARAGRAPHS", 2)
    data = _zip(
        {
            "word/document.xml": (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                "<w:body><w:p><w:r><w:t>One</w:t></w:r></w:p>"
                "<w:p><w:r><w:t>Two</w:t></w:r></w:p>"
                "<w:p><w:r><w:t>Three</w:t></w:r></w:p></w:body></w:document>"
            )
        }
    )
    text = preview.extract_text("many.docx", "application/octet-stream", data)
    assert text is not None
    assert "One" in text and "Two" in text
    assert "Three" not in text


def test_pptx_preview_stops_at_the_slide_budget(monkeypatch) -> None:
    monkeypatch.setattr(preview, "MAX_SLIDES", 1)
    data = _zip(
        {
            "ppt/slides/slide1.xml": (
                '<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
                ' xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                "<a:t>First</a:t></p:sld>"
            ),
            "ppt/slides/slide2.xml": (
                '<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"'
                ' xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">'
                "<a:t>Second</a:t></p:sld>"
            ),
        }
    )
    text = preview.extract_text("deck.pptx", "application/octet-stream", data)
    assert text is not None
    assert "First" in text
    assert "Second" not in text


def test_preview_rejects_broken_and_unsupported_files() -> None:
    assert preview.extract_text("broken.docx", "application/octet-stream", b"not a zip") is None
    assert preview.extract_text("photo.png", "image/png", b"\x89PNG") is None


def test_preview_rejects_oversized_parts(monkeypatch) -> None:
    monkeypatch.setattr(preview, "MAX_PART_BYTES", 200)
    data = _zip(
        {
            "word/document.xml": (
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                "<w:body><w:p><w:r><w:t>" + "x" * 500 + "</w:t></w:r></w:p></w:body></w:document>"
            )
        }
    )
    assert preview.extract_text("big.docx", "application/octet-stream", data) is None


def test_preview_rejects_xml_entity_declarations() -> None:
    data = _zip(
        {
            "word/document.xml": (
                '<?xml version="1.0"?>'
                '<!DOCTYPE lolz [<!ENTITY lol "lol">]>'
                '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">'
                "<w:body><w:p><w:r><w:t>&lol;</w:t></w:r></w:p></w:body></w:document>"
            )
        }
    )
    assert preview.extract_text("bomb.docx", "application/octet-stream", data) is None


def test_svg_attachments_are_never_inline() -> None:
    assert is_inline_preview("image/png")
    assert is_inline_preview("image/svg+xml; charset=utf-8") is False
    assert is_inline_preview("text/html") is False
    assert is_inline_preview("application/pdf") is True


def test_office_kind_matches_mime_when_extension_is_missing() -> None:
    mime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    assert preview.office_kind("attachment", mime) == "xlsx"


def _record(**overrides) -> MessageRecord:
    values = {
        "id": "m1",
        "folder_id": "f1",
        "folder_path": "Inbox",
        "index": 0,
        "subject": "Quarterly report",
        "sender_name": "Alice",
        "sender_email": "alice@example.com",
        "to": ["Bob <bob@example.com>"],
        "cc": [],
        "sent_at": datetime(2026, 5, 5, 10, 0, tzinfo=UTC),
        "received_at": None,
        "is_read": True,
        "importance": "normal",
        "kind": "mail",
        "message_class": "IPM.Note",
        "size": 10,
        "has_attachments": True,
        "attachment_names": ["notes.txt"],
        "attachments": [],
        "conversation_key": "conv:1",
        "conversation_topic": "Quarterly report",
        "snippet": "Hello",
        "search_text": "quarterly report hello",
        "body_kind": "html",
        "internet_message_id": "m1@example.com",
    }
    values.update(overrides)
    return MessageRecord(**values)


@pytest.mark.skipif(os.name == "nt", reason="POSIX permission bits")
def test_cache_and_data_dirs_are_owner_only(tmp_path, monkeypatch) -> None:
    monkeypatch.setenv("PST_DATA_DIR", str(tmp_path / "state"))
    archive = tmp_path / "archive.pst"
    archive.write_bytes(b"not a real pst")
    cache.save(archive, [_record()])
    cache_file = cache._cache_file(archive)
    assert oct(cache_file.stat().st_mode & 0o777) == "0o600"
    assert oct((tmp_path / "state").stat().st_mode & 0o777) == "0o700"


def test_csv_export_neutralizes_formula_cells() -> None:
    raw = batch.build_csv([_record(subject="=1+1", sender_name="+cmd", folder_path="@folder")])
    rows = list(csv.reader(io.StringIO(raw.decode("utf-8-sig"))))
    assert rows[1][1] == "'@folder"
    assert rows[1][2] == "'=1+1"
    assert rows[1][3] == "'+cmd"


def test_eml_sanitizes_crlf_headers_and_filenames() -> None:
    raw = export.build_eml(
        _record(subject="Hello\r\nBcc: evil@example.com", internet_message_id="x\r\ny"),
        "body",
        "",
        [("bad\r\nname.txt", "text/plain\r\nX: y", b"x", "")],
    )
    parsed = email.message_from_bytes(raw)
    assert "\r" not in parsed["Subject"]
    assert "\n" not in parsed["Subject"]
    assert "\r" not in parsed["Message-ID"]
    attachment = next(part for part in parsed.walk() if part.get_filename())
    assert "\r" not in attachment.get_filename()
    assert "\n" not in attachment.get_filename()
    assert attachment.get_content_type() == "application/octet-stream"


def test_content_disposition_and_media_type_reject_control_characters() -> None:
    header = export.content_disposition("inline", 'evil"\r\nX-Test 1')
    assert "\r" not in header
    assert "\n" not in header
    assert 'filename="evilX-Test 1"' in header
    assert export.media_type("text/plain\r\nX: y") == "application/octet-stream"
    assert export.media_type("IMAGE/PNG; name=x.png") == "image/png"


def test_ics_and_vcf_export_routes() -> None:
    appointment = _record(
        kind="appointment",
        subject="Planning",
        start_at=datetime(2026, 2, 2, 9, 0, tzinfo=UTC),
        end_at=datetime(2026, 2, 2, 10, 0, tzinfo=UTC),
    )
    contact = _record(
        kind="contact",
        subject="Alice",
        contact_name="Alice Smith",
        contact_email="alice@example.com",
    )

    class _Stub:
        def __init__(self, records):
            self.records = records

        def messages(self, *_args, **_kwargs):
            return self.records

        def folder(self, _folder_id):
            return None

    app = FastAPI()
    app.include_router(api_router)
    client = TestClient(app)

    app.state.archive = _Stub([appointment])
    calendar = client.get("/api/export?format=ics")
    assert calendar.status_code == 200
    assert calendar.headers["content-type"].startswith("text/calendar")
    assert "BEGIN:VEVENT" in calendar.text

    app.state.archive = _Stub([contact])
    cards = client.get("/api/export?format=vcf")
    assert cards.status_code == 200
    assert cards.headers["content-type"].startswith("text/vcard")
    assert "BEGIN:VCARD" in cards.text

    assert client.get("/api/export?format=nope").status_code == 400


def test_ics_export_contains_event_and_recurrence() -> None:
    record = _record(
        kind="appointment",
        message_class="IPM.Appointment",
        subject="Standup",
        start_at=datetime(2026, 1, 5, 9, 0, tzinfo=UTC),
        end_at=datetime(2026, 1, 5, 9, 30, tzinfo=UTC),
        location="Room 1",
        organizer="Alice <alice@example.com>",
        to=["Bob <bob@example.com>"],
        is_recurring=True,
        recurrence={
            "kind": "weekly",
            "interval": 2,
            "weekdays": [1],
            "month": None,
            "day": None,
            "effective": None,
            "until": "2026-03-30",
            "text": "every 2 weeks on Monday",
        },
    )
    text = export.build_ics([record])
    assert "BEGIN:VCALENDAR\r\n" in text
    assert "DTSTART:20260105T090000Z\r\n" in text
    assert "RRULE:FREQ=WEEKLY;BYDAY=MO;INTERVAL=2;UNTIL=20260330T235959Z" in text
    assert "ORGANIZER:mailto:alice@example.com" in text
    assert "ATTENDEE;ROLE=REQ-PARTICIPANT:mailto:bob@example.com" in text
    assert "END:VCALENDAR" in text


def test_ics_export_uses_date_values_for_all_day_events() -> None:
    record = _record(
        kind="appointment",
        subject="Holiday",
        start_at=datetime(2026, 11, 26, tzinfo=UTC),
        end_at=datetime(2026, 11, 27, tzinfo=UTC),
        is_all_day=True,
    )
    text = export.build_ics([record])
    assert "DTSTART;VALUE=DATE:20261126" in text
    assert "DTEND;VALUE=DATE:20261127" in text


def test_vcf_export_contains_contact_fields() -> None:
    record = _record(
        kind="contact",
        contact_name="Alice Smith",
        contact_email="alice@example.com",
        contact_phone="+1 555 0100",
        contact_mobile="+1 555 0101",
        contact_company="Example Corp",
        contact_title="Engineer",
        contact_department="Platform",
        contact_office="Building 1",
        contact_manager="Bob",
    )
    text = export.build_vcf([record])
    assert "BEGIN:VCARD\r\nVERSION:3.0" in text
    assert "FN:Alice Smith" in text
    assert "EMAIL;TYPE=INTERNET:alice@example.com" in text
    assert "TEL;TYPE=WORK,VOICE:+1 555 0100" in text
    assert "ORG:Example Corp" in text
    assert "END:VCARD" in text


def test_eml_zip_preserves_folder_paths() -> None:
    buffer = io.BytesIO()
    batch.write_eml_zip([_record(folder_path="Inbox/2026")], lambda _record: b"message", buffer)
    names = zipfile.ZipFile(buffer).namelist()
    assert names == ["Inbox/2026/Quarterly report.eml"]


def test_inline_attachments_are_not_counted_as_files() -> None:
    inline = AttachmentSummary(
        id="a0",
        name="logo.png",
        size=10,
        mime_type="image/png",
        content_id="logo",
        inline=True,
    )
    summary = _record(attachments=[inline], has_attachments=True).summary()
    assert summary["attachment_count"] == 0
    assert summary["inline_attachment_count"] == 1


def test_invalid_dates_are_rejected() -> None:
    from fastapi import HTTPException

    with pytest.raises(HTTPException) as error:
        _parse_date("not-a-date")
    assert error.value.status_code == 422


def test_build_eml_round_trips_headers_body_and_attachment() -> None:
    data = export.build_eml(
        _record(),
        "Hello there",
        "<p>Hello there</p>",
        [
            ("notes.txt", "text/plain", b"attached text", ""),
            ("logo.png", "image/png", b"\x89PNG", "<logo@example.com>"),
        ],
    )
    parsed = email.message_from_bytes(data)
    assert parsed["Subject"] == "Quarterly report"
    assert "alice@example.com" in parsed["From"]
    assert "bob@example.com" in parsed["To"]
    assert parsed["Message-ID"] == "<m1@example.com>"
    assert parsed.is_multipart()
    parts = [part.get_content_type() for part in parsed.walk()]
    assert "text/plain" in parts
    assert "text/html" in parts
    attachment = next(part for part in parsed.walk() if part.get_filename() == "notes.txt")
    assert attachment.get_payload(decode=True) == b"attached text"
    inline = next(part for part in parsed.walk() if part.get_filename() == "logo.png")
    assert inline["Content-ID"] == "<logo@example.com>"


def test_safe_filename_strips_path_and_reserved_characters() -> None:
    assert export.safe_filename('a/b\\c:d*e?f"g<h>i|j', "fallback") == "abcdefghij"
    assert export.safe_filename("   ", "fallback") == "fallback"
    assert len(export.safe_filename("x" * 300, "fallback")) == 120


def test_content_disposition_survives_unicode_names() -> None:
    header = export.content_disposition("attachment", "BOTP \u2013 Goal.xlsx")
    header.encode("latin-1")
    assert "filename*=UTF-8''BOTP%20%E2%80%93%20Goal.xlsx" in header


def test_origin_allowed_only_accepts_local_pages() -> None:
    assert origin_allowed(None)
    assert origin_allowed("http://localhost:5173")
    assert origin_allowed("http://127.0.0.1:8000")
    assert origin_allowed("http://[::1]:8000")
    assert not origin_allowed("https://evil.example")
    assert not origin_allowed("null")
    assert not origin_allowed("file://")
    assert host_allowed("127.0.0.1:8000")
    assert host_allowed("localhost:5173")
    assert host_allowed("[::1]:8000")
    assert not host_allowed("rebind.evil.example:8000")
    assert fetch_site_allowed(None)
    assert fetch_site_allowed("same-origin")
    assert not fetch_site_allowed("cross-site")


def test_cross_origin_requests_are_rejected() -> None:
    from backend.app.main import app

    client = TestClient(app)
    healthy = client.get("/api/health")
    assert healthy.status_code == 200
    assert "default-src 'self'" in healthy.headers["content-security-policy"]
    assert healthy.headers["x-content-type-options"] == "nosniff"
    same_origin = client.get("/api/health", headers={"Origin": "http://localhost:8000"})
    assert same_origin.status_code == 200
    blocked = client.get("/api/health", headers={"Origin": "https://evil.example"})
    assert blocked.status_code == 403
    rebind = client.get("/api/health", headers={"Host": "rebind.evil.example:8000"})
    assert rebind.status_code == 403
    cross_site = client.get("/api/health", headers={"Sec-Fetch-Site": "cross-site"})
    assert cross_site.status_code == 403


def test_thread_group_summary_handles_mixed_dated_and_undated_messages() -> None:
    dated = _record(id="m_dated", subject="Latest", sent_at=datetime(2026, 5, 5, 10, 0, tzinfo=UTC))
    undated = _record(id="m_undated", subject="Draft", sent_at=None, received_at=None)
    group = ThreadGroup(key="conv:1", subject="Latest", messages=[dated, undated])
    summary = group.summary()
    assert summary["message_count"] == 2
    assert summary["subject"] == "Latest"
    assert summary["message_ids"] == ["m_undated", "m_dated"]


def test_render_eml_preserves_attachments_and_quoted_body() -> None:
    class _StubArchive:
        def detail(self, message_id: str, *, for_export: bool = False) -> dict:
            return {
                "body_text": "Top reply",
                "quoted_text": "On Mon, Bob wrote:\n> Earlier",
                "body_html": "<p>Top reply</p>",
                "quoted_html": "<blockquote>Earlier</blockquote>",
                "attachments": [{"id": "a0", "name": "notes.txt", "mime_type": "text/plain"}],
            }

        def attachment(self, message_id: str, attachment_id: str):
            return ("notes.txt", "text/plain", b"attachment payload")

    record = _record(
        attachments=[
            AttachmentSummary(
                id="a0",
                name="notes.txt",
                size=18,
                mime_type="text/plain",
                content_id="cid-notes",
                inline=False,
            )
        ]
    )
    raw = _render_eml(_StubArchive(), record)  # type: ignore[arg-type]
    parsed = email.message_from_bytes(raw)
    plain_part = next(
        part
        for part in parsed.walk()
        if part.get_content_type() == "text/plain" and not part.get_filename()
    )
    html_part = next(part for part in parsed.walk() if part.get_content_type() == "text/html")
    file_part = next(part for part in parsed.walk() if part.get_filename() == "notes.txt")
    assert "Top reply" in plain_part.get_payload(decode=True).decode("utf-8")
    assert "Earlier" in plain_part.get_payload(decode=True).decode("utf-8")
    assert "<blockquote>Earlier</blockquote>" in html_part.get_payload(decode=True).decode("utf-8")
    assert file_part.get_payload(decode=True) == b"attachment payload"
    assert file_part["Content-ID"] == "<cid-notes>"


def test_truncated_or_wrong_shape_cache_is_ignored(tmp_path, monkeypatch):
    import gzip

    monkeypatch.setenv("PST_DATA_DIR", str(tmp_path / "data"))
    archive = tmp_path / "cache.pst"
    archive.write_bytes(b"placeholder")
    cache.save(archive, [_record()])
    target = cache._cache_file(archive)
    target.write_bytes(target.read_bytes()[:15])
    assert cache.load(archive) is None
    with gzip.open(target, "wt") as stream:
        stream.write("[]")
    assert cache.load(archive) is None


def test_eml_export_refuses_to_silently_drop_unreadable_attachments():
    from fastapi import HTTPException

    class BrokenAttachment:
        def detail(self, message_id, *, for_export=False):
            return {"body_text": "Hello", "attachments": [{"id": "a0"}]}

        def attachment(self, *args):
            return None

    with pytest.raises(HTTPException) as failure:
        _render_eml(BrokenAttachment(), _record())
    assert failure.value.status_code == 422


def test_eml_inline_cid_uses_multipart_related() -> None:
    raw = export.build_eml(
        _record(),
        "Hello inline",
        '<p>Hello <img src="cid:img1@example.com"></p>',
        [
            ("logo.png", "image/png", b"\x89PNG", "img1@example.com"),
            ("report.txt", "text/plain", b"hello", ""),
        ],
    )
    parsed = email.message_from_bytes(raw)
    assert parsed.get_content_type() == "multipart/mixed"
    related_parts = [p for p in parsed.walk() if p.get_content_type() == "multipart/related"]
    assert len(related_parts) == 1
    related_children = related_parts[0].get_payload()
    assert len(related_children) == 2
    assert related_children[0].get_content_type() == "text/html"
    inline_part = related_children[1]
    assert inline_part.get_content_disposition() == "inline"
    assert inline_part["Content-ID"] == "<img1@example.com>"
    top_attachments = [
        p
        for p in parsed.get_payload()
        if p.get_content_disposition() == "attachment"
    ]
    assert [p.get_filename() for p in top_attachments] == ["report.txt"]


def test_threads_and_messages_support_sort_orders(archive, client) -> None:
    resp_newest = client.get("/api/threads?sort=newest")
    resp_oldest = client.get("/api/threads?sort=oldest")
    resp_largest = client.get("/api/threads?sort=largest")
    assert resp_newest.status_code == 200
    assert resp_oldest.status_code == 200
    assert resp_largest.status_code == 200

    newest_ids = [item["key"] for item in resp_newest.json()["items"]]
    oldest_ids = [item["key"] for item in resp_oldest.json()["items"]]
    assert newest_ids == list(reversed(oldest_ids))

    msg_newest = client.get("/api/messages?kind=mail&sort=newest")
    msg_oldest = client.get("/api/messages?kind=mail&sort=oldest")
    msg_largest = client.get("/api/messages?kind=mail&sort=largest")
    assert msg_newest.status_code == 200
    assert msg_oldest.status_code == 200
    assert msg_largest.status_code == 200

    sizes = [item["size"] for item in msg_largest.json()["items"]]
    assert sizes == sorted(sizes, reverse=True)
    assert client.get("/api/threads?sort=invalid").status_code == 422


def test_unknown_api_route_returns_404_not_spa_html() -> None:
    from backend.app import main as app_main

    client = TestClient(app_main.app, base_url="http://127.0.0.1:8000")
    for path in ("/api", "/api/nonexistent-endpoint"):
        resp = client.get(path)
        assert resp.status_code == 404
        assert resp.headers.get("content-type", "").startswith("application/json")
        assert resp.json()["detail"].lower() == "not found"
