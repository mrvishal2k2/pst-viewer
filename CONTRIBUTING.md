# Contributing

Thanks for helping improve the PST viewer. This project reads a proprietary
archive format, so small parsing mistakes matter — tests and sample files are
more valuable than large refactors.

## Before you start

- Read [CLA.md](CLA.md). Submitting a pull request means you accept it.
- For security issues, follow [SECURITY.md](SECURITY.md) instead of opening a
  public issue.
- **Never attach a real mailbox, PST, OST, or screenshots of personal mail** to an
  issue, PR, or discussion. Reproduce with a synthetic or public fixture, or
  describe the structure instead.

## Development setup

Requirements: Python 3.12+, Node.js 22+. `libpff-python` ships wheels for macOS,
Windows, and Linux; a C compiler is only needed on platforms without one.

```bash
./scripts/setup.sh
./scripts/start.sh "/path/to/archive.pst"
```

Dev servers:

```bash
.venv/bin/python -m uvicorn backend.app.main:app --reload --host 127.0.0.1 --port 8000
npm --prefix frontend run dev
```

## Checks

Run the same checks CI runs before opening a PR:

```bash
./scripts/check.sh
```

That runs Ruff, mypy, the backend suite with a 75% coverage floor, Biome, the
TypeScript typecheck, Vitest, and the production build.

Archive-level tests run by default against the bundled CC-BY-4.0 sample, so a
fresh checkout and CI exercise the reader without a private mailbox. Point
`PST_PATH` at another archive to run the generic checks against it:

```bash
PST_PATH=/path/to/archive.pst .venv/bin/python -m pytest backend/tests -q
```

Keep new archive tests content-independent. Exact counts, subjects, and folder
assertions belong in `backend/tests/test_pst_fixture.py`, which only runs for the
bundled fixture. Add binary fixtures only when they are redistributable and
record the source, license, and SHA-256 in `backend/tests/fixtures/README.md`.

Frontend logic is covered with Vitest:

```bash
npm --prefix frontend run test
```

## Code guidelines

- Keep the backend parser in `backend/app/pst/`. The web layer should not contain
  format knowledge.
- Every parsing change needs a test. If a test needs an archive, gate it behind
  `PST_PATH` and keep the assertions independent of one person's mailbox where
  possible.
- Frontend: TypeScript, functional components, plain CSS in `styles.css`. No new
  UI framework without a discussion.
- Avoid adding telemetry, network calls, or uploads. This is a local-first tool.
- Keep the app read-only. Do not add code that writes to the source archive.

## Pull requests

- One logical change per PR.
- Include what changed, why, and how you verified it.
- Note any PST quirks you hit (message class, property id, encoding).
- Screenshots are welcome only for neutral/synthetic content.

## Good first issues

Parsing coverage, encoding edge cases, accessibility, and documentation are the
best places to start. If you have a PST that fails in a specific way, describe the
property ids and structure — not the contents.
