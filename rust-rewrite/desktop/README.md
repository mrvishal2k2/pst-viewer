# PST Viewer Desktop (Tauri 2)

Desktop wrapper around `pst-server` using Tauri 2.

## Prerequisites

- Rust toolchain (`1.82+`)
- Node.js + npm (for the `@tauri-apps/cli` wrapper)
- Platform WebView dependencies (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux)

## Setup

```sh
cd rust-rewrite/desktop
npm install
```

## Development

```sh
cd rust-rewrite/desktop
npm run tauri dev
```

Or run Cargo directly from `rust-rewrite/desktop/src-tauri` (note `desktop/src-tauri` is excluded from the root Cargo workspace and carries its own `[patch.crates-io]` for `vendor/outlook-pst-ost`):

```sh
cd rust-rewrite/desktop/src-tauri
cargo run -- /path/to/archive.pst
```

## Build bundle

```sh
cd rust-rewrite/desktop
npm run tauri build
```

Bundles `static/`, `crates/server/fonts/`, `LICENSE`, `NOTICE`, app icons, and `.pst`/`.ost` file associations.

## CLI options

The desktop binary supports the same startup flags as `desktop/main.py`:

- `[archive]` — optional path to a `.pst` or `.ost` file (sets `PST_PATH`).
- `--port <port>` — bind a specific loopback port instead of an ephemeral free port (`0`).
- `--headless` — start the HTTP server without creating a Tauri window, print the `http://127.0.0.1:<port>` URL, and wait for Ctrl-C.
- `--frozen` — force platform user-data directory behavior (`PST_FROZEN=1`), enabled automatically in release builds.

At startup, the app binds `127.0.0.1:<port>`, starts `pst_server::run_with_listener` on a background Tokio thread, waits for `GET /api/health` to return `200`, and then opens the `1440x900` (min `900x600`) `"PST Viewer"` window pointing at the bound URL.
