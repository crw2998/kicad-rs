# Notices

## KiCad

kicad-rs is a Rust translation of source code from KiCad
(<https://gitlab.com/kicad/code/kicad>), Copyright The KiCad Developers (see KiCad's
`AUTHORS.txt`), which is licensed under the GNU General Public License, version 3 or
later. Module and file mappings to the original C++ sources are recorded in the crate
documentation and `COVERAGE.md` files. Behavior is verified against `kicad-cli` 9.0.x.
The stroke font data in `crates/kicad-font/data/newstroke_data.txt` is derived from
KiCad's newstroke font.

kicad-rs is therefore distributed under the same terms: GPL-3.0-or-later (see `LICENSE`).
Anyone who receives a copy or a binary built from it is entitled to the corresponding
source under that license; this repository is that source. No warranty is provided.

## Third-party code: i_overlay

`third_party/i_overlay` is a vendored copy of the `i_overlay` 7.0.0 crate
(<https://github.com/iShape-Rust/iOverlay>), Copyright (c) 2023 iShape-Rust, available
under `MIT OR Apache-2.0`; its `LICENSE-MIT` and `LICENSE-APACHE` files are kept in that
directory. **It has been modified** by this project: a fix for an unbounded contour walk
in `OverlayGraph` extraction (hang/OOM on degenerate fill topologies); see
`crates/kicad-math/COVERAGE.md`. It is wired in via `[patch.crates-io]` in `Cargo.toml`.
The MIT/Apache terms are compatible with GPL-3.0-or-later; the combined work is
distributed under the GPL.

## Other dependencies

Other crates are fetched from crates.io at build time under their own licenses (see
`Cargo.lock`); `PLAN.md` ("Library map") records the GPL-compatibility review.
