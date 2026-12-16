# PST Viewer

A free, open-source, offline viewer to open Microsoft Outlook `.pst` and `.ost`
files on macOS, Windows, and Linux — without Outlook installed and without
uploading anything. It reads the archive directly from disk, builds a searchable
index in memory, and presents emails, conversation threads, calendar events,
contacts, tasks, notes, and attachments in a clean local interface with local
exports to PDF, EML, MBOX, ICS, VCF, and CSV.

Open source under the **GNU AGPL-3.0-or-later**. See [License](#license).

> **Status:** early preview. Used against a 415 MB, 1,136-item archive and
> synthetic test suites; broader PST variants still need testing. Bugs and format
> edge cases are expected.

---

## Screenshots

Captured locally using the synthetic fixtures in [samples/](samples/README.md) (`feature-showcase.pst` and `workplace-full.pst`).

**Mail reader, threaded conversations, and multi-archive switcher**

![PST Viewer mail reader with multi-archive switcher, folder tree, thread list, and attachment preview](docs/screenshots/mail-reader.png)

**Calendar month grid, recurring events, and appointment details**

![PST Viewer calendar view showing December 2026 grid and recurring event details](docs/screenshots/calendar-view.png)

**Open archive dialog with local-only processing and recent files**

![PST Viewer open archive modal with file picker, recent archives, and local privacy notice](docs/screenshots/open-archive.png)

---

## Why this exists

Most free PST viewers are Windows-only, closed source, or both. Most online
ones ask you to upload the mailbox to a server. This project is the opposite:

- **Local only** — the API binds to `127.0.0.1`; the archive never leaves the machine.
- **Read-only** — the source file is never modified.
- **Open source** — the parser and UI can be audited, self-hosted, and extended.
- **Cross-platform** — any machine that can run Python/Docker can read a PST.
- **Built for reading** — conversation threads, clean reply handling, calendar
  recurrence, contacts, tasks, notes, and attachment previews.

---

## Features

- **Mail** — HTML, plain-text, and RTF bodies; inline `cid:` images; quoted-reply
  collapsing; collapsible To/Cc lines; remote images blocked by default.
- **Conversations** — replies grouped through `References` / `In-Reply-To`, with a
  normalized-subject fallback. Threads span folders.
- **Calendar** — month grid plus selected-day agenda; recurring appointments are
  expanded from Outlook's recurrence description (daily, weekdays, weekly lists,
  yearly, with effective/until bounds).
- **Contacts, tasks, notes** — dedicated cards for phone, email, company, title,
  status, due dates, owner, and note bodies.
- **Attachments** — image, PDF, text/JSON/CSV, and docx/xlsx/pptx text previews;
  per-file download, "Save all" zip.
- **Archives** — keep up to five PST/OST files open, switch between them, close files,
  and reopen recent paths. Each archive keeps its own folders, index and downloads.
- **Export** — direct PDF downloads for an item, complete conversation or filtered
  view; per-message `.eml` (multipart with attachments), print stylesheet,
  batch export as a CSV index, an EML zip with the folder structure preserved,
  an MBOX mailbox, `.ics` calendar, or `.vcf` contacts.
- **Search and filters** — date-sorted results with relevance tie-breaks,
  quoted phrases, unread, has attachments, and local-time date range.
- **Headers** — a collapsible view of the original transport headers for
  troubleshooting and message verification.
- **Keyboard** — `j`/`k` or arrows to move, `/` to search, `Escape` to close.

---

## Download (Desktop app)

