# PST Viewer — Rust Rewrite

A Rust port of the PST Viewer backend and desktop wrapper, built on Axum and the vendored [`outlook-pst-ost`](vendor/outlook-pst-ost) crate.

## Layout

- `crates/pst-core` — data models (`MessageRecord`, `FolderRecord`, `ThreadGroup`, `AttachmentSummary`), HTML sanitization and quoted-reply splitting (`render.rs`, `html5_entities.rs`), message threading (`thread.rs`), and recurrence parsing (`recurrence.rs`).
- `crates/server` — Axum HTTP server (`lib.rs`, `main.rs`), `outlook-pst-ost` MAPI reader and background indexer (`engine.rs`, `reader.rs`), multi-archive session manager (`archives.rs`), versioned gzip cache (`cache.rs`), query/filter/sort/pagination (`query.rs`), EML/CSV/ICS/VCF/MBOX/ZIP export (`export.rs`), `genpdf` PDF export (`pdf.rs`), Office attachment text preview (`preview.rs`), loopback security middleware (`security.rs`), and platform data paths (`paths.rs`).
- `crates/server/fonts` — bundled Noto Sans fonts (`NotoSans-Regular.ttf`, `NotoSansDevanagari-Regular.ttf`, `NotoSansArabic-Regular.ttf`, `NotoSansSC-Regular.ttf`, plus `OFL.txt` and `OFL-CJK.txt`) used for PDF export.
- `static` (and `crates/server/static`) — prebuilt React frontend assets served from `/` when present.
- `vendor/outlook-pst-ost` — vendored copy of `outlook-pst-ost` `1.3.0` (patched via `[patch.crates-io]`), with `row_ids_in_index_order` added in `src/ltp/table_context.rs`.
- `desktop` — Tauri 2 desktop wrapper (`desktop/src-tauri`, excluded from the root Cargo workspace).

## Build & Run

```sh
cd rust-rewrite
cargo build --release
./target/release/pst-server
# or open an archive directly via PST_PATH=/path/to/archive.pst
```

Listens on `http://127.0.0.1:8000` by default (configurable via `PORT`). The frontend can also be rebuilt into `static/` from `../frontend`.

## Tests

```sh
cd rust-rewrite
cargo check --offline --workspace --tests
cargo test --offline --workspace
```

The test suite includes unit tests across `pst-core` and `pst-server` as well as `samples_test.rs`, which opens and validates `../samples/{workplace-full.pst,support-desk.pst,offline-cache.ost,feature-showcase.pst}` against the HTTP API.
