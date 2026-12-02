# Signing and notarization

The build scripts produce unsigned artifacts. This page covers producing
distributable, signed builds. **Certificates are not in this repository** — the
commands below need your own Apple/Windows credentials.

## macOS

You need an Apple Developer membership and a **Developer ID Application**
certificate.

1. Create/export the certificate from Keychain Access as a `.p12` with a
   password.
2. Install it in your login keychain (or a temporary keychain on CI).
3. Store notarization credentials once:

```bash
xcrun notarytool store-credentials "PSTViewer" \
  --apple-id "you@example.com" \
  --team-id "TEAMID" \
  --password "app-specific-password"
```

4. Build and sign:

```bash
./desktop/build.sh
APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
APPLE_NOTARY_PROFILE="PSTViewer" \
./desktop/sign_macos.sh
```

The script signs with the hardened runtime and the entitlements in
`desktop/entitlements.plist`, verifies the signature, zips the app, submits it to
`notarytool`, waits, then staples the ticket. `spctl --assess` is run as a final
check.

Without notarization (local testing only):

```bash
APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
./desktop/sign_macos.sh
```

For a throwaway local check, ad-hoc signing also works:

```bash
codesign --force --deep --sign - "dist/PST Viewer.app"
codesign --verify --deep --strict "dist/PST Viewer.app"
```

## Windows

You need an Authenticode code-signing certificate (OV or EV). Export it as a
`.pfx`, install the Windows SDK, then:

```powershell
$env:WINDOWS_CERTIFICATE_PATH = "C:\certs\pst-viewer.pfx"
$env:WINDOWS_CERTIFICATE_PASSWORD = "..."
.\desktop\sign_windows.ps1
```

The script finds `signtool.exe`, signs `dist\PST Viewer\PST Viewer.exe` with
SHA-256 and a timestamp, and verifies it. SmartScreen reputation still builds
over time; an EV certificate starts with more trust.

## CI secrets

The desktop workflow currently uploads unsigned artifacts. Once certificates are
available, extend `.github/workflows/desktop.yml` with these repository secrets:

| Secret | Purpose |
| --- | --- |
| `MACOS_CERTIFICATE` | base64 of the Developer ID `.p12` |
| `MACOS_CERTIFICATE_PASSWORD` | password for the `.p12` |
| `MACOS_SIGNING_IDENTITY` | e.g. `Developer ID Application: Name (TEAMID)` |
| `APPLE_ID` | Apple account for notarization |
| `APPLE_TEAM_ID` | Apple team id |
| `APPLE_APP_PASSWORD` | app-specific password |
| `WINDOWS_CERTIFICATE` | base64 of the `.pfx` |
| `WINDOWS_CERTIFICATE_PASSWORD` | password for the `.pfx` |

On macOS, import the certificate into a temporary keychain before running
`desktop/sign_macos.sh`; on Windows, decode the `.pfx` and run
`desktop/sign_windows.ps1`. Keep signing steps conditional on the secrets being
present so forks and pull requests still build.

## What signing does and does not change

- Signing verifies the publisher and protects the binary from tampering.
- Notarization lets Gatekeeper launch the macOS app without the right-click
  workaround.
- Neither changes the app's behavior, telemetry, or network access. The viewer
  remains local-only.
