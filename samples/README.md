# Sample Archives

These files are 100% synthetic Outlook archives generated in pure Python by
[`scripts/generate_samples.py`](../scripts/generate_samples.py). They contain no
personal or confidential data and can be opened directly in PST Viewer using
**Open file → Browse…** (or passed to `./scripts/start.sh`).

## Files

### `workplace-full.pst`
- **Format:** Unicode PST (`wVer = 23`), unencrypted (`encryption = "none"`), `password_protected = false`
- **SHA-256:** `ff41f6b1cfdf4c0f813fe2792a92f1504d8d731cddcdeb7b1bcf788a602f6da5`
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
- **SHA-256:** `b5a1b547c681ae67b32a1f667802c3badc6176a9ab46b8b547866bd68c1cc647`
- **Contents (5 items across `Inbox`, `Drafts`, `Calendar`, `Notes`):**
  - 3 emails (travel itinerary with `itinerary.txt`, plain-text draft, high-importance security advisory), 1 calendar flight appointment, and 1 checklist note — exercises `.ost` selection, `NDB_CRYPT_PERMUTE` decoding, and the legacy password-protection notice.

## Regenerating

```bash
.venv/bin/python scripts/generate_samples.py
```
