# Release checklist

## 1. Pre-flight

```bash
./scripts/check.sh
./scripts/audit.sh
```

Confirm before tagging:

- [ ] `git status` is clean, with no personal archives or `data/` files staged.
- [ ] `backend/tests/fixtures/libyal-outlook.pst` matches the SHA-256 in its README (`CI` verifies this too).
- [ ] `LICENSE`, `NOTICE`, and `licenses/` match the current dependency pins.
- [ ] `README.md` accurately documents what ships (including cache behavior and privacy claims).
- [ ] The release version matches across:
      - `frontend/package.json` (`version`)
      - `desktop/pst_viewer.spec` (`CFBundleShortVersionString`)
      - `desktop/installer_windows.iss` (`MyAppVersion`)
      - `rust-rewrite/desktop/src-tauri/tauri.conf.json` (`version`)
      - `rust-rewrite/desktop/package.json` (`version`)
      - `rust-rewrite/Cargo.toml` and `rust-rewrite/desktop/src-tauri/Cargo.toml` (`version`)

## 2. Verify CI on `main` and tag the release

Wait for the `CI` workflow to pass on `main` (backend Python 3.12/3.13 tests against the fixture, frontend checks, and `pip-audit` / `npm audit`), then push an annotated `vX.Y.Z` tag:

```bash
git tag -a vX.Y.Z -m "PST Viewer X.Y.Z"
git push origin vX.Y.Z
```

The `.github/workflows/desktop.yml` workflow builds macOS and Windows bundles (both the standard Python/PyInstaller builds and the `-rust` Tauri builds), smoke-tests the packaged apps, checks bundled notices, generates `SHA256SUMS.txt`, and drafts the GitHub Release with:

- `PST-Viewer-macos.dmg` & `PST-Viewer-macos.zip`
- `PST-Viewer-windows-setup.exe` & `PST-Viewer-windows.zip`
- `PST-Viewer-rust-macos.dmg` & `PST-Viewer-rust-macos.zip`
- `PST-Viewer-rust-windows-setup.exe` & `PST-Viewer-rust-windows.zip`
- `SHA256SUMS.txt`

## 3. Signing

Preview artifacts are **unsigned** unless code signing secrets are configured; see [desktop/SIGNING.md](desktop/SIGNING.md) for Apple Developer ID notarization and Windows Authenticode setup.

## 4. After release

- Open the GitHub Release page and verify all 5 assets download cleanly.
- Verify checksums against `SHA256SUMS.txt`.
- Test the macOS `.dmg`/`.app` and Windows `.exe` installer / portable `.zip` on clean machines (Gatekeeper / SmartScreen prompts are expected for unsigned builds).
