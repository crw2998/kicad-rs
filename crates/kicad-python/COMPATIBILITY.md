# pcbnew compatibility (kicad-rs backend)

Target: **KiCad 9.0.2** pcbnew Python (SWIG) semantics. `GetBuildVersion()`
returns `9.0.2+kicad-rs.<crate version>`; plugins that sniff the version see
KiCad 9. No KiCad 10 branch is selected because kicad-rs can read newer
files, and no older aliases (`GetModules`, `GetFootprintName`, v7
`HasProperty`/`GetProperty`, v10 `HasField`/`GetField`) are provided.

This is a targeted surface — the calls exercised by the pinned Fabrication
Toolkit (`7f627b6`) plus the obvious neighbours of those calls — not a
general pcbnew replacement. Anything not listed here is **absent**
(`AttributeError`); nothing is stubbed out to satisfy `hasattr()`.

## Support matrix

| Capability | Status |
| --- | --- |
| Headless Fabrication Toolkit CLI (`python -m plugins.cli`) — Gerbers, Excellon drill files, Gerber drill maps, IPC-D-356, BOM, CPL, designators, archive | **Supported.** Byte-identical to official 9.0.2 (after dropping creation-date / generator-version stamps) on the fixture suite, except the documented deviations below. |
| `--autoTranslate`, manual offsets, DNP/exclusion options, `--allActiveLayers`, `--additionalLayers`, `--user1VCut`, `--user2AltVCut`, `--archiveName` with title variables | **Supported** (all compared against the oracle). |
| `--autoFill` (ZONE_FILLER + BuildConnectivity) | **Supported with a documented deviation**: real refill with the kicad-rs filler (9.0.2 single-pass mode); copper area agrees with KiCad to ≲1e-4 relative, vertices differ (see below). |
| ActionPlugin construction and `register()` | **Supported, headless**: registration records the plugin in `pcbnew.PYTHON_ACTION_PLUGINS`, inspectable via `pcbnew.kicad_rs_host.action_plugins()`. |
| Plugin GUI (`Plugin.Run()` → wx dialog, `pcbnew.Refresh()`) | **Not supported (deferred)**: there is no editor to integrate with; `pcbnew.Refresh` is absent. |
| `pcbnew.GetBoard()` | Returns the host-set active board (`kicad_rs_host.set_active_board`), else `None` — like KiCad's standalone interpreter. The setter is not KiCad API. |
| Saving | `SaveBoard()` writes the `.kicad_pcb` (kicad-rs writer, current file format); project files are not written. Not used by the plugin's export flow. |

## API surface

