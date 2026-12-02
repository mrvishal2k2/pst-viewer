# Security policy

## Scope

This is a local-first, read-only viewer. It binds to loopback, serves its own UI,
and does not upload or transmit mailbox contents. The most important security
properties are:

- the API is not reachable from other machines;
- other websites cannot drive the local API;
- message HTML cannot execute scripts or load remote images without consent;
- the source archive is never modified;
- the local index cache is written with owner-only permissions where the
  platform supports it, and its contents are documented in the README;
- CSV exports neutralize spreadsheet formulas, and export headers/filenames are
  stripped of control characters.

## Reporting a vulnerability

Do **not** open a public issue for a vulnerability. Use GitHub's private
"Report a vulnerability" flow (Security tab → Advisories) so a fix can be prepared
before disclosure.

Please include:

- affected version or commit;
- steps to reproduce;
- impact (for example: cross-origin API access, script execution in a message
  body, path traversal, local file disclosure);
- any suggested fix.

**Never attach a real PST/OST file or personal mail.** A minimal description or a
synthetic fixture is enough.

## Supported versions

Security fixes are applied to the latest release. This project is maintained on a
best-effort basis; there is no formal SLA unless a commercial support agreement
says otherwise.

## Hardening notes for operators

- Run the server on `127.0.0.1` only. Docker examples publish it to loopback.
- If you expose it through a reverse proxy, add authentication and TLS at the
  proxy; the app itself has no user accounts.
- Treat the PST as untrusted input: attachments are never executed, and HTML is
  sanitized, but malformed archives can still cause parser failures.


Archive sessions are explicitly scoped in UI requests and downloads. Closing an
archive prevents new reads but lets an existing request finish before disposing
its native reader. Recent paths are persisted separately from mailbox caches.
PST password flags are not a security boundary: libpff reads legacy Outlook
password-protected archives without authentication. Do not rely on that flag to
protect a mailbox on disk; use operating-system file permissions or encrypted
storage. PDF generation does not execute message HTML or fetch external content.
