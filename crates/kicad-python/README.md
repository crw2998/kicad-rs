# kicad-python — `pcbnew` for Python, backed by kicad-rs

An importable Python package named **`pcbnew`** that implements the part of
KiCad 9.0's SWIG `pcbnew` API that the
[Fabrication Toolkit](https://github.com/bennymeg/Fabrication-Toolkit)
plugin uses, on top of the kicad-rs Rust board model, plotter, Excellon +
drill-map writer, IPC-D-356 writer and zone filler.

The point is to run the **unmodified** plugin: its own Python code and
`transformations.csv` decide JLCPCB BOM/CPL corrections, and its headless CLI
produces the whole manufacturing set (Gerbers, drill files and maps, IPC
netlist, BOM, placement, archive) without KiCad installed.

* `pcbnew.__backend__ == "kicad-rs"`; `GetBuildVersion()` is
  `9.0.2+kicad-rs.<version>` (the `9.0` prefix selects the plugin's KiCad 9
  code paths); `__kicad_rs_version__` / `__kicad_rs_revision__` name the
  Rust build (git revision embedded at build time, `-dirty` when built from
  a modified tree).
* KiCad's own `_pcbnew` is never imported, proxied or used as a fallback,
  and `kicad-cli` is never run.
* What is and is not supported: [COMPATIBILITY.md](COMPATIBILITY.md).

## Layout

| Path | What |
| --- | --- |
| `src/` | PyO3 extension `pcbnew._pcbnew_rs` (handles over the Rust model) |
| `python/pcbnew/` | the public package: SWIG-compatible names, value types, overloads |
| `python/pcbnew/_constants.py` | KiCad 9.0.2 enum values (layers, attributes, plot formats…) |
| `python/pcbnew/kicad_rs_host.py` | host-only helpers (active board, plugin registry) — not KiCad API |
| `tests/` | pytest suite, oracle harness, fixtures |
| `scripts/` | venv + wheel build helpers |
| `../../third_party/fabrication-toolkit/` | the pinned plugin, vendored unmodified (`PINNED.md`) |

## Build and install

Requirements: Rust (stable), Python ≥ 3.10, and — to run the Fabrication
Toolkit — wxPython (the plugin imports `wx` even in CLI mode; on Debian
`apt install python3-wxgtk4.0`).

```sh
# 1. an isolated venv: no system site-packages (so KiCad's pcbnew.py cannot
#    shadow or back this package), real wxPython exposed via a wx-only path
crates/kicad-python/scripts/make-venv.sh ~/.venvs/kicad-rs-pcbnew

# 2. build the abi3 wheel with maturin and install it into that venv
CARGO_TARGET_DIR=/tmp/kicad-rs-target \
  crates/kicad-python/scripts/build-install.sh ~/.venvs/kicad-rs-pcbnew ./wheels
```

The wheel (`kicad_rs_pcbnew-<ver>-cp310-abi3-*.whl`) installs a package
called `pcbnew` into the venv only; it does not touch a system KiCad
installation.

## Run the Fabrication Toolkit headlessly

```sh
cp -r my-board /tmp/my-board-copy          # the plugin writes next to the board
cd third_party/fabrication-toolkit
~/.venvs/kicad-rs-pcbnew/bin/python -m plugins.cli \
    --path /tmp/my-board-copy/board.kicad_pcb \
    --autoTranslate --nonInteractive --noBackup
ls /tmp/my-board-copy/production
```

Pass `--autoTranslate` explicitly (the CLI default is off). Note that the
plugin can fail *without* a non-zero exit status (it logs
`Fabrication Toolkit - Error...` or, for unreadable boards, dies in its
worker thread): check for the expected files in `production/`.

## Tests

```sh
VENV=~/.venvs/kicad-rs-pcbnew
$VENV/bin/python -m pytest crates/kicad-python/tests          # unit + differential
cargo test -p kicad-python                                    # Rust-side (none needed beyond the crates)
```

The differential tests run the same pinned plugin under official KiCad 9.0.2
pcbnew (`KICAD_OFFICIAL_PYTHON`, default `/usr/bin/python3`) in a separate
interpreter and compare every artifact; without the oracle they fail
(set `KICAD_RS_ALLOW_NO_ORACLE=1` to skip them explicitly).

A full report (fixtures + optional hardware boards):

```sh
/usr/bin/python3 crates/kicad-python/tests/harness/run_differential.py \
    --rs-python $VENV/bin/python \
    --plugin-root third_party/fabrication-toolkit \
    --out /tmp/fabdiff-report [--hardware-root /path/to/phasedarray]
```

Fixtures are regenerated (rarely) with official pcbnew:
`/usr/bin/python3 crates/kicad-python/tests/fixtures/generate_fixtures.py`.

## Licensing

The bindings follow the workspace license (GPL-3.0-or-later). The vendored
Fabrication Toolkit is Apache-2.0; its license and a hash manifest are kept
with it in `third_party/fabrication-toolkit/`.
