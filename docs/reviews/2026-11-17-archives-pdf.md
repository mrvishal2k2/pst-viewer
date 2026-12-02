# Archive switching and PDF export

Design: [../plans/2026-11-17-archives-pdf.md](../plans/2026-11-17-archives-pdf.md).

## What to review

- `backend/app/archives.py`: five independent live sessions, resolved-path deduplication,
  persistent recent paths, transactional opens, activation, deferred close via request leases.
- `backend/app/pst/errors.py`, `reader.py`: structured opening errors, legacy password flag
  detection, optional protection metadata, isolated corrupt records/folders and read warnings.
- `backend/app/pst/pdf.py`: local searchable reading copies, escaped text, embedded Noto
  fonts, quoted content, metadata/inventory, page breaks and explicit export resource limits.
- `backend/app/api/routes.py`: scoped requests, item/conversation/filtered PDF endpoints,
  exports tied to their original session, complete generation before starting a download.
- `frontend/src/App.tsx`, `api.ts`, archive/open/export/reader components: session selector,
  close/recent actions, archive-scoped API context, workspace reset, stale-response guards,
  PDF downloading/busy/error/retry states and actionable read errors.
- `desktop/pst_viewer.spec`, desktop workflow and `scripts/smoke_desktop.py`: font/license
  bundling and the same real-executable smoke test on macOS/Windows CI.

## Bugs found and resolved during review

1. Partial index caches erased corruption warnings on reopening. Only clean indexes are now
   cached; cache version 6 invalidates older snapshots. Truncated/malformed caches rebuild.
2. Duplicate sibling folder names shared IDs. IDs now include parent and sibling position.
3. A malformed message could stop the entire index. It now yields a warning and reading continues.
4. Optional password metadata errors could prevent access to otherwise readable folders.
   These now produce warnings/unknown metadata instead of aborting the open.
5. Inline images and download links could target the newly active archive. Requests and
   image URLs now retain an explicit session ID; closed-session links fail with 404.
6. Failed-open errors were cleared by the dialog's busy-state effect. Errors remain visible.
7. A delayed switch snapshot could overwrite a later open. Mutations are serialized and
   snapshot responses are guarded by operation tokens; Open is disabled during switching.
8. EML/MBOX HTML used viewer-only image URLs. Exports retain original CID references and
   original HTML. Unreadable attachments now fail rather than being silently omitted.
9. Concurrent cache writes shared a temporary path. Temporary files are unique and private.
10. The reader could remain in a loading state after clearing a selection. Its loading state
    now resets. Folder-specific export choices also match the displayed item kind.
11. Explicit invalid desktop startup paths silently reopened another file. They now surface
    the startup error. Folder-table failures no longer look like clean empty archives.
12. PDF shaping changed extracted Chinese characters. Latin/CJK text preserves original
    Unicode; complex-script runs retain shaping. PDFs were rendered and inspected.

## Verification

- Python 3.12: **120 passed, 2 skipped**, **83%** backend coverage (75% gate).
- Clean isolated Python 3.13 environment: **120 passed, 2 skipped**.
- Frontend: **24 passed**; Biome, TypeScript and production build pass without warnings.
- Ruff and mypy pass; runtime/dev Python audits and npm audit report zero known advisories.
- macOS app built successfully; the actual executable passes indexing, embedded-font PDF,
  switching, scoped reads, closing, invalid-file handling and unchanged-source assertions.
- Docker builds and passes PDF export against the public fixture mounted read-only.
- Synthetic multilingual/multipage PDF rendered and visually checked for pagination,
  margins, font rendering and searchable content.

The two backend skips depend on item types absent from the small public fixture.

Follow-up review added one shared libpff native-parser lock across archive sessions
(libpff itself is not thread-safe), retained PDF blob URLs for the lifetime of the
native save panel, cleared session IDs on close, bundled fonts/PDF licenses into
the Docker image, and verified the macOS save panel end-to-end: Save PDF opens the
native panel and Cancel leaves the reader intact.

## Explicit limits

- PDFs are normalized text reading copies, not reproductions of original HTML styling,
  inline images, attachment contents or calendar grids. Maximum 500 items, 5 million text
  characters and 20,000 blocks; over-limit exports fail rather than silently truncate.
- Missing glyphs are labeled with code points. Exact original typography, especially
  right-to-left paragraph layout, is not guaranteed.
- Legacy Outlook password flags do not require a password in libpff. This feature detects
  and explains them; it does not implement password cracking or new encryption support.
- Corrupt-file access is best effort through libpff, not repair or forensic recovery.
- One archive is displayed at a time; switching resets the view. Recent paths persist;
  multiple live sessions are not all restored on restart.
- Windows execution and signing/notarization were not performed on this Mac; Windows CI
  now runs the expanded packaged-app smoke test. A visual check of a saved PDF on each
  platform is still recommended.
