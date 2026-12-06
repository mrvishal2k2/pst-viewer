from __future__ import annotations

import csv
import email
import io
import time
import zipfile
from pathlib import Path

from fastapi import FastAPI
from fastapi.testclient import TestClient
from pypdf import PdfReader

from backend.app.api.routes import router
from backend.app.archives import ArchiveManager
from backend.app.pst.errors import validate_archive

SAMPLES = Path(__file__).resolve().parents[2] / "samples"


def _wait_index(manager: ArchiveManager, archive_id: str) -> dict:
    deadline = time.monotonic() + 15
    with manager.lease(archive_id) as pst:
        while pst.status()["indexing"] and time.monotonic() < deadline:
            time.sleep(0.01)
        status = pst.status()
        assert not status["indexing"]
        return status


def test_samples_exist_and_open_simultaneously_with_full_fidelity() -> None:
    expected = (
        "workplace-full.pst",
        "support-desk.pst",
        "offline-cache.ost",
        "feature-showcase.pst",
    )
    for name in expected:
        validate_archive(SAMPLES / name)

    manager = ArchiveManager()
    try:
        app = FastAPI()
        app.state.archives = manager
        app.include_router(router)
        client = TestClient(app)

        opened: dict[str, dict] = {}
        for name in expected:
            resp = client.post("/api/open", json={"path": str(SAMPLES / name)})
            assert resp.status_code == 200, resp.text
            payload = resp.json()
            aid = payload["archive_id"]
            assert aid
            opened[name] = _wait_index(manager, aid)

        snapshot = client.get("/api/archives").json()
        assert len(snapshot["archives"]) == 4
        assert snapshot["active_id"] == opened["feature-showcase.pst"]["archive_id"]

        # 1) workplace-full.pst: mail, threads, meeting, calendar, contacts, tasks, notes, attachments
        wp = opened["workplace-full.pst"]
        assert wp["warnings"] == 0
        assert wp["error"] is None
        assert wp["encryption"] == "none"
        assert wp["password_protected"] is False
        assert wp["counts"] == {
            "mail": 5,
            "meeting": 1,
            "appointment": 3,
            "contact": 2,
            "task": 2,
            "note": 2,
            "other": 0,
            "all": 15,
            "unread": 3,
            "threads": 4,
        }

        wp_id = wp["archive_id"]
        threads = client.get("/api/threads", params={"archive_id": wp_id}).json()
        assert threads["total"] == 4
        readiness = next(t for t in threads["items"] if t["subject"] == "Q4 Release Readiness")
        assert readiness["message_count"] == 3
        thread_detail = client.get(f"/api/threads/{readiness['key']}", params={"archive_id": wp_id}).json()
        assert len(thread_detail["messages"]) == 3
        assert any(m["quoted_html"] for m in thread_detail["messages"])
        assert any(m["cc"] for m in thread_detail["messages"])

        # Inline CID + downloadable PNG, PDF, CSV, JSON attachments
        kit_summary = next(
            m for m in client.get("/api/messages", params={"archive_id": wp_id, "kind": "mail"}).json()["items"]
            if m["subject"] == "Q4 Product Update & Launch Kit"
        )
        kit = client.get(f"/api/messages/{kit_summary['id']}", params={"archive_id": wp_id}).json()
        assert "/attachments/a0/content" in kit["body_html"]
        names = [att["name"] for att in kit["attachments"]]
        assert names == [
            "brand-badge.png",
            "roadmap-chart.png",
            "q4-brief.pdf",
            "launch-metrics.csv",
            "release-config.json",
        ]
        png_resp = client.get(f"/api/messages/{kit_summary['id']}/attachments/a1/content", params={"archive_id": wp_id})
        assert png_resp.status_code == 200
        assert png_resp.content.startswith(b"\x89PNG")
        pdf_resp = client.get(f"/api/messages/{kit_summary['id']}/attachments/a2/content", params={"archive_id": wp_id})
        assert pdf_resp.status_code == 200
        assert pdf_resp.content.startswith(b"%PDF")
        csv_resp = client.get(f"/api/messages/{kit_summary['id']}/attachments/a3/content", params={"archive_id": wp_id})
        assert csv_resp.status_code == 200
        assert csv_resp.headers["content-disposition"].startswith("inline;")
        assert b"mail-index" in csv_resp.content
        json_resp = client.get(f"/api/messages/{kit_summary['id']}/attachments/a4/content", params={"archive_id": wp_id})
        assert json_resp.status_code == 200
        assert json_resp.headers["content-disposition"].startswith("inline;")
        assert b"calendar-recurrence" in json_resp.content

        # Calendar: timed, all-day, and weekly recurring rule
        appts = client.get("/api/messages", params={"archive_id": wp_id, "kind": "appointment"}).json()["items"]
        assert len(appts) == 3
        assert any(a["is_all_day"] for a in appts)
        standup = next(a for a in appts if a["subject"] == "Platform Standup")
        assert standup["recurrence"]["kind"] == "weekly"
        assert standup["recurrence"]["weekdays"] == [1, 3]

        # Contacts, tasks, notes
        contacts = client.get("/api/messages", params={"archive_id": wp_id, "kind": "contact"}).json()["items"]
        assert len(contacts) == 2
        assert contacts[0]["contact_email"].endswith("@example.test")

        tasks = client.get("/api/messages", params={"archive_id": wp_id, "kind": "task"}).json()["items"]
        assert len(tasks) == 2
        assert {t["task_status"] for t in tasks} == {"In progress", "Complete"}

        notes = client.get("/api/messages", params={"archive_id": wp_id, "kind": "note"}).json()["items"]
        assert len(notes) == 2

        # 2) support-desk.pst: 7 emails, 4 threads, attachments & unread filters
        sd = opened["support-desk.pst"]
        assert sd["warnings"] == 0
        assert sd["error"] is None
        assert sd["counts"]["mail"] == 7
        assert sd["counts"]["threads"] == 4
        assert sd["counts"]["unread"] == 3

        # 3) offline-cache.ost: NDB_CRYPT_PERMUTE + legacy password flag
        ost = opened["offline-cache.ost"]
        assert ost["warnings"] == 0
        assert ost["error"] is None
        assert ost["encryption"] == "compressible"
        assert ost["password_protected"] is True
        assert ost["counts"]["mail"] == 3
        assert ost["counts"]["appointment"] == 1
        assert ost["counts"]["note"] == 1

        # 4) feature-showcase.pst: all-in-one showcase counts
        fs = opened["feature-showcase.pst"]
        assert fs["warnings"] == 0
        assert fs["error"] is None
        assert fs["encryption"] == "compressible"
        assert fs["password_protected"] is False
        assert fs["counts"] == {
            "mail": 20,
            "meeting": 3,
            "appointment": 6,
            "contact": 4,
            "task": 5,
            "note": 3,
            "other": 0,
            "all": 41,
            "unread": 7,
            "threads": 17,
        }
    finally:
        manager.close_all()


