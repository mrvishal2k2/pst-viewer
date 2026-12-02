# Third-party licenses

| File | Covers |
| --- | --- |
| [`GPL-3.0.txt`](GPL-3.0.txt) | GNU GPL v3, the base license for libpff. |
| [`LGPL-3.0.txt`](LGPL-3.0.txt) | GNU LGPL v3 additional permissions, used by libpff/pypff. |
| [`nh3-MIT.txt`](nh3-MIT.txt) | nh3, the Rust HTML sanitizer. |
| [`lxml-BSD.txt`](lxml-BSD.txt) | lxml, the HTML/XML parser. |
| [`lxml-THIRD-PARTY.txt`](lxml-THIRD-PARTY.txt) | Third-party notices bundled with lxml. |
| [`reportlab-LICENSE.txt`](reportlab-LICENSE.txt) | ReportLab Toolkit, used for PDF reading copies. |
| [`pillow-LICENSE.txt`](pillow-LICENSE.txt) | Pillow, used by ReportLab. |
| [`uharfbuzz-LICENSE.txt`](uharfbuzz-LICENSE.txt) | uharfbuzz, used for complex-script shaping (Apache-2.0). |
| [`pywebview-BSD.txt`](pywebview-BSD.txt) | pywebview, native desktop window wrapper (BSD-3-Clause). |
| [`../backend/app/pst/fonts/OFL.txt`](../backend/app/pst/fonts/OFL.txt) | Noto Sans/Arabic/Devanagari fonts. |
| [`../backend/app/pst/fonts/OFL-CJK.txt`](../backend/app/pst/fonts/OFL-CJK.txt) | Noto Sans SC static instance. |

## libpff / pypff

- **Version:** `libpff-python==20260926` (see `backend/requirements.txt`).
- **Upstream:** <https://github.com/libyal/libpff>
- **License:** LGPL-3.0-or-later (the repository ships `COPYING` for the GPL and
  `COPYING.LESSER` for the LGPL additional permissions).
- **Copyright:** Joachim Metz and the libyal contributors.

The Python wheel is unmodified. Its extension statically links libpff and zlib,
so the desktop bundle is a combined work under the LGPL. What this repository
does:

1. Ships both license texts and the upstream source location in every source
   distribution and packaged build.
2. Keeps `desktop/build.sh` and `desktop/build_windows.ps1` reproducible so a
   recipient can rebuild the bundle with their own libpff build.
3. Records the exact pinned version, so the corresponding source is identifiable.

What a **redistributor** still needs to check:

- LGPL section 4 requires a way to relink the combined work with a modified
  libpff. Static linking makes that harder; shipping a shared `libpff` build, or
  the object files plus build instructions, is the safest route.
- If you patch libpff or pypff, publish those modifications under the LGPL and
  include them in your corresponding source. The AGPL source of this project is
  not a substitute for that.
- Keep the notices and license texts next to the binary. The PyInstaller spec
  copies `LICENSE`, `NOTICE`, and this directory into the app bundle.

This is engineering documentation, not legal advice. Have counsel review your
distribution if the distinction matters to you.

## Public test fixture

`backend/tests/fixtures/libyal-outlook.pst` comes from
<https://github.com/libyal/testdata> and is licensed under
[CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribution and the
file checksum are in `backend/tests/fixtures/README.md`.
