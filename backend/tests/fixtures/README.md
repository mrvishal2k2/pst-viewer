# Test fixtures

## `libyal-outlook.pst`

- **Source:** <https://github.com/libyal/testdata/blob/main/pst/outlook.pst>
  (raw download: <https://raw.githubusercontent.com/libyal/testdata/refs/heads/main/pst/outlook.pst>)
- **Copyright:** the libyal project and contributors.
- **License:** [Creative Commons Attribution 4.0 International](https://creativecommons.org/licenses/by/4.0/)
  (the `libyal/testdata` repository license).
- **SHA-256:** `df01707f76d0e24ab913cf1ffeffa6eaf9c1d590e02102c7ed26bb3ac51d4e24`
- **Contents:** a two-message Outlook 2003 welcome mail (one copy in `Inbox`,
  one in `Recovered_Group2`), eleven JPEG attachments, plus the empty default
  Outlook folders.

It is the public sample used by libpff's own test suite. The integration tests
index it by default, so CI exercises the reader without needing a private
mailbox. It contains no personal data.

This is the only mailbox file allowed in the repository. Do not replace it with
a real archive; see `CONTRIBUTING.md`.