| Area | Provided |
| --- | --- |
| Module | `GetBuildVersion`, `GetMajorMinorVersion`, `GetMajorMinorPatchVersion`, `FromMM`, `ToMM`, `FromMils`, `ToMils`, `pcbIUScale`, `LoadBoard(path[, fmt, setActive])` (returns `None` on failure, like 9.0.2), `GetBoard`, `CreateEmptyBoard`, `SaveBoard`, `ExpandTextVars(text, project)`, `Cast_to_FOOTPRINT/PAD/ZONE/BOARD` |
| Constants | KiCad 9.0.2 values of all 96 board layer ids, `UNDEFINED_LAYER`, `UNSELECTED_LAYER`, `PCB_LAYER_ID_COUNT`, `PCBNEW_LAYER_ID_START`, `FP_*` attribute bits (`FP_DNP` = 0x100), `PLOT_FORMAT_*`, `DRILL_MARKS_*`, `DEGREES_T`/`RADIANS_T`/`TENTHS_OF_A_DEGREE_T`, `PAD_ATTRIB_*`, `PAD_DRILL_SHAPE_*`, `ANGLE_*` (checked against the oracle by the tests) |
| Value types | `VECTOR2I`, `VECTOR2L` (indexable, `.x/.y`, value semantics), `BOX2I` (9.0.2 `m_init` merge semantics, truncating `Centre`), `EDA_ANGLE` (9.0.2 normalization), `LSEQ` (`push_back`…), `LSET` (subset), `LIB_ID`, `UTF8` = `str` |
| `BOARD` | `GetFileName/SetFileName`, `GetFootprints`/`Footprints`, `Zones`, `FindFootprintByReference`, `Add`/`Remove`/`Delete` (footprints), `IsLayerEnabled`, `GetEnabledLayers`, `GetCopperLayerCount`, `GetLayerName`, `SetLayerName`, `GetStandardLayerName` (static; also the `BOARD.GetLayerName(board, id)` class-call form), `GetDesignSettings`, `GetTitleBlock`, `GetProject`, `BuildConnectivity`, `GetConnectivity().GetUnconnectedCount()` |
| `FOOTPRINT` | `GetReference/SetReference`, `GetValue/SetValue`, `GetFPID/SetFPID`, `GetAttributes/SetAttributes`, `IsDNP`, `IsExcludedFromBOM/PosFiles`, `IsBoardOnly`, `SetDNP`…, `GetLayer`, `IsFlipped`, `GetPosition/SetPosition`, `GetOrientation`, `SetOrientation(EDA_ANGLE)`, `SetOrientationDegrees`, `Pads`, `FindPadByNumber`, `Duplicate` (also `Duplicate(False)`), `.Cast()`, `HasFieldByName`, `GetFieldByName` (`None` when absent), `GetFieldText`, `GetFields`, `Reference`, `Value`, `GetBoard` |
| `PAD` | `GetBoundingBox` (exact `BuildEffectiveShapes` bbox incl. hole), `GetPosition`, `GetOrientation`, `GetNumber`, `GetAttribute`, `GetDrillSize`, `GetDrillShape`, `GetNetCode`, `GetLayerSet`, `GetParentFootprint` |
| `PCB_FIELD` | `GetText/SetText`, `GetName`, `GetCanonicalName`, `IsVisible`, `IsMandatory`, `GetLayer`, `GetParentFootprint` |
| `ZONE` | `GetNetCode`, `GetNetname`, `GetZoneName`, `GetLayerSet`, `GetIsRuleArea`, `IsFilled`, `GetAssignedPriority`, `UnFill` |
| `BOARD_DESIGN_SETTINGS` | live `m_SolderMaskExpansion`, `m_SolderMaskMinWidth`, `m_SolderMaskToCopperClearance`, `m_SolderPasteMargin`, `m_SolderPasteMarginRatio`; `GetAuxOrigin/SetAuxOrigin`, `GetGridOrigin`, `GetBoardThickness`, `GetCopperLayerCount`, `GetEnabledLayers`. Unknown attributes (e.g. KiCad 8's `m_SolderMaskMargin`) behave like on a SWIG proxy: stored on that Python object only, no effect. |
| `TITLE_BLOCK` | live getters/setters for title, date, revision, company, `GetComment(0..8)` |
| `PLOT_CONTROLLER` | `GetPlotOptions` (live view of the controller's own options), `SetLayer/GetLayer`, `OpenPlotfile(suffix, format, sheet, path)`, `PlotLayer`, `PlotLayers(LSEQ)`, `ClosePlot`, `GetPlotFileName`, `GetPlotDirName`, `SetColorMode/GetColorMode`, `IsPlotOpen` |
| `PCB_PLOT_PARAMS` | `Set/Get` for output directory, frame ref, sketch pad line width, auto scale, scale, mirror, Gerber X2 / netlist attributes / protel extensions / job file / macros / precision, aux origin, subtract mask from silk, drill marks, format, reference/value/FP text, negative, NPTH skip, fab-layer pad/DNP options, B&W, DXF polygon mode, A4, SVG precision, width adjust; `SetUseGerberAttributes` (the SWIG alias of `SetUseGerberX2format`). **Absent**: `SetExcludeEdgeLayer` (not in 9.0.2), `SetPlotMode` (sketch plotting is not implemented). |
| Plot formats | Gerber (the plugin's format), SVG, PDF, PostScript and DXF go through the kicad-rs plotter; HPGL raises `NotImplementedError`. Only Gerber is covered by the oracle suite here. |
| `EXCELLON_WRITER` | `SetOptions`, `SetFormat`, `SetMapFileFormat`, `SetRouteModeForOvalHoles`, `GetOffset`, `CreateDrillandMapFilesSet(dir, drill, map[, reporter])`, `DECIMAL_FORMAT…KEEP_ZEROS`. Drill maps: **Gerber only**; other map formats raise `NotImplementedError` when a map is requested. |
| `IPC356D_WRITER` | `Write(path)` (returns `False` if the file cannot be created) |
| `ZONE_FILLER` | `Fill(zones, aCheck=False)` — real refill of the given zones |
| Plugins | `KiCadPlugin`, `ActionPlugin` (same defaults/getters as the official class), `PYTHON_ACTION_PLUGINS` |

## Ownership and threading

* A `BOARD` owns its Rust model (`Arc<Mutex<…>>`). Footprint, pad, field and
  zone wrappers hold that owner plus a stable identity (internal id / KIID),
  never an index into a mutable vector. `BOARD.Remove(fp)` invalidates the
  footprint and its pads/fields: later calls raise `ReferenceError`.
* `Duplicate()` returns a detached copy with its own storage and fresh
  KIIDs; it reports the original's board from `GetBoard()` (like
  `BOARD_ITEM::Duplicate`) but is not in `GetFootprints()` until `Add()`ed.
* Positions, sizes and bounding boxes are integer nanometres end to end;
  angles are the file's `double` degrees.
* Every wrapper is usable from any thread. Long operations (loading,
  plotting, drill/map/netlist writing, zone filling, connectivity) release
  the GIL; locks are never held across Python callbacks. Lock order is
  plot controller → plot options → board.

## Documented deviations from KiCad 9.0.2

1. **Polygon vertex order after boolean operations.** KiCad 9.0.2 uses
   Clipper2; kicad-rs uses i_overlay. When 9.0.2 simplifies/fractures a
   polygon before plotting (e.g. rotated courtyard or silkscreen polygons,
   visible with `--allActiveLayers`), the closed outline is traced from a
   different start vertex. The drawn geometry is identical; the bytes are
   not.
2. **Refilled zones (`--autoFill`).** Fills are recomputed by the kicad-rs
   filler with KiCad 9.0.2's single-pass algorithm, but round joins and
   arc approximation come from i_overlay, so fill outlines have different
   vertices (more of them) than KiCad's. On the fixtures the copper area
   differs by ≤ 7e-5 relative; everything outside the fill regions is
   byte-identical. Boards whose fills were saved by KiCad and are not
   refilled plot byte-identically.
3. **`TITLE_BLOCK::GetCurrentDate`/`${CURRENT_DATE}`** uses the UTC date.

Both 1 and 2 disappear only with a vertex-exact Clipper2 port behind
`kicad-math`'s boolean operations (see the report for the trade-off).

## Behaviour of the unmodified plugin worth knowing

* The CLI can fail with exit status 0: errors in the export thread are
  logged as `Fabrication Toolkit - Error...`; an unreadable board makes
  `LoadBoard` return `None` and the thread dies with a traceback; an
  unwritable `production/` is silently ignored. Check the artifacts.
* `generate_gerber` sets `m_SolderMaskMargin` (not a KiCad 9 member — no
  effect), `m_SolderMaskToCopperClearance` and `m_SolderMaskMinWidth` (both
  real and persistent on the loaded board), and its final
  `settings = original_settings` only rebinds a local.
* `--autoTranslate` defaults to off in the CLI.
