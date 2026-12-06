# Desktop app

The desktop build wraps the local web app in a native window with
[pywebview](https://pywebview.flowrl.com/). The Python server still runs on
loopback; the window simply points at it. No browser, no terminal, no upload.

- macOS: `PST Viewer.app` bundle (packaged as `.dmg` and `.zip` in releases), with `.pst`/`.ost` viewer associations.
- Windows: portable `PST Viewer` folder (`PST Viewer.exe`, packaged as `.zip`) plus Inno Setup installer (`PST-Viewer-windows-setup.exe`).

## Build

```bash
./scripts/setup.sh              # once, creates .venv and builds the UI
./desktop/build.sh              # macOS
```

Windows (PowerShell):

```powershell
.\desktop\build_windows.ps1
```

The same commands run in CI on macOS and Windows runners; see
`.github/workflows/desktop.yml`.

Outputs:

| Platform | Path |
| --- | --- |
| macOS | `dist/PST Viewer.app` |
| Windows (portable) | `dist/PST Viewer/PST Viewer.exe` & `dist/PST-Viewer-windows.zip` |
| Windows (installer) | `dist/PST-Viewer-windows-setup.exe` (when Inno Setup 6 is installed) |

## Run

Double-click the app, or from a terminal:

```bash
"dist/PST Viewer.app/Contents/MacOS/PST Viewer" "/path/to/archive.pst"
```

On Windows:

```powershell
& ".\dist\PST Viewer\PST Viewer.exe" "C:\path\to\archive.pst"
```

Without a path, the app reopens the last archive. Data (last path, index cache)
lives in the platform application-data directory. The cache contains extracted
metadata and body text, not just the file path; delete the directory to remove
it. See the privacy section of the main README.

- macOS: `~/Library/Application Support/PST Viewer`
- Windows: `%APPDATA%\PST Viewer`
- Linux: `~/.local/share/pst-viewer`

Override it with `PST_DATA_DIR`.

A `--headless` flag starts only the HTTP server, which is useful for smoke
tests:

```bash
"dist/PST Viewer.app/Contents/MacOS/PST Viewer" --headless --port 8099
curl http://127.0.0.1:8099/api/health
```

## Icon

The bundle uses `desktop/icon.icns` (macOS) and `desktop/icon.ico` (Windows).
They are generated from `desktop/icon.png` by `desktop/make_icon.py`:

```bash
.venv/bin/pip install pillow
.venv/bin/python desktop/make_icon.py
```

Replace `icon.png` with your own artwork (1024×1024, transparent margins) and
rerun the script to regenerate all sizes.

## Signing and notarization

The CI artifacts are **unsigned**. See [SIGNING.md](SIGNING.md) for the Apple
Developer ID / Authenticode setup, local signing commands, notarization, and the
CI secret names. On macOS, Gatekeeper may refuse an unsigned first launch;
right-click → Open, or clear the quarantine flag on your own build:

```bash
xattr -dr com.apple.quarantine "dist/PST Viewer.app"
```

On Windows, SmartScreen may warn. Signing needs an Apple Developer ID and a
Windows code-signing certificate; add those as CI secrets before distributing
builds publicly.

## File associations

The macOS `Info.plist` declares `.pst`/`.ost` as viewer types, so "Open With"
works once the app is installed in `/Applications`. On Windows, the Inno Setup
installer ([installer_windows.iss](installer_windows.iss)) registers per-user
`OpenWithProgids` for `.pst`/`.ost`; the portable `.zip` runs directly without
writing registry entries.

## Notes and limits

- One window, up to five open archives with a selector; one archive is displayed at a time.
- PDF export runs locally in the bundle; embedded fonts and their licenses are included.
- Re-launching the app while another instance is running starts a second
  instance; single-instance locking is not implemented yet.
- `tkinter` is excluded to keep the bundle small. The in-app "Choose a file"
  button opens pywebview's native dialog on the GUI main thread; the browser
  build uses osascript/PowerShell/zenity instead. Typing a path always works.
- Message sanitization uses nh3 and lxml; their licenses are included in
  `licenses/` alongside the libpff terms.
- The bundled `pypff` wheel statically links libpff (LGPL-3.0-or-later). The
  bundle includes `LICENSE`, `NOTICE`, and `licenses/`. See
  [licenses/README.md](../licenses/README.md) for the source location and the
  relinking steps a redistributor must verify; the AGPL source alone does not
  satisfy the LGPL for a statically linked binary.
