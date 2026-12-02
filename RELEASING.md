# Release checklist

This repository is prepared for a public alpha. The remaining steps need the
repository owner because they publish something outside the checkout.

## 1. Pre-flight

```bash
./scripts/check.sh
./scripts/audit.sh
```

Both must pass. Then confirm:

- [ ] `git status --ignored` shows no `data/`, `*.pst` outside
      `backend/tests/fixtures/`, `HANDOFF.md`, `.commandcode/`, or `video/` staged.
- [ ] `backend/tests/fixtures/libyal-outlook.pst` matches the SHA-256 in its
      README (CI verifies this too).
- [ ] `LICENSE`, `NOTICE`, and `licenses/` are present and up to date with the
      dependency pins.
- [ ] `README.md` reflects what actually ships. The cache section is part of the
      privacy claim.
- [ ] The version in `frontend/package.json` and
      `desktop/pst_viewer.spec` (`CFBundleShortVersionString`) matches the tag.

## 2. First commit and hosted CI

From a clean checkout:

```bash
git add .
git commit -m "Initial public preview"
git branch -M main
git remote add origin git@github.com:<owner>/<repo>.git
git push -u origin main
```

Watch the `CI` workflow. It now runs the backend tests against the public
fixture, so the archive reader is exercised without a private mailbox. The
`dependencies` job re-runs pip-audit and npm audit.

## 3. Tag a preview

```bash
git tag -a v0.1.0 -m "PST Viewer 0.1.0 (early preview)"
git push origin v0.1.0
```

The `Desktop builds` workflow builds macOS and Windows bundles, smoke-tests the
packaged app against the fixture, checks the bundled notices, and creates a
GitHub release with both zip files.

## 4. Signing

The release artifacts are **unsigned**. Before encouraging non-technical users
to download them, follow [desktop/SIGNING.md](desktop/SIGNING.md). Signing needs
an Apple Developer ID and a Windows code-signing certificate; neither is in the
repository.

## 5. After release

- Open the release page and verify both assets download.
- Run the macOS bundle on a clean account (Gatekeeper) and the Windows zip on a
  clean machine (SmartScreen). The unsigned warning is expected.
- Publish the SHA-256 of each zip next to the release.
- Keep `HANDOFF.md` and the private archive out of the public repository.
