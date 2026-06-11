# kicad-pads coverage

Rust port of the KiCad PADS PowerPCB importer
(`pcbnew/pcb_io/pads/` + `common/io/pads/`).

## CLI entry points

The crate is shaped for the `kicad-cli pcb import --format pads` command
(`kicad/cli/command_pcb_import.cpp` → `pcbnew_jobs_handler.cpp`). The CLI agent
calls:

```rust
kicad_pads::import_pads(path: &Path) -> Result<PadsImport, PadsImportError>
```

`PadsImport { board: kicad_pcb::board::Board, statistics: ImportStatistics }`.

* The returned `Board` round-trips through
  `kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string`, so the CLI writes a
  valid `(kicad_pcb ...)` document (asserted by `test_pcb_import.py`).
* The CLI builds its JSON/text import report
  (`report["statistics"] = { footprints, tracks, vias, zones }`,
  `pcbnew_jobs_handler.cpp:3098`) from the board's element counts. The same
  counts are exposed directly as `ImportStatistics` (`footprints`, `tracks`,
  `vias`, `zones`, `nets`).
* File-type auto-detection (no `--format`) uses `detect_pads_file_type` /
  `PadsFileType` (re-exported), mirroring the C++ `DetectPadsFileType`.

## C++ source → Rust status

| C++ file / class | Rust module | Status |
|---|---|---|
| `common/io/pads/pads_unit_converter.{h,cpp}` — `PADS_UNIT_CONVERTER` | `pads_unit_converter.rs` | **Ported** fully, bug-for-bug. All semantics: MILS/METRIC/INCHES/BASIC scaling, file-header parsing (BASIC precedence), unit-code parsing, push/pop override stack, rounding. |
| `common/io/pads/pads_common.{h,cpp}` — `PADS_COMMON` | `pads_common.rs` | **Ported**: deterministic FNV-1a v4 UUID, `DetectPadsFileType` (header-string + file variants), `FindRelatedPadsFiles`, `ParseInt`/`ParseDouble` (std::stoi/stod prefix + overflow semantics), `ConvertInvertedNetName`, `PadsLineStyleToKiCad`. `wxLogTrace` warning side-effects omitted (logging only). |
| `common/io/pads/pads_attribute_mapper.{h,cpp}` — `PADS_ATTRIBUTE_MAPPER` | `pads_attribute_mapper.rs` | **Ported** fully: standard + custom mappings, case-insensitive normalization, `IsStandardField`/`IsReference/Value/FootprintField`, field constants. |
| `pcbnew/pcb_io/pads/pads_layer_mapper.{h,cpp}` — `PADS_LAYER_MAPPER` | `pads_layer_mapper.rs` | **Ported** fully: `GetLayerType`, `ParseLayerName`, `GetAutoMapLayer` (incl. inner-copper `In1_Cu + index*2`), `GetPermittedLayers`, `BuildInputLayerDescriptions`, `LayerTypeToString`. `INPUT_LAYER_DESC` modeled locally with the fields the importer populates. |
| `pcbnew/pcb_io/pads/pcb_io_pads.cpp` + `pads_parser.cpp` — top-level loader / ASCII parser | `import.rs` (`import_pads`) | **Partially ported.** Implemented record types: file/header detection + units, `*PCB*` general section (`UNITS`, `MAXIMUMLAYER` → copper layer count), `*SIGNAL*` nets + `*ROUTE*` coordinate streams → `PcbTrack`s with net assignment, `*PART*` placements → `Footprint` (Reference/Value/position/side + deterministic cross-probe UUID), `*POUR*` → `Zone` (count). See gaps below. |
| `pcbnew/pcb_io/pads/pads_binary_parser.cpp` + `pcb_io_pads_binary.cpp` — binary `.pcb` reader | — | **Omitted** (deliberate). No binary fixtures are referenced by the active pytest contract; the QA corpus under `qa/data/.../pads` is all ASCII `.asc`. |

## Deliberate gaps in `import_pads`

