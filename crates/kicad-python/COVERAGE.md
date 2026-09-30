# kicad-python coverage

Source of truth: KiCad **9.0.2** `pcbnew/python/swig/*.i` and the C++ they
wrap (tag `9.0.2`, commit `5526fba1`). The user-facing surface and the
support matrix are in [COMPATIBILITY.md](COMPATIBILITY.md); this file maps
the C++/SWIG sources to the port.

| C++ / SWIG source | Port | Status |
| --- | --- | --- |
| `pcbnew.i` / `pcbnew.py` module functions (`LoadBoard`, `GetBoard`, `SaveBoard`, `CreateEmptyBoard`, `GetBuildVersion`, `FromMM`/`ToMM`/`FromMils`/`ToMils`) | `python/pcbnew/__init__.py`, `src/board.rs`, `src/version.rs` | Ported (`LoadBoard` returns `None` on failure like 9.0.2; `SaveBoard` writes the board file only). |
| `layer_ids.i`, `footprint.h` `FOOTPRINT_ATTR_T`, `plotter.h` `PLOT_FORMAT`, `plotprint_opts.h` `DRILL_MARKS`, `eda_angle.h` `EDA_ANGLE_T`, `padstack.h` enums | `python/pcbnew/_constants.py` | Ported (values checked against the oracle). |
| `common/layer_id.cpp` `LayerName(int)` | `kicad_pcb::board::standard_layer_name_raw` | Ported for board layer numbers (incl. the arithmetic `InN.Cu`/`User.N` fallback); schematic/GAL ids raise. |
| `math/vector2d.h`, `math/box2.h`, `geometry/eda_angle.h` (SWIG value types) | `python/pcbnew/__init__.py` | Ported in Python with 9.0.2 semantics (`BOX2::m_init`, truncating `Centre`, `Normalize180` = (-180, 180]). |
| `board.i` / `board.cpp` (`GetFootprints`, `Zones`, layers, `GetStandardLayerName`, `GetDesignSettings`, `GetTitleBlock`, `GetProject`, `BuildConnectivity`, `Add`/`Remove`) | `src/board.rs`, `src/state.rs` | Ported subset (see COMPATIBILITY.md). |
| `board_design_settings.i` | `BOARD_DESIGN_SETTINGS` (Python) + `PyBoard::ds_*` | Mask/paste members, aux/grid origin, thickness. |
| `footprint.i` / `footprint.cpp` (`HasFieldByName`, `GetFieldByName`, `GetFieldText`, `Duplicate`, `SetOrientation`, `SetPosition`, attributes) | `src/footprint.rs`, `kicad_pcb_tools::geom::{set_footprint_orientation, set_footprint_position}` | Ported (orientation/position are exact 9.0.2 ports in kicad-pcb-tools). |
| `pad.i` / `pad.cpp` `GetBoundingBox` | `src/footprint.rs` → `kicad_pcb_painter::bbox::pad_bounding_box` | Ported (exact `BuildEffectiveShapes` bbox incl. hole). |
| `pcb_field.i` | `PyField` / `PCB_FIELD` | Ported subset. |
| `zone.i`, `zone_filler.i` / `zone_filler.cpp` | `PyZone`, `PyBoard::fill_zones` → `kicad-zone-filler` | Ported; single-pass (9.0.2) refill. Vertex placement differs (i_overlay). |
| `connectivity.i` `CONNECTIVITY_DATA::GetUnconnectedCount` | `PyBoard::build_connectivity` → `kicad-connectivity` | Ported (cached until the next mutation). |
| `plotcontroller.h` / `pcbplot.cpp` `PLOT_CONTROLLER` | `src/plot.rs` | Ported (`OpenPlotfile` directory/extension/file-name logic, `PlotLayer` = `PlotOneBoardLayer` + `PlotInteractiveLayer`, `PlotLayers` = `PlotBoardLayers`, `ClosePlot`, destructor closes). HPGL raises. |
| `pcb_plot_params.i` / `pcb_plot_params.h` | `src/plot.rs` `PyPlotParams`, `PCB_PLOT_PARAMS` | Ported setters/getters present in 9.0.2 and in the Rust params; `SetUseGerberAttributes` alias ported from the `.i`. `SetPlotMode` absent (no sketch plotting). |
| `gendrill_Excellon_writer.cpp` `CreateDrillandMapFilesSet`, `gendrill_file_writer_base.cpp` `CreateMapFilesSet`, `gen_drill_report_files.cpp` `genDrillMapFile` | `src/fab.rs` → `kicad_fab::{ExcellonWriter, drill_map}` | Ported; Gerber maps only. The 9.0.2 success-flag quirk (drill failure only reported with a REPORTER) is reproduced. |
| `export_d356.cpp` `IPC356D_WRITER::Write` | `src/fab.rs` → `kicad_fab::Ipc356dWriter` | Ported. |
| `common.cpp` `ExpandTextVars( text, project )`, `project.cpp` `TextVarResolver` | `kicad_pcb_plot::text_resolver::expand_project_text_vars` | Ported. |
| `plugins.i` / `kicadplugins.i` (`KiCadPlugin`, `ActionPlugin`, `PYTHON_ACTION_PLUGINS`) | `python/pcbnew/__init__.py` | `ActionPlugin` identical; `register()` records into a headless registry instead of the editor (no menus). File/footprint-wizard plugins not ported. |

Not ported (absent): editor/GUI functions (`Refresh`, `GetCurrentSelection`,
frame access…), item creation from Python (`FOOTPRINT(board)`, `PAD(fp)`,
`PCB_TRACK`…), tracks/vias/drawings wrappers, net info, footprint libraries
(`FootprintLoad`…), DRC, exporters other than the ones above, legacy aliases.

## Rust changes made for 9.0.2 parity (outside this crate)

Found while running the unmodified plugin against official 9.0.2; each is a
port of the 9.0.2 behaviour into the shared crate:

* `kicad-pcb`: `FOOTPRINT_ATTR_T` bit layout (DNP 0x100, soldermask-bridge /
  missing-courtyard permissions as bits 0x40/0x80); `BoardProject` on `Board`;
  `standard_layer_name_raw`.
* `kicad-pcb-tools`: `FOOTPRINT::SetPosition` / `SetOrientation` / `Rotate`
  structure, `EDA_SHAPE::rotate` (rect → polygon), `PCB_TEXT::Rotate`,
  `KeepUpright` justify flip.
* `kicad-plot`: Gerber `Thick*` select the aperture before emitting net
  attributes.
* `kicad-pcb-plot`: roundrect / chamfered-rect mask margins, `PlotShape`
  polygon path (fracture + one region/outline), DNP cross-out from
  `GetBoundingHull`, text-variable resolution chain incl. project variables,
  `AddGerberX2Header` revision expansion via the project.
* `kicad-fab`: Gerber drill maps; IPC-D-356 rotation truncation order;
  Excellon generator-version override.
* `kicad-math`: boolean-op output rings start where Clipper2 starts them
  (successor of the top-most vertex).
