from __future__ import annotations

import time
from pathlib import Path

from fastapi import FastAPI
from fastapi.testclient import TestClient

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
    expected = ("workplace-full.pst", "support-desk.pst", "offline-cache.ost")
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
        assert len(snapshot["archives"]) == 3
        assert snapshot["active_id"] == opened["offline-cache.ost"]["archive_id"]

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
    finally:
        manager.close_all()