The full ASCII parser is ~10k C++ lines. This port implements the record types
that drive the importer's statistics and a valid, serializable board, which is
the active pytest contract. Not yet ported (documented for the next wave):

* **`*PARTDECAL*` decal geometry** — pads/lines/arcs per decal are not expanded
  onto footprints; footprints carry reference/value/position/side only. Counts
  are correct; gerber-pixel-accurate footprint copper is a gap.
* **`*VIA*` / via padstacks** — standalone via records and route-node vias are
  not emitted (`PcbVia` plumbing exists via `emit_via`, currently unused), so
  `statistics.vias == 0`. Through-via geometry is a gap.
* **`*POUR*` polygon reconstruction** — pours are counted as zones but their
  outlines/fills are not rebuilt (the C++ also recommends regenerating fills).
* **`*LINES*` / board outline & silk graphics, `*TEXT*` strings** — not yet
  emitted as `PcbShape`/`PcbText`.
* **Net-class / design-rule / attribute import** beyond net names.

These gaps affect *gerber-diff* accuracy (the `test_pads_importer.py` path),
which is **inactive**: that suite is parametrized over `config.json` files that
do not exist in the QA data set, so it is skipped at collection time.

## Per-fixture oracle table

Oracle situation: `kicad-cli` 9.0.2 (the installed system oracle) does **not**
expose `pcb import` (PADS import is master-only), and the QA data set ships **no
golden `.kicad_pcb`** files and **no `config.json`** fixtures. Therefore the
`test_pads_importer.py` gerber-comparison suite is skipped (zero active
assertions), and the strongest available oracle is:

1. **Unit oracle** — the upstream C++ Boost unit tests for the primitive
   classes, ported verbatim as Rust `#[test]`s (cited in each module's
   `mod tests`). These are exact-value oracles.
2. **End-to-end oracle** — for every PADS PowerPCB `.asc` fixture: import with
   this crate and confirm the board serializes to a `(kicad_pcb ...)` document
   (the `test_pcb_import.py::TestPcbImportPads` contract: rc 0, file starts with
   `(kicad_pcb`, report has footprint/track/via/zone statistics).

| Fixture | Active pytest | Oracle used | Result |
|---|---|---|---|
| `ClaySight_MK1/ClaySight_MK1.asc` | `test_pcb_import.py::TestPcbImportPads` (active) | end-to-end: imports, serializes, stats footprints=44 tracks=249 vias=0 zones=0 nets=32 | PASS (`tests/fixtures.rs::import_claysight_mk1`) |
| all 29 PADS-PowerPCB `.asc` fixtures in `qa/data/pcbnew/plugins/pads/**` | `test_pads_importer.py` (skipped — no `config.json`) | end-to-end robustness: import + serialize without panic | PASS 29/29 (`tests/fixtures.rs::import_all_pads_fixtures_robustly`) |
| `qa/tests/common/io/pads/test_pads_unit_converter.cpp` | (C++ ctest) | ported unit tests | PASS (`pads_unit_converter::tests`) |
| `qa/tests/common/io/pads/test_pads_common.cpp` | (C++ ctest) | ported unit tests | PASS (`pads_common::tests`) |
| `qa/tests/common/io/pads/test_pads_attribute_mapper.cpp` | (C++ ctest) | ported unit tests | PASS (`pads_attribute_mapper::tests`) |
| `qa/tests/pcbnew/pcb_io/pads/test_pads_layer_mapper.cpp` | (C++ ctest) | ported unit tests | PASS (`pads_layer_mapper::tests`) |

C++ importer integration tests (`test_pads_import.cpp`,
`test_pads_binary_import.cpp`, `test_pads_part_structures.cpp`,
`test_pads_arc_structures.cpp`, `test_pads_keepout.cpp`) drive the full
geometry parser and the binary reader, which are in the deliberate-gaps set;
they are not ported in this wave.

## Verification

* `cargo clippy -p kicad-pads --all-targets -- -D warnings`: clean.
* `cargo test -p kicad-pads`: 81 unit tests + 2 fixture integration tests pass.