def _flatten_folders(nodes: list[dict]) -> dict[str, dict]:
    flat: dict[str, dict] = {}
    stack = list(nodes)
    while stack:
        node = stack.pop()
        flat[node["path"]] = node
        stack.extend(node.get("children", []))
    return flat


def test_feature_showcase_sample_covers_all_viewer_functions() -> None:
    sample_path = SAMPLES / "feature-showcase.pst"
    validate_archive(sample_path)

    manager = ArchiveManager()
    try:
        app = FastAPI()
        app.state.archives = manager
        app.include_router(router)
        client = TestClient(app)

        open_resp = client.post("/api/open", json={"path": str(sample_path)})
        assert open_resp.status_code == 200, open_resp.text
        aid = open_resp.json()["archive_id"]
        status = _wait_index(manager, aid)
        assert status["warnings"] == 0
        assert status["error"] is None
        assert status["encryption"] == "compressible"
        assert status["password_protected"] is False
        assert status["counts"] == {
            "mail": 20,
            "meeting": 3,
            "appointment": 6,
            "contact": 4,
            "task": 5,
            "note": 3,
            "other": 0,
            "all": 41,
            "unread": 7,
            "threads": 17,
        }

        # Folder hierarchy including empty folder and multi-level nesting
        folders = _flatten_folders(client.get("/api/folders", params={"archive_id": aid}).json())
        assert folders["Top of Personal Folders/Empty Folder"]["message_count"] == 0
        assert folders["Top of Personal Folders/Archive/2025"]["message_count"] == 1
        assert folders["Top of Personal Folders/Projects/2026 Rollout/Engineering"]["message_count"] == 2

        # Conversations: cross-folder References, subject-normalized fallback, meeting thread
        threads = client.get("/api/threads", params={"archive_id": aid}).json()
        assert threads["total"] == 17
        assert threads["message_total"] == 23

        mig_thread = next(
            t for t in threads["items"] if t["subject"] == "Zero-Downtime Migration Plan — Approved"
        )
        assert mig_thread["message_count"] == 4
        assert mig_thread["unread_count"] == 2
        assert mig_thread["important"] is True
        assert mig_thread["has_attachments"] is True
        mig_detail = client.get(f"/api/threads/{mig_thread['key']}", params={"archive_id": aid}).json()
        assert len(mig_detail["messages"]) == 4
        assert {m["folder_path"] for m in mig_detail["messages"]} == {
            "Top of Personal Folders/Inbox",
            "Top of Personal Folders/Sent Items",
            "Top of Personal Folders/Projects/2026 Rollout/Engineering",
        }
        assert sum(1 for m in mig_detail["messages"] if m["quoted_html"]) >= 2
        assert "X-Mailer: ExampleMail 4.2" in mig_detail["messages"][0]["headers"]

        budget_thread = next(t for t in threads["items"] if t["subject"] == "Annual Budget Forecast 2026")
        assert budget_thread["message_count"] == 3

        meeting_thread = next(t for t in threads["items"] if t["subject"] == "Q4 Architecture Sign-Off")
        assert meeting_thread["message_count"] == 2
        meeting_detail = client.get(
            f"/api/threads/{meeting_thread['key']}", params={"archive_id": aid}
        ).json()
        assert {m["message_class"] for m in meeting_detail["messages"]} == {
            "IPM.Schedule.Meeting.Request",
            "IPM.Schedule.Meeting.Resp.Pos",
        }

        # Mail messages & body variants
        mail_msgs = client.get(
            "/api/messages", params={"archive_id": aid, "kind": "mail,meeting"}
        ).json()["items"]
        by_subject = {m["subject"]: m for m in mail_msgs}
        assert by_subject["Legacy Sync Bridge Check"]["message_class"] == "IPM.Schedule.Meeting.Canceled"

        # Sanitized HTML + inline CID + PNG/PDF/CSV/JSON attachments
        kit_id = by_subject["Executive Dashboard & Media Kit"]["id"]
        kit = client.get(f"/api/messages/{kit_id}", params={"archive_id": aid}).json()
        assert "/attachments/a0/content" in kit["body_html"]
        assert "<script" not in kit["body_html"]
        assert "<style" not in kit["body_html"]
        assert "window.__stripped" not in kit["body_html"]
        for att_id, prefix in (("a1", b"\x89PNG"), ("a2", b"%PDF"), ("a3", b"service,"), ("a4", b"{")):
            resp = client.get(
                f"/api/messages/{kit_id}/attachments/{att_id}/content",
                params={"archive_id": aid},
            )
            assert resp.status_code == 200
            assert resp.headers["content-disposition"].startswith("inline;")
            assert resp.content.startswith(prefix)

        # Remote image blocking (standard + disguised HTTPS:// URL)
        remote_id = by_subject["Weekly Engineering Digest (Remote Images Blocked)"]["id"]
        remote_msg = client.get(f"/api/messages/{remote_id}", params={"archive_id": aid}).json()
        assert remote_msg["body_html"].count("data-remote-src=") == 2
        assert " src=" not in remote_msg["body_html"].lower()

        # Office attachment previews (DOCX, multi-sheet XLSX, multi-slide PPTX) + Save all ZIP
        office_id = by_subject["Office Attachment Preview Pack (DOCX, XLSX, PPTX)"]["id"]
        docx_prev = client.get(
            f"/api/messages/{office_id}/attachments/a0/preview", params={"archive_id": aid}
        )
        assert docx_prev.status_code == 200
        assert "PST Viewer Onboarding Guide" in docx_prev.json()["text"]
        assert "Section 1\tOpening Archives" in docx_prev.json()["text"]

        xlsx_prev = client.get(
            f"/api/messages/{office_id}/attachments/a1/preview", params={"archive_id": aid}
        )
        assert xlsx_prev.status_code == 200
        assert "— Sheet 1 —" in xlsx_prev.json()["text"]
        assert "— Sheet 2 —" in xlsx_prev.json()["text"]
        assert "us-east" in xlsx_prev.json()["text"]

        pptx_prev = client.get(
            f"/api/messages/{office_id}/attachments/a2/preview", params={"archive_id": aid}
        )
        assert pptx_prev.status_code == 200
        for slide_label in ("Slide 1", "Slide 2", "Slide 3"):
            assert slide_label in pptx_prev.json()["text"]

        zip_resp = client.get(
            f"/api/messages/{office_id}/attachments.zip", params={"archive_id": aid}
        )
        assert zip_resp.status_code == 200
        assert set(zipfile.ZipFile(io.BytesIO(zip_resp.content)).namelist()) == {
            "onboarding-guide.docx",
            "regional-metrics.xlsx",
            "product-roadmap.pptx",
        }

        # Security download-only attachments (SVG, ZIP, EML) + Unicode filename
        sec_id = by_subject["Security Policy: SVG, ZIP, EML & Unicode Attachments"]["id"]
        for att_id in ("a0", "a1", "a2"):
            sec_resp = client.get(
                f"/api/messages/{sec_id}/attachments/{att_id}/content",
                params={"archive_id": aid},
            )
            assert sec_resp.status_code == 200
            assert sec_resp.headers["content-disposition"].startswith("attachment;")
        uni_att = client.get(
            f"/api/messages/{sec_id}/attachments/a3/content", params={"archive_id": aid}
        )
        assert uni_att.status_code == 200
        assert "filename*=UTF-8''Q4%20R%C3%A9sum%C3%A9" in uni_att.headers["content-disposition"]

        # Multi-block >10 KB attachment (XBLOCK inside nested subnode)
        diag_id = by_subject["Full Diagnostic Trace Bundle (Largest Message)"]["id"]
        diag_resp = client.get(
            f"/api/messages/{diag_id}/attachments/a0/content", params={"archive_id": aid}
        )
        assert diag_resp.status_code == 200
        assert len(diag_resp.content) > 10_000
        assert diag_resp.content.endswith(b"status=OK\n")

        # RTF-only body, plain-text-only with quote, attachment-only empty body, long To/Cc
        rtf_id = by_subject["Legacy Client Memo (RTF-Only Body)"]["id"]
        rtf_msg = client.get(f"/api/messages/{rtf_id}", params={"archive_id": aid}).json()
        assert rtf_msg["body_kind"] == "rtf"
        assert "Legacy RTF memo with bold, italic, café accent" in rtf_msg["body_text"]

        plain_id = by_subject["Incident Postmortem Notes (Plain-Text)"]["id"]
        plain_msg = client.get(f"/api/messages/{plain_id}", params={"archive_id": aid}).json()
        assert plain_msg["body_kind"] == "text"
        assert plain_msg["body_html"] == ""
        assert "Root cause confirmed" in plain_msg["body_text"]
        assert "On-Call SRE" in plain_msg["quoted_text"]

        empty_id = by_subject["Scanned Receipt (Attachment Only)"]["id"]
        empty_msg = client.get(f"/api/messages/{empty_id}", params={"archive_id": aid}).json()
        assert empty_msg["body_kind"] == "empty"
        assert empty_msg["body_text"] == ""
        assert empty_msg["attachment_count"] == 1

        allhands_id = by_subject["Company All-Hands: 2026 Year-End Milestones"]["id"]
        allhands_msg = client.get(f"/api/messages/{allhands_id}", params={"archive_id": aid}).json()
        assert len(allhands_msg["to"]) == 6
        assert len(allhands_msg["cc"]) == 4

        # Search, filters, and sorting
        oldest = client.get("/api/threads", params={"archive_id": aid, "sort": "oldest"}).json()
        assert oldest["items"][0]["subject"] == "2025 Quarterly Audit Sign-Off"

        largest = client.get("/api/threads", params={"archive_id": aid, "sort": "largest"}).json()
        assert largest["items"][0]["subject"] == "Full Diagnostic Trace Bundle (Largest Message)"

        phrase = client.get(
            "/api/threads", params={"archive_id": aid, "query": '"zero-downtime migration"'}
        ).json()
        assert [t["subject"] for t in phrase["items"]] == [
            "Zero-Downtime Migration Plan — Approved",
            "Spring Infrastructure Review",
        ]

        unread_res = client.get("/api/threads", params={"archive_id": aid, "unread": True}).json()
        assert unread_res["message_total"] == 7

        att_res = client.get(
            "/api/threads", params={"archive_id": aid, "has_attachments": True}
        ).json()
        assert att_res["total"] == 6
        assert all(t["has_attachments"] for t in att_res["items"])

        date_2025 = client.get(
            "/api/threads",
            params={"archive_id": aid, "date_from": "2025-01-01", "date_to": "2025-12-31"},
        ).json()
        assert [t["subject"] for t in date_2025["items"]] == ["2025 Quarterly Audit Sign-Off"]

        # Calendar, Contacts, Tasks, Notes
        appts = client.get(
            "/api/messages", params={"archive_id": aid, "kind": "appointment"}
        ).json()["items"]
        assert len(appts) == 6
        assert any(a["is_all_day"] for a in appts)
        assert {a["recurrence"]["kind"] for a in appts if a["recurrence"]} == {
            "weekly",
            "weekdays",
            "daily",
            "yearly",
        }

        contacts = client.get(
            "/api/messages", params={"archive_id": aid, "kind": "contact"}
        ).json()["items"]
        assert len(contacts) == 4
        assert any(c["contact_name"] == "External Press Desk" and not c["contact_email"] for c in contacts)

        tasks = client.get("/api/messages", params={"archive_id": aid, "kind": "task"}).json()["items"]
        assert len(tasks) == 5
        assert {t["task_status"] for t in tasks} == {
            "Not started",
            "In progress",
            "Waiting on someone",
            "Deferred",
            "Complete",
        }
        assert any(t["is_recurring"] for t in tasks)
        assert any(t["end_at"] is None for t in tasks)
        assert any(t["is_complete"] and t["completed_at"] for t in tasks)

        notes = client.get("/api/messages", params={"archive_id": aid, "kind": "note"}).json()["items"]
        assert len(notes) == 3

        # Transport headers only exist on non-draft mail/meeting items (realistic PST metadata)
        draft_id = by_subject["Draft: Q1 2027 Hiring Plan"]["id"]
        for non_transport_id in (
            draft_id,
            appts[0]["id"],
            contacts[0]["id"],
            tasks[0]["id"],
            notes[0]["id"],
        ):
            item_detail = client.get(
                f"/api/messages/{non_transport_id}", params={"archive_id": aid}
            ).json()
            assert item_detail["headers"] == ""
        assert kit["headers"] != ""

        # Exports: EML (inline CID), multilingual PDF, thread PDF, CSV, EML ZIP, MBOX, ICS, VCF
        eml_resp = client.get(f"/api/messages/{kit_id}/eml", params={"archive_id": aid})
        assert eml_resp.status_code == 200
        parsed_eml = email.message_from_bytes(eml_resp.content)
        assert any(p.get_content_type() == "multipart/related" for p in parsed_eml.walk())

        uni_subject = "Global Release Notes — Résumé / Ελληνικά / Москва / नमस्ते / العربية / 中文"
        uni_id = by_subject[uni_subject]["id"]
        uni_pdf = client.get(f"/api/messages/{uni_id}/pdf", params={"archive_id": aid})
        assert uni_pdf.status_code == 200
        uni_pdf_text = "\n".join(page.extract_text() for page in PdfReader(io.BytesIO(uni_pdf.content)).pages)
        assert "Москва" in uni_pdf_text
        assert "中文" in uni_pdf_text

        thread_pdf = client.get(
            f"/api/threads/{mig_thread['key']}/pdf", params={"archive_id": aid}
        )
        assert thread_pdf.status_code == 200
        assert len(PdfReader(io.BytesIO(thread_pdf.content)).pages) >= 4

        csv_export = client.get("/api/export", params={"archive_id": aid, "format": "csv"})
        assert csv_export.status_code == 200
        csv_rows = list(csv.reader(io.StringIO(csv_export.content.decode("utf-8-sig"))))
        assert len(csv_rows) == 24  # header + 23 mail/meeting items

        zip_export = client.get("/api/export", params={"archive_id": aid, "format": "eml-zip"})
        assert zip_export.status_code == 200
        zip_names = zipfile.ZipFile(io.BytesIO(zip_export.content)).namelist()
        assert len(zip_names) == 23
        assert any(name.startswith("Top of Personal Folders/Projects/2026 Rollout/Engineering/") for name in zip_names)

        mbox_export = client.get("/api/export", params={"archive_id": aid, "format": "mbox"})
        assert mbox_export.status_code == 200
        assert mbox_export.content.startswith(b"From ")

        ics_export = client.get("/api/export", params={"archive_id": aid, "format": "ics"})
        assert ics_export.status_code == 200
        for marker in ("BEGIN:VCALENDAR", "VALUE=DATE", "FREQ=DAILY", "FREQ=WEEKLY", "FREQ=YEARLY"):
            assert marker in ics_export.text

        vcf_export = client.get("/api/export", params={"archive_id": aid, "format": "vcf"})
        assert vcf_export.status_code == 200
        assert vcf_export.text.count("BEGIN:VCARD") == 4
    finally:
        manager.close_all()
