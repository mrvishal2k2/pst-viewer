# Sample Archives

These files are 100% synthetic Outlook archives generated in pure Python by
[`scripts/generate_samples.py`](../scripts/generate_samples.py). They contain no
personal or confidential data and can be opened directly in PST Viewer using
**Open file → Browse…** (or passed to `./scripts/start.sh`).

## Files

### `feature-showcase.pst`
- **Format:** Unicode PST (`wVer = 23`), `NDB_CRYPT_PERMUTE` (`encryption = "compressible"`), `password_protected = false`
- **SHA-256:** `cd24b4f7801f3139abbc738f068aefbbe3f192beaebd64137137dab75f336793`
- **Contents (41 items across 11 folders, including nested `Archive/2025`, `Projects/2026 Rollout/Engineering`, and an empty `Empty Folder`):**
  - **Mail & Meetings (23 items across 17 conversations, 7 unread):**
    - 4-message cross-folder `References`/`In-Reply-To` thread with mid-thread subject change, `.gmail_quote` and Outlook quoted replies, rich RFC 2822 headers, and high importance (`"Zero-Downtime Migration Plan"`).
    - 3-message subject-normalized fallback thread (`"Annual Budget Forecast 2026"` with `Re: [Finance]` and `Fwd:`).
    - Meeting request (`IPM.Schedule.Meeting.Request`) + accepted response (`IPM.Schedule.Meeting.Resp.Pos`) thread (`"Q4 Architecture Sign-Off"`) plus a canceled meeting notice (`IPM.Schedule.Meeting.Canceled`).
    - Rich HTML body with inline `cid:` emblem and sanitizer-stripped `<script>`/`<style>`, remote-image blocking (standard and obfuscated `HTTPS://` URLs), RTF-only body (`0x1009`), plain-text-only body with trimmed quote, attachment-only empty body, collapsible 6-To / 4-Cc recipient lists, Drafts item, 2025 historical archive message, and multilingual Unicode text covering the bundled Noto PDF fonts (Latin, Greek, Cyrillic, Devanagari, Arabic, Simplified Chinese).
  - **Attachments:** Inline Office text previews (`onboarding-guide.docx`, multi-sheet `regional-metrics.xlsx`, multi-slide `product-roadmap.pptx`), PNG, PDF, CSV, JSON, Markdown, a >10 KB multi-block `diagnostic-trace.log` (`Sort → Largest`), download-only security types (`.svg`, `.zip`, `.eml`), and a UTF-8 non-ASCII filename (`Q4 Résumé – 概要.txt`).
  - **Calendar (6 `IPM.Appointment` items):** Timed multi-attendee event, multi-day all-day summit, and all four parsed recurrence patterns (`weekly` every 2 weeks, `weekdays`, `daily` every 3 days, and `yearly`), stacking 4 events on Dec 15, 2026 to exercise `+2 more`.
  - **Contacts (4 `IPM.Contact` items):** Full contact cards plus a minimal name-and-notes entry (`External Press Desk`).
  - **Tasks (5 `IPM.Task` items):** All 5 Outlook task statuses (`Not started`, `In progress` past due, `Waiting on someone` recurring, `Deferred` with no due date, `Complete` with completion date).
  - **Notes (3 `IPM.StickyNote` items):** Interactive testing checklist, rollback runbook, and multilingual scratchpad.

### `workplace-full.pst`
- **Format:** Unicode PST (`wVer = 23`), unencrypted (`encryption = "none"`), `password_protected = false`
- **SHA-256:** `361284513be4541e7640c6d2d5cc2271e0f5e6cb05b8f228e89f55312addd589`
- **Contents (15 items across 8 folders, including nested `Projects/Q4 Launch`):**
  - **Mail & Threads:** 3-message threaded conversation (`"Q4 Release Readiness"`) spanning `Inbox` and `Sent Items` with `Message-ID` / `In-Reply-To` / `References`, quoted replies, To/Cc recipients, unread status, and high importance; plus 1 plain-text email in `Projects/Q4 Launch` and 1 meeting request (`IPM.Schedule.Meeting.Request`) in `Inbox`.
  - **Attachments:** HTML product update with an inline `cid:brand-badge@example` PNG image plus 4 downloadable attachments (`roadmap-chart.png`, `q4-brief.pdf`, `launch-metrics.csv`, `release-config.json`).
  - **Calendar:** 3 `IPM.Appointment` entries (timed review, all-day offsite, and weekly Monday/Wednesday recurring standup).
  - **Contacts:** 2 `IPM.Contact` cards with SMTP email, phone, mobile, company, title, department, office, and manager.
  - **Tasks:** 2 `IPM.Task` items (`In progress` at 60%, `Complete` at 100% with completion date).
  - **Notes:** 2 `IPM.StickyNote` notes.

### `support-desk.pst`
- **Format:** Unicode PST (`wVer = 23`), unencrypted (`encryption = "none"`), `password_protected = false`
- **SHA-256:** `05b31330eee11d8f888dc5046666d912747383e7e72591bed70666a0807f8b1e`
- **Contents (7 mail items across `Inbox`, `Escalations`, `Resolved`):**
  - 4 distinct conversation threads spanning Oct–Dec 2026 with mixed read/unread states, high/normal/low importance, To/Cc recipients, and `error-trace.txt`, `latency-report.csv`, and `status-banner.png` attachments — tailored for testing multi-archive switching, search, unread filters, date range filters, and batch exports.

### `offline-cache.ost`
- **Format:** Unicode OST (`wVer = 23`), `NDB_CRYPT_PERMUTE` (`encryption = "compressible"`), legacy password flag set (`password_protected = true`)
- **SHA-256:** `c2af15357cbed09c525fdf75e79b39bcbf06b0e36921ac7b7bdb19f599719ffe`
- **Contents (5 items across `Inbox`, `Drafts`, `Calendar`, `Notes`):**
  - 3 emails (travel itinerary with `itinerary.txt`, plain-text draft, high-importance security advisory), 1 calendar flight appointment, and 1 checklist note — exercises `.ost` selection, `NDB_CRYPT_PERMUTE` decoding, and the legacy password-protection notice.

## Regenerating

```bash
.venv/bin/python scripts/generate_samples.py
```
