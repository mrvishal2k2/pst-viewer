# Archive switching and PDF export

Goal: keep several PST/OST archives open at once, and export searchable PDFs.

Implementation decisions:
- Keep several PST/OST files open, with a selector, close action and persistent recent paths.
  Each session has an opaque ID. All UI reads, attachments and exports use that ID so
  switching cannot redirect a pending request to another mailbox. Switching resets the view.
- Opening is transactional: validate a candidate before publishing it; an invalid, missing,
  inaccessible or unsupported file must not disturb any open archive. Deduplicate resolved
  paths and limit live archives to five. Close waits for in-flight requests to finish.
- Detect the legacy Outlook password property and explain that libpff reads it without a
  password (it is not file encryption). Do not invent a password API or claim PST repair.
  Classify unsupported encryption/version and invalid/truncated/corrupt files. Preserve
  readable items and display partial-index/folder warnings; never modify the input.
- Generate actual searchable PDFs locally with ReportLab: single item, complete conversation,
  or filtered view, with metadata, full available quoted text, attachment inventory,
  pagination and archive provenance. Use a consistent text reading layout rather than
  executing email HTML or fetching remote images. Bound export work and report errors in UI.
- Bundle font/license resources and update source, Docker, desktop and CI dependencies.

Implementation order:
1. Write archive/session/failure regression tests and observe failures. Implement the session
   manager and request leases, structured errors, password metadata and safe lifecycle.
2. Add a scoped API context, archive selector, recent files and close/open UI. Remount the
   workspace per session and test race/error behavior and scoped download URLs.
3. Write PDF content/pagination/security/filter tests and observe failures. Implement the PDF
   generator and endpoints; wire item, conversation and batch PDF downloads with errors.
4. Review main reader, session, API, UI and export flows for cross-archive mixing, failed opens,
   closing during work, truncated/unreadable content, oversized exports and stale UI responses.
   Run full checks/audits, render a synthetic PDF, and smoke-test the packaged app.

Review focus: identical IDs in different archives; failed opens preserving current state;
close/export races; malformed/encrypted/partial archives; long Unicode and hostile message
content; export errors and bounds; downloads remaining tied to their source archive.
