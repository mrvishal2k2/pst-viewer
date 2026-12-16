# Parity Audit: Rust Rewrite vs. Python Backend

**Scope:** Python modules under `backend/app/` and `desktop/main.py` compared against `rust-rewrite/` (`crates/pst-core`, `crates/server`, `vendor/outlook-pst-ost`, and `desktop/src-tauri`).

**Python backend root:** `/Users/vishalr/Desktop/emails-reader-pst/backend/app`
**Rust rewrite root:** `/Users/vishalr/Desktop/emails-reader-pst/rust-rewrite`

Statuses: **full** (behaviorally equivalent), **partial** (implemented with minor differences), **missing** (not present).

---

## 1. Executive summary

The Rust rewrite has moved beyond its initial `pst-markdown` prototype and now reads PST/OST files directly through the vendored `outlook-pst-ost` (`1.3.0`) crate in `crates/server/src/engine.rs` and `crates/server/src/reader.rs`, achieving broad feature and API parity with the Python backend:

- **Direct MAPI property & attachment parsing:** `engine.rs` reads folders, messages, meetings, appointments, contacts, tasks, notes, headers, attachments (including inline CID metadata and on-demand byte reads), and encryption/password status.
- **All 23 `/api/*` endpoints implemented:** including `/api/messages/:id/attachments/:aid/{content,raw,preview}` and `/api/messages/:id/attachments.zip`.
- **HTML & text rendering:** `pst-core/src/render.rs` ports `sanitize_html` (via `ammonia` + `scraper`), CID rewriting, remote-image blocking, `to_plain_text`, `summarize`, `split_quoted_html`, `split_quoted_text`, and `rtf_to_text`.
- **Threading & recurrence:** `pst-core/src/thread.rs` implements subject normalization and `References`/`In-Reply-To` union-find grouping (`assign_thread_keys`, `group_threads`). `pst-core/src/recurrence.rs` parses Outlook recurrence strings into the frontend's `{ kind, interval, weekdays, month, day, effective, until, text }` schema.
- **Query, export, preview, PDF:** `query.rs`, `export.rs`, `preview.rs`, and `pdf.rs` (with bundled Noto Sans / Devanagari / Arabic / SC fonts and item/character limits) cover filtering, sorting, EML/CSV/ICS/VCF/MBOX/ZIP exports, DOCX/XLSX/PPTX text extraction, and multi-script PDF generation.
- **Security, caching, archives, paths:** `security.rs`, `cache.rs`, `archives.rs`, and `paths.rs` implement loopback origin/host/fetch-site checks and security headers, versioned atomic gzip caching (`cache-rs`), multi-archive session leases with `max_open = 5`, and `PST_DATA_DIR` / `PST_PATH` / `PST_FROZEN` handling.
- **Desktop wrapper:** `desktop/src-tauri` binds a loopback port (ephemeral `0` by default or `--port`), starts `pst_server::run_with_listener`, waits for `/api/health`, supports `[archive]`, `--headless`, and `--frozen`, and opens the Tauri window (`1440x900`, min `900x600`).

---

## 2. Module-level comparison

| Python module | Rust equivalent | Status | Notes |
|---|---|---|---|
| `main.py` | `crates/server/src/lib.rs`, `main.rs` | full | Remembered-path open on startup, loopback security middleware, SPA `index.html` fallback, `/api/docs`, `/api/openapi.json`, `/api/*` router |
| `paths.py` | `crates/server/src/paths.rs` | full | `PST_DATA_DIR`, `PST_PATH`, `PST_FROZEN` / `.app/` detection, platform dirs, `0600`/`0700` permissions |
| `security.py` | `crates/server/src/security.rs` | full | Loopback `Origin`, `Host`, and `Sec-Fetch-Site` validation plus CSP and security response headers |
| `archives.py` | `crates/server/src/archives.rs` | full | `Session` + `ArchiveLease` refcounts, `max_open = 5`, `recent_archives.json`, `last_path`, `open`, `activate`, `snapshot`, `close`, `close_all` |
| `api/routes.py` | `crates/server/src/lib.rs`, `query.rs` | full | All 23 endpoints implemented; see §3 |
| `api/macos_picker.py` | `crates/server/src/lib.rs::pick_file_native` | partial | Uses `osascript` (macOS), PowerShell `OpenFileDialog` (Windows), `zenity` (Linux) instead of AppKit `NSOpenPanel` |
| `pst/model.py` | `crates/pst-core/src/lib.rs` | full | `AttachmentSummary`, `MessageRecord`, `FolderRecord`, `ThreadGroup`, `PstError` |
| `pst/errors.py` | `crates/server/src/engine.rs::OpenFail`, `archives.rs` | full | Header, encryption, and password checks with structured error codes |
| `pst/reader.py` + `props.py` | `crates/server/src/engine.rs`, `reader.rs` | full | Background worker thread with progress/warnings/cache adoption and on-demand body & attachment loading via `outlook-pst-ost` |
| `pst/render.py` | `crates/pst-core/src/render.rs`, `html5_entities.rs` | full | `sanitize_html`, `to_plain_text`, `summarize`, `split_quoted_html`, `split_quoted_text`, `rtf_to_text` |
| `pst/thread.py` | `crates/pst-core/src/thread.rs` | full | `normalize_subject`, `conversation_key`, union-find `assign_thread_keys`, `group_threads` |
| `pst/cache.py` | `crates/server/src/cache.rs` | full | `CACHE_VERSION = 9`, SHA1 key under `cache-rs/`, path/size/mtime validation, atomic temp write + rename |
| `pst/batch.py` + `export.py` | `crates/server/src/export.rs` | full | Full MIME `build_eml`, `build_csv`, `build_ics_named`, `build_vcf`, `write_eml_zip`, `write_mbox`, RFC 5987 `content_disposition` |
| `pst/pdf.py` | `crates/server/src/pdf.rs` | full | `genpdf` with bundled Noto Sans / Devanagari / Arabic / SC fonts, `MAX_ITEMS = 500`, `MAX_TEXT_CHARS = 5_000_000` |
| `pst/preview.py` | `crates/server/src/preview.rs` | full | `office_kind`, `extract_text` for DOCX/XLSX/PPTX with byte/character bounds |
| `pst/recurrence.py` | `crates/pst-core/src/recurrence.rs` | full | Matches `{ kind, interval, weekdays, month, day, effective, until, text }` |
| `desktop/main.py` | `desktop/src-tauri/src/main.rs` | full-ish | Matches CLI flags (`[archive]`, `--port`, `--headless`, `--frozen`), ephemeral port bind + `/api/health` readiness check, macOS `RunEvent::Opened` Finder open handler, startup error dialog, and `1440x900` window |

