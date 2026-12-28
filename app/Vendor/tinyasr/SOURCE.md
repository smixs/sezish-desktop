# tinyasr, vendored

- Source: https://github.com/dkaraush/tinyasr, commit `39021c5372df3d311c9968583c60331e03ab097b` (2026-12-23)
- License: GPL-3.0-or-later, see `LICENSE`
- Unmodified; the repository's `web/`, `models/` and benchmark files are left out.

`scripts/make-tinyasr.sh` builds `Vendor/CTinyAsr.xcframework` from this folder. The built
library is committed, so `swift build` needs no Rust toolchain.