Prebuilt desktop releases for **macOS** and **Windows** (no Python, Node, or terminal required) are published on [GitHub Releases](https://github.com/mrvishal2k2/pst-viewer/releases/latest):

- **macOS:** `PST-Viewer-macos.dmg` / `PST-Viewer-macos.zip` (standard Python + `libpff`), or `PST-Viewer-rust-macos.dmg` / `PST-Viewer-rust-macos.zip` (faster Rust + Tauri build of `PST Viewer.app`)
- **Windows:** `PST-Viewer-windows-setup.exe` / `PST-Viewer-windows.zip` (standard Python + `libpff`), or `PST-Viewer-rust-windows-setup.exe` / `PST-Viewer-rust-windows.zip` (faster Rust + Tauri build)
- **Checksums:** `SHA256SUMS.txt` is attached to every release to verify downloads.

Preview builds are currently **unsigned**: on macOS, if Gatekeeper blocks the first launch, open **System Settings → Privacy & Security → Open Anyway** (or run `xattr -cr "/Applications/PST Viewer.app"`); on Windows, choose **More info → Run anyway** if SmartScreen prompts (see [desktop/SIGNING.md](desktop/SIGNING.md)).

Want to try it without opening a personal mailbox? Open any of the synthetic fixtures in [samples/](samples/README.md) (such as `samples/feature-showcase.pst`).

---

## Quick start (Docker)

Put the archive in `data/` (git-ignored), then:

```bash
docker compose up --build
```

Open <http://127.0.0.1:8000>. The compose file mounts `./data` read-only at
`/data` and expects `data/archive.pst`. If your file has another name:

```bash
PST_FILE=your-archive.pst docker compose up --build
```

Or without compose:

```bash
docker build -t pst-viewer .
docker run --rm \
  -p 127.0.0.1:8000:8000 \
  -v "$PWD/data:/data:ro" \
  -e PST_PATH=/data/archive.pst \
  pst-viewer
```

The port is published to loopback only. Do not expose it on a LAN: the app has
no user accounts and is designed for one local user.

## Quick start (from source)

Requirements: Python 3.12 or 3.13, Node.js 22+ and npm. `libpff-python` ships
prebuilt wheels for macOS, Windows, and Linux; a C compiler is only needed on
platforms without a wheel.

```bash
./scripts/setup.sh
./scripts/start.sh "/path/to/archive.pst"
```

`start.sh` builds the frontend when needed, serves the app, and opens the
browser unless `NO_OPEN=1`. Without an argument it reopens the last archive.

Development servers:

```bash
.venv/bin/python -m uvicorn backend.app.main:app --reload --host 127.0.0.1 --port 8000
npm --prefix frontend run dev
```

## Desktop app

A native-window desktop app is built for macOS and Windows. It bundles Python,
`libpff`, Noto PDF fonts, and the web UI so end users do not need Python,
Node.js, or a terminal.

```bash
./desktop/build.sh                 # macOS: dist/PST Viewer.app
```

```powershell
.\desktop\build_windows.ps1        # Windows: dist\PST Viewer\PST Viewer.exe, .zip, and Setup .exe (with Inno Setup 6)
```

- **macOS:** packages `PST Viewer.app` (and CI produces `PST-Viewer-macos.dmg` and `PST-Viewer-macos.zip`) with `.pst`/`.ost` viewer associations.
- **Windows:** builds the portable `dist\PST Viewer\` folder (`PST-Viewer-windows.zip`) and Inno Setup per-user installer (`PST-Viewer-windows-setup.exe`, [installer_windows.iss](desktop/installer_windows.iss)).

All builds are **unsigned** by default; see [desktop/SIGNING.md](desktop/SIGNING.md) for code signing, notarization, and certificates. Packaging details, headless smoke tests, and application data locations are in [desktop/README.md](desktop/README.md).

## Configuration

| Variable | Purpose |
| --- | --- |
| `PST_PATH` | Archive to open at startup (also used by the integration tests) |
| `PST_DATA_DIR` | Writable data directory (cache and remembered path) |
| `PORT` | HTTP port, default `8000` |
| `NO_OPEN` | Set to `1` to stop `start.sh` launching a browser |

The last opened path is remembered in `last_path`. The index cache lives in
`cache/` and is keyed on the file's size and modification time.

## Privacy and security

- The server binds to loopback and refuses cross-origin browser requests, so a
  website you visit cannot drive the local API.
- Message HTML is sanitized; scripts and remote images do not run or load unless
  you explicitly show images for that message. Disguised URLs (uppercase schemes,
  leading whitespace, embedded control characters, backslash separators) are
  still treated as remote.
- No telemetry, analytics, accounts, or outbound network calls beyond the remote
  images you explicitly allow. Nothing is uploaded or transmitted.
- Attachments are never executed. Treat any PST as untrusted input.
- See [SECURITY.md](SECURITY.md) for reporting and hardening notes.

### What is stored on disk

The viewer writes an index snapshot next to its application data:

| Install | Location |
| --- | --- |
| Source | `data/cache/*.json.gz`, `data/last_path`, `data/recent_archives.json` |
| Docker | `/app/data/` inside the container (not the read-only `/data` mount) |
| macOS app | `~/Library/Application Support/PST Viewer/` |
| Windows app | `%APPDATA%\PST Viewer\` |
| Linux app | `~/.local/share/pst-viewer/` |

The cache is unencrypted gzip JSON. It contains folder names, subjects, sender
and recipient addresses, dates, attachment filenames, snippets, and up to 65,536
characters of extracted plain-text body per item. It exists so the second launch
can skip re-parsing the archive; it is not a copy of the PST and it is not
uploaded anywhere. Files are created owner-only (`0600`, directories `0700`)
where the platform supports it. Use full-disk encryption if other accounts can
read your home directory.

`recent_archives.json` and `last_path` store only archive paths, never message
content.

To delete the index, close the viewer and remove the `cache/` directory (or the
whole data directory). The next launch rebuilds the index from the archive. Set
`PST_DATA_DIR` to put this data somewhere else.

## How it works

Opening a file reads the folder tree immediately, then indexes items in a
background thread. Each record keeps sender, recipients, dates, flags, kind,
conversation topic, references, attachment metadata, and derived plain text. A
1,136-item, 415 MB archive indexes in about 6.7 seconds cold; the gzip snapshot in
`data/cache/` makes the next launch take about 0.1 seconds.

`pypff` (the Python binding for libpff) is not thread-safe, so native calls are
serialized behind one lock. Bodies are re-read on demand; only derived text is
kept in memory. There is no database.

```
backend/app/
  api/routes.py       REST endpoints
  archives.py         multi-archive session lifecycle, switching, recent paths
  paths.py            platform data directory resolution
  pst/reader.py       archive lifecycle, indexing, detail + attachments
  pst/model.py        record, folder, and archive data structures
  pst/errors.py       structured open/corruption/password error classification
  pst/props.py        MAPI property and FILETIME helpers
  pst/render.py       sanitizing, cid rewriting, quote splitting, RTF text
  pst/thread.py       reference-based conversation grouping
  pst/recurrence.py   recurrence description parsing
  pst/preview.py      docx/xlsx/pptx text extraction
  pst/export.py       .eml export and download headers
  pst/batch.py        CSV, EML zip, MBOX, ICS, and VCF batch exports
  pst/pdf.py          local searchable PDF reading copy generation + Noto fonts
  pst/cache.py        index snapshot cache
  security.py         loopback origin policy
frontend/src/         React + TypeScript UI
desktop/              pywebview launcher, PyInstaller spec, platform build scripts
```

## Checks

```bash
./scripts/check.sh
```

Or individually:

```bash
.venv/bin/python -m ruff check backend
.venv/bin/python -m mypy backend/app
.venv/bin/python -m pytest backend/tests -q --cov=backend/app --cov-fail-under=75
npm --prefix frontend run lint
npm --prefix frontend run typecheck
npm --prefix frontend run test
npm --prefix frontend run build
```

Backend tests include archive-level checks. They run by default against the
bundled CC-BY-4.0 sample in `backend/tests/fixtures/` (see its README for the
source and attribution), so CI does not need a private mailbox. Point `PST_PATH`
at your own archive to run the generic checks against it:

```bash
PST_PATH=/path/to/archive.pst .venv/bin/python -m pytest backend/tests -q
```

`backend/tests/test_pst_fixture.py` contains assertions tied to the bundled
sample and skips automatically for other archives.

Dependency audits are separate because they need network access:

```bash
./scripts/audit.sh
```

## Limits

- Up to five archives open per application process; one is displayed at a time.
  Search and exports apply to the selected archive, with no combined cross-archive search.
- Read-only: no flagging, moving, deleting, or marking as read.
- `.msg` attachments download but do not preview (libpff reads PST/OST, not `.msg`).
- Search scans an in-memory text blob; each item keeps up to 65,536 characters
  of body text. Fine at this archive size, not at hundreds of thousands of
  messages or attachment-content search.
- The list loads 500 rows at a time and has no virtualization, so very large
  result sets grow the DOM.
- Bodies larger than 4 million characters of HTML are shown as plain text
  instead of being rendered; this keeps a single newsletter from freezing the UI.
- Recurrence is expanded from Outlook's description text. Intervals and
  effective/until dates are supported; exception dates and event timezones
  stored in the PST are not parsed.
- RTF-only messages render as formatted plain text rather than styled HTML.
- Not a repair, eDiscovery, or forensic tool: no PST recovery, password
  cracking, deduplication, hashing, or chain-of-custody reporting. Unsupported
  encryption requires re-exporting the file with Outlook.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Contributions require accepting
[CLA.md](CLA.md), which lets the project offer commercial licenses later while
keeping the code AGPL for everyone else. Never attach a real mailbox or personal
mail to an issue. Maintainers should follow [RELEASING.md](RELEASING.md).

## License

This project is licensed under the **GNU Affero General Public License v3.0 or
later** ([LICENSE](LICENSE)). You can use, modify, and self-host it; if you run a
modified version as a network service, you must offer the corresponding source
under the same license.

A separate commercial license may be offered for organizations that cannot comply
with the AGPL. That is why contributions are covered by [CLA.md](CLA.md).

Third-party notices, including libpff's LGPL-3.0 terms and the bundled test
fixture's CC-BY-4.0 attribution, are in [NOTICE](NOTICE) and
[licenses/](licenses/README.md).

## Disclaimer

Microsoft, Outlook, Exchange, and Windows are trademarks of Microsoft
Corporation. This project is not affiliated with, endorsed by, or sponsored by
Microsoft. "PST" and "OST" name file formats only. The software is provided "as
is", without warranty of any kind.

## Switching archives and opening damaged files

Use **Open file** to add a PST or OST. The **Open archives** selector switches
between up to five files without rebuilding their indexes. **Close** releases the
selected file and selects another open archive. Closing the final file leaves an
empty workspace. Recent paths persist locally; open sessions and selected items
are not restored as a group after restarting. The last selected archive reopens
unless you explicitly closed all files. Remove `recent_archives.json` and
`last_path` from the data directory to clear the recent-file history.

All API reads/downloads accept `archive_id`; the UI supplies it automatically.
A link to a closed session returns 404 instead of reading a different mailbox.
Without `archive_id`, API clients use the currently active archive.

Opening a missing, inaccessible, invalid, truncated or unsupported archive shows
an actionable error and preserves every open file. The viewer continues past
individual unreadable records and reports read warnings. Partial indexes are
never cached as apparently complete indexes. This is best-effort reading, not
PST repair: restore a complete copy or run Outlook SCANPST against a **copy**
when necessary. Never run repair against your only original.

Legacy Outlook PST passwords are stored as a password checksum; they are not
file encryption or an access-control boundary for libpff. These archives can be
read without prompting for a password. The viewer detects the flag and explains
it in the sidebar. There is no password guessing, password storage, or claim to
support encryption the parser cannot read. Unknown encryption/header versions
are rejected with a specific error; damaged optional protection metadata produces
a warning while accessible folders remain readable.

## PDF reading copies

Use **Save PDF** in the reader for the entire selected conversation or item,
**PDF** beside an individual mail message for that message only, or **Export →
PDF reading copy** for the current folder/search/filters (including calendar,
contacts, tasks and notes). The download is a real PDF; no print dialog, browser
installation or network access is required. Errors remain visible so you can
narrow the export and retry.

PDFs include the subject, source archive/folder/item ID, sender/recipients, UTC
dates, relevant event/contact/task fields, all available body/quoted text, an
attachment inventory and page numbers. Every item starts on a new page. Bodies
use a consistent searchable text layout; original HTML styling, inline images,
attachment file contents, and calendar-grid layout are not reproduced. Export
EML/MBOX when you need original HTML and attachments. Unreadable items and partial
source archives are labeled instead of silently presented as complete.

Embedded Noto fonts cover Latin, Greek, Cyrillic, Devanagari, Arabic and Chinese
glyphs. Complex-script shaping is enabled; unsupported glyphs are represented by
explicit Unicode code points with a notice. Exact original typography, including
right-to-left paragraph layout, is not guaranteed by the text reading layout.

PDF exports wait for indexing to finish. A file is limited to 500 items,
5 million text characters and 20,000 text blocks. Exports exceeding a limit
fail with an explanation instead of silently dropping items. Other batch formats
retain their documented 5,000-item limit.

API endpoints:

- `GET /api/archives`, `POST /api/open` (`{"path":"/path/file.pst"}`).
- `POST /api/archives/{archive_id}/activate`, `DELETE /api/archives/{archive_id}`.
- `GET /api/messages/{message_id}/pdf?archive_id=…`.
- `GET /api/threads/{thread_key}/pdf?archive_id=…`.
- `GET /api/export?format=pdf&archive_id=…` with the existing search/filter parameters.