---

## 3. Endpoint comparison (`/api/*`)

| Method | Route | Rust handler | Status | Notes |
|---|---|---|---|---|
| GET | `/api/health` | `health` | full | |
| GET | `/api/overview` | `overview` | full | |
| POST | `/api/open` | `open_pst` | full | Quote stripping, `ArchiveOpenError`-style codes, session reuse |
| GET | `/api/archives` | `list_archives` | full | |
| POST | `/api/archives/:id/activate` | `activate_archive` | full | |
| DELETE | `/api/archives/:id` | `delete_archive` | full | |
| POST | `/api/pick` | `pick_file` | partial | Native OS command picker (`osascript` / PowerShell / `zenity`) |
| POST | `/api/close` | `close_pst` | full | Closes active archive |
| GET | `/api/status` | `status` | full | Includes `password_protected`, `encryption`, `indexing`, `progress`, `warnings`, `cached`, `counts` |
| GET | `/api/folders` | `folders` | full | Hierarchical folder tree with counts and unread totals |
| GET | `/api/threads` | `threads` | full | Full filtering (`folder`, `kind`, `q`, `unread`, `has_attachments`, `date_from`, `date_to`), `sort`, pagination, totals |
| GET | `/api/threads/:key` | `thread_detail` | full | |
| GET | `/api/messages` | `messages` | full | Full filtering, sorting, and pagination |
| GET | `/api/messages/:id` | `message_detail` | full | Sanitized HTML, quoted split, headers, attachments, `body_oversized`, `previewable` |
| GET | `/api/messages/:id/pdf` | `message_pdf` | full | Uses `pdf::write_pdf_items_with_limits` |
| GET | `/api/threads/:key/pdf` | `thread_pdf` | full | Uses `pdf::write_pdf_items_with_limits` |
| GET | `/api/messages/:id/attachments/:aid/content` | `attachment_content` | full | Inline disposition for safe previewable MIME types |
| GET | `/api/messages/:id/attachments/:aid/raw` | `attachment_raw` | full | Forced attachment download |
| GET | `/api/messages/:id/attachments/:aid/preview` | `attachment_preview` | full | DOCX/XLSX/PPTX text extraction |
| GET | `/api/messages/:id/attachments.zip` | `attachments_zip` | full | Zip bundle of message attachments |
| GET | `/api/messages/:id/eml` | `message_eml` | full | Full MIME EML with attachments & CID parts |
| GET | `/api/export` | `export_view` | full | Supports `csv`, `eml` (zip), `mbox`/`mbx`, `ics`, `vcf`, `pdf` with query filters |
| GET | `/api/search` | `search` | full | Delegates to filtered query results |

---

## 4. Remaining differences

1. **File picker (`POST /api/pick`):** `pick_file_native()` shells out to `osascript` / PowerShell / `zenity` / `kdialog` rather than invoking an in-process AppKit `NSOpenPanel`.
2. **PDF font subsetting & complex-script shaping:** `pdf.rs` embeds full Noto TTFs (making CJK PDFs ~11.4 MB) without HarfBuzz GSUB/GPOS shaping for Arabic/Devanagari ligatures.
3. **Sample & fixture verification:** `crates/server/src/samples_test.rs` validates all four sample archives (`workplace-full.pst`, `support-desk.pst`, `offline-cache.ost`, `feature-showcase.pst`), `libyal-outlook.pst`, exports, PDFs, security headers, and session lifecycle against the Axum router.
