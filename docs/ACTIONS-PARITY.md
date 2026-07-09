<!-- GENERATED FILE - do not edit table structure by hand.
     Regenerate with:  python3 scripts/scrape-actions.py
     (KICAD_SRC env var overrides the KiCad checkout path, default
     /root/workspace/kicad.)  Status and Notes cells ARE safe to edit:
     any Status other than `pending`, and any non-empty Notes, are
     preserved across regeneration, keyed by action name. -->

# ACTIONS-PARITY — KiCad GUI action inventory

Scraped from the KiCad C++ sources (see `scripts/scrape-actions.py` and
`docs/gui-plan.md` §5, "Action-inventory bookkeeping"). One row per
`TOOL_ACTION`. Status vocabulary: `pending` | `implemented` |
`verified-against-oracle` | `N/A (reason)`.

## Summary

| Source file | Actions |
|---|---|
| `pcbnew/tools/pcb_actions.cpp` | 360 |
| `common/tool/actions.cpp` | 189 |
| `pcbnew/router/router_tool.cpp` | 13 |
| **Total** | **562** |

| Tier | Description | Actions | pending | implemented | verified | N/A |
|---|---|---|---|---|---|---|
| A | board-mutating editing | 188 | 171 | 0 | 0 | 17 |
| B | selection / view / appearance / inspection | 238 | 238 | 0 | 0 | 0 |
| C | app-level (file, library, wizards, scripting, design blocks, misc) | 136 | 136 | 0 | 0 | 0 |

### WARN — prefixes not in the tier map (auto-assigned Tier C)

Review these and either extend the map in `scripts/scrape-actions.py`
or confirm Tier C is right:

- `common.API` — 1 action
- `common.Checker` — 3 actions
- `common.Embed` — 3 actions
- `common.InteractivePicker` — 2 actions
- `common.SuiteControl` — 12 actions
- `common.TableEditor` — 9 actions
- `eeschema.Interactive` — 5 actions
- `pcbnew.InteractiveDiffPhaseSkew` — 1 action
- `pcbnew.Multichannel` — 2 actions
- `pcbnew.TableEditor` — 1 action

## Tier A — board-mutating editing (188 actions)

| Action | Friendly name | Hotkey | Status | Notes |
|---|---|---|---|---|
| `common.Groups.groupProperties` |  |  | pending |  |
| `common.Groups.selectNewGroupMember` |  |  | pending |  |
| `common.Interactive.addToGroup` | Add Items |  | pending |  |
| `common.Interactive.group` | Group Items |  | pending |  |
| `common.Interactive.removeFromGroup` | Remove Items |  | pending |  |
| `common.Interactive.ungroup` | Ungroup Items |  | pending |  |
| `pcbnew.AlignAndDistribute.alignBottom` | Align to Bottom |  | pending |  |
| `pcbnew.AlignAndDistribute.alignCenterX` | Align to Horizontal Center |  | pending |  |
| `pcbnew.AlignAndDistribute.alignCenterY` | Align to Vertical Center |  | pending |  |
| `pcbnew.AlignAndDistribute.alignLeft` | Align to Left |  | pending |  |
| `pcbnew.AlignAndDistribute.alignRight` | Align to Right |  | pending |  |
| `pcbnew.AlignAndDistribute.alignTop` | Align to Top |  | pending |  |
| `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | Distribute Horizontally by Centers |  | pending |  |
| `pcbnew.AlignAndDistribute.distributeHorizontallyGaps` | Distribute Horizontally with Even Gaps |  | pending |  |
| `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | Distribute Vertically by Centers |  | pending |  |
| `pcbnew.AlignAndDistribute.distributeVerticallyGaps` | Distribute Vertically with Even Gaps |  | pending |  |
| `pcbnew.Array.createArray` | Create Array... | `Ctrl+T` | pending |  |
| `pcbnew.Autoplacer.autoplaceOffboard` | Place Off-Board Footprints |  | pending |  |
| `pcbnew.Autoplacer.autoplaceSelected` | Place Selected Footprints |  | pending |  |
| `pcbnew.Convert.convertToArc` | Create Arc from Selection |  | pending |  |
| `pcbnew.Convert.convertToKeepout` | Create Rule Area from Selection... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.convertToLines` | Create Lines from Selection... |  | pending |  |
| `pcbnew.Convert.convertToPoly` | Create Polygon from Selection... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.convertToTracks` | Create Tracks from Selection |  | pending |  |
| `pcbnew.Convert.convertToZone` | Create Zone from Selection... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.outsetItems` | Create Outsets from Selection... |  | pending |  |
| `pcbnew.Generator.genCacnelEdit` |  |  | pending |  |
| `pcbnew.Generator.genFinishEdit` |  |  | pending |  |
| `pcbnew.Generator.genRemove` |  |  | pending |  |
| `pcbnew.Generator.genStartEdit` |  |  | pending |  |
| `pcbnew.Generator.genUpdateEdit` |  |  | pending |  |
| `pcbnew.Generator.regenerateAll` | Rebuild All Generators |  | pending |  |
| `pcbnew.Generator.regenerateAllTuning` | Update All Tuning Patterns |  | pending |  |
| `pcbnew.Generator.regenerateSelected` | Rebuild Selected Generators |  | pending |  |
| `pcbnew.Generator.showManager` | Generators Manager |  | pending |  |
| `pcbnew.GlobalEdit.changeFootprint` | Change Footprint... |  | pending |  |
| `pcbnew.GlobalEdit.changeFootprints` | Change Footprints... |  | pending |  |
| `pcbnew.GlobalEdit.cleanupGraphics` | Cleanup Graphics... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.cleanupTracksAndVias` | Cleanup Tracks & Vias... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.editTeardrops` | Edit Teardrops... |  | pending |  |
| `pcbnew.GlobalEdit.editTextAndGraphics` | Edit Text & Graphics Properties... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.editTracksAndVias` | Edit Track & Via Properties... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.globalDeletions` | Global Deletions... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.migrate3DModels` | Migrate 3D Models... |  | pending |  |
| `pcbnew.GlobalEdit.removeUnusedPads` | Remove Unused Pads... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.swapLayers` | Swap Layers... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.updateFootprint` | Update Footprint... |  | pending |  |
| `pcbnew.GlobalEdit.updateFootprints` | Update Footprints from Library... |  | pending |  |
| `pcbnew.InteractiveDrawing.alignedDimension` | Draw Aligned Dimensions |  | pending |  |
| `pcbnew.InteractiveDrawing.applyDesignBlockLayout` | Apply Design Block Layout |  | pending |  |
| `pcbnew.InteractiveDrawing.arc` | Draw Arcs | `Ctrl+Shift+A` | pending |  |
| `pcbnew.InteractiveDrawing.arcPosture` | Switch Arc Posture | `/` | pending |  |
| `pcbnew.InteractiveDrawing.barcode` | Add Barcode |  | pending |  |
| `pcbnew.InteractiveDrawing.bezier` | Draw Bezier Curve | `Ctrl+Shift+B` | pending |  |
| `pcbnew.InteractiveDrawing.centerDimension` | Draw Center Dimensions |  | pending |  |
| `pcbnew.InteractiveDrawing.changeDimensionArrows` | Switch Dimension Arrows |  | pending |  |
| `pcbnew.InteractiveDrawing.circle` | Draw Circles | `Ctrl+Shift+C` | pending |  |
| `pcbnew.InteractiveDrawing.closeOutline` | Close Outline |  | pending |  |
| `pcbnew.InteractiveDrawing.copperThievingZone` | Draw Copper Thieving Zone |  | pending |  |
| `pcbnew.InteractiveDrawing.ddImportGraphics` |  |  | pending |  |
| `pcbnew.InteractiveDrawing.decWidth` | Decrease Line Width | `Ctrl+-` | pending |  |
| `pcbnew.InteractiveDrawing.deleteLastPoint` | Delete Last Point | `Backspace` | pending |  |
| `pcbnew.InteractiveDrawing.drawTable` | Draw Tables |  | pending |  |
| `pcbnew.InteractiveDrawing.ellipse` | Draw Ellipse |  | pending |  |
| `pcbnew.InteractiveDrawing.ellipseArc` | Draw Elliptical Arcs |  | pending |  |
| `pcbnew.InteractiveDrawing.graphicPolygon` | Draw Polygons | `Ctrl+Shift+P` | pending |  |
| `pcbnew.InteractiveDrawing.incWidth` | Increase Line Width | `Ctrl++` | pending |  |
| `pcbnew.InteractiveDrawing.leader` | Draw Leaders |  | pending |  |
| `pcbnew.InteractiveDrawing.line` | Draw Lines | `Ctrl+Shift+L` | pending |  |
| `pcbnew.InteractiveDrawing.orthogonalDimension` | Draw Orthogonal Dimensions | `Ctrl+Shift+H` | pending |  |
| `pcbnew.InteractiveDrawing.placeCharacteristics` | Add Board Characteristics |  | pending |  |
| `pcbnew.InteractiveDrawing.placeDesignBlock` | Place Design Block | `Shift+B` | pending |  |
| `pcbnew.InteractiveDrawing.placeImportedGraphics` | Import Graphics... | `Ctrl+Shift+F` | pending |  |
| `pcbnew.InteractiveDrawing.placeLinkedDesignBlock` | Place Linked Design Block |  | pending |  |
| `pcbnew.InteractiveDrawing.placePoint` | Place Point |  | pending |  |
| `pcbnew.InteractiveDrawing.placeReferenceImage` | Place Reference Images |  | pending |  |
| `pcbnew.InteractiveDrawing.placeStackup` | Add Stackup Table |  | pending |  |
| `pcbnew.InteractiveDrawing.radialDimension` | Draw Radial Dimensions |  | pending |  |
| `pcbnew.InteractiveDrawing.rectangle` | Draw Rectangles |  | pending |  |
| `pcbnew.InteractiveDrawing.ruleArea` | Draw Rule Areas | `Ctrl+Shift+K` | pending |  |
| `pcbnew.InteractiveDrawing.saveToLinkedDesignBlock` | Save to Linked Design Block |  | pending |  |
| `pcbnew.InteractiveDrawing.setAnchor` | Place the Footprint Anchor | `Ctrl+Shift+N` | pending |  |
| `pcbnew.InteractiveDrawing.similarZone` | Add a Similar Zone | `Ctrl+Shift+.` | pending |  |
| `pcbnew.InteractiveDrawing.text` | Draw Text | `Ctrl+Shift+T` | pending |  |
| `pcbnew.InteractiveDrawing.textbox` | Draw Text Boxes |  | pending |  |
| `pcbnew.InteractiveDrawing.via` | Place Vias | `Ctrl+Shift+X` | pending |  |
| `pcbnew.InteractiveDrawing.zone` | Draw Filled Zones | `Alt+Z` | pending |  |
| `pcbnew.InteractiveDrawing.zoneCutout` | Add a Zone Cutout | `Shift+C` | pending |  |
| `pcbnew.InteractiveEdit.FindMove` | Get and Move Footprint | `T` | pending |  |
| `pcbnew.InteractiveEdit.chamferLines` | Chamfer Lines... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.changeTrackWidth` | Change Track Width |  | pending |  |
| `pcbnew.InteractiveEdit.deleteFull` | Delete Full Track | `Shift+Del` | pending |  |
| `pcbnew.InteractiveEdit.dogboneCorners` | Dogbone Corners... |  | pending |  |
| `pcbnew.InteractiveEdit.duplicateIncrementPads` | Duplicate and Increment | `Ctrl+Shift+D` | pending |  |
| `pcbnew.InteractiveEdit.editVertices` | Edit Corners... |  | pending |  |
| `pcbnew.InteractiveEdit.extendLines` | Extend Lines to Meet |  | pending |  |
| `pcbnew.InteractiveEdit.filletLines` | Fillet Lines... |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.filletTracks` | Fillet Tracks |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.flip` | Change Side / Flip | `F` | pending |  |
| `pcbnew.InteractiveEdit.healShapes` | Heal Shapes |  | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.intersectPolygons` | Intersect Polygons |  | pending |  |
| `pcbnew.InteractiveEdit.mergePolygons` | Merge Polygons |  | pending |  |
| `pcbnew.InteractiveEdit.mirrorHoriontally` | Mirror Horizontally |  | pending |  |
| `pcbnew.InteractiveEdit.mirrorVertically` | Mirror Vertically |  | pending |  |
| `pcbnew.InteractiveEdit.moveCorner` | Move Corner To... |  | pending |  |
| `pcbnew.InteractiveEdit.moveExact` | Move Exactly... | `Shift+M` | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.moveMidpoint` | Move Midpoint To... |  | pending |  |
| `pcbnew.InteractiveEdit.packAndMoveFootprints` | Pack and Move Footprints | `P` | pending |  |
| `pcbnew.InteractiveEdit.properties` | Properties... | `E` | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.rotateCcw` | Rotate Counterclockwise | `R` | pending |  |
| `pcbnew.InteractiveEdit.rotateCw` | Rotate Clockwise | `Shift+R` | pending |  |
| `pcbnew.InteractiveEdit.simplifyPolygons` | Simplify Polygons |  | pending |  |
| `pcbnew.InteractiveEdit.skip` | Skip | `Tab` | pending |  |
| `pcbnew.InteractiveEdit.subtractPolygons` | Subtract Polygons |  | pending |  |
| `pcbnew.InteractiveEdit.swap` | Swap | `Alt+S` | pending |  |
| `pcbnew.InteractiveEdit.swapGateNets` | Swap Gate Nets |  | pending |  |
| `pcbnew.InteractiveEdit.swapPadNets` | Swap Pad Nets |  | pending |  |
| `pcbnew.InteractiveMove.copyWithReference` | Copy with Reference... |  | pending |  |
| `pcbnew.InteractiveMove.move` | Move | `M` | pending |  |
| `pcbnew.InteractiveMove.moveIndividually` | Move Individually | `Ctrl+M` | pending |  |
| `pcbnew.InteractiveMove.moveWithReference` | Move with Reference... |  | pending |  |
| `pcbnew.InteractiveRouter.AttemptFinish` | Attempt Finish | `F` | pending |  |
| `pcbnew.InteractiveRouter.Autoroute` | Attempt Finish Selected (Autoroute) | `Shift+F` | pending |  |
| `pcbnew.InteractiveRouter.BreakTrack` | Break Track |  | pending |  |
| `pcbnew.InteractiveRouter.CancelCurrentItem` | Cancel Current Item |  | pending |  |
| `pcbnew.InteractiveRouter.ContinueFromEnd` | Route From Other End | `Ctrl+E` | pending |  |
| `pcbnew.InteractiveRouter.CustomTrackViaSize` | Custom Track/Via Size... | `Q` | pending |  |
| `pcbnew.InteractiveRouter.CycleRouterMode` | Cycle Router Mode |  | pending |  |
| `pcbnew.InteractiveRouter.DiffPair` | Route Differential Pair | `6` | pending |  |
| `pcbnew.InteractiveRouter.DiffPairDialog` | Differential Pair Dimensions... |  | pending |  |
| `pcbnew.InteractiveRouter.Drag45Degree` | Drag 45 Degree Mode | `D` | pending |  |
| `pcbnew.InteractiveRouter.DragFreeAngle` | Drag Free Angle | `G` | pending |  |
| `pcbnew.InteractiveRouter.HighlightMode` | Router Highlight Mode |  | pending |  |
| `pcbnew.InteractiveRouter.InlineDrag` |  |  | pending |  |
| `pcbnew.InteractiveRouter.PlaceBlindVia` | Place Blind/Buried Via | `Shift+Alt+V` | pending |  |
| `pcbnew.InteractiveRouter.PlaceMicroVia` | Place Microvia | `Ctrl+V` | pending |  |
| `pcbnew.InteractiveRouter.PlaceVia` | Place Through Via | `V` | pending |  |
| `pcbnew.InteractiveRouter.RouteSelected` | Route Selected | `Shift+X` | pending |  |
| `pcbnew.InteractiveRouter.RouteSelectedFromEnd` | Route Selected From Other End | `Shift+E` | pending |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceBlindVia` | Select Layer and Place Blind/Buried Via... | `Alt+<` | pending |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceMicroVia` | Select Layer and Place Micro Via... |  | pending |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceVia` | Select Layer and Place Through Via... | `<` | pending |  |
| `pcbnew.InteractiveRouter.SelectLayerPair` | Set Layer Pair... |  | pending |  |
| `pcbnew.InteractiveRouter.SettingsDialog` | Interactive Router Settings... | `Ctrl+<` | pending |  |
| `pcbnew.InteractiveRouter.ShoveMode` | Router Shove Mode |  | pending |  |
| `pcbnew.InteractiveRouter.SingleTrack` | Route Single Track | `X` | pending |  |
| `pcbnew.InteractiveRouter.SwitchPosture` | Switch Track Posture | `/` | pending |  |
| `pcbnew.InteractiveRouter.SwitchRounding45` | Track Corner Mode 45 | `Ctrl+W` | pending |  |
| `pcbnew.InteractiveRouter.SwitchRounding90` | Track Corner Mode 90 | `Ctrl+Alt+W` | pending |  |
| `pcbnew.InteractiveRouter.SwitchRoundingArc45` | Track Corner Mode Arc 45 | `Ctrl+Shift+W` | pending |  |
| `pcbnew.InteractiveRouter.SwitchRoundingArc90` | Track Corner Mode Arc 90 | `Alt+W` | pending |  |
| `pcbnew.InteractiveRouter.SwitchRoundingToNext` | Track Corner Mode Switch | `Ctrl+/` | pending |  |
| `pcbnew.InteractiveRouter.UndoLastSegment` | Undo Last Segment | `Backspace` | pending |  |
| `pcbnew.InteractiveRouter.WalkaroundMode` | Router Walkaround Mode |  | pending |  |
| `pcbnew.LengthTuner.Settings` | Length Tuning Settings | `Ctrl+L` | pending |  |
| `pcbnew.LengthTuner.TuneDiffPair` | Tune Length of a Differential Pair | `8` | pending |  |
| `pcbnew.LengthTuner.TuneDiffPairSkew` | Tune Skew of a Differential Pair | `9` | pending |  |
| `pcbnew.LengthTuner.TuneSingleTrack` | Tune Length of a Single Track | `7` | pending |  |
| `pcbnew.MicrowaveTool.createFunctionShape` | Draw Microwave Polygonal Shapes |  | pending |  |
| `pcbnew.MicrowaveTool.createGap` | Draw Microwave Gaps |  | pending |  |
| `pcbnew.MicrowaveTool.createLine` | Draw Microwave Lines |  | pending |  |
| `pcbnew.MicrowaveTool.createStub` | Draw Microwave Stubs |  | pending |  |
| `pcbnew.MicrowaveTool.createStubArc` | Draw Microwave Arc Stubs |  | pending |  |
| `pcbnew.PadTool.ApplyPadSettings` | Paste Default Pad Properties to Selected |  | pending |  |
| `pcbnew.PadTool.CopyPadSettings` | Copy Pad Properties to Default |  | pending |  |
| `pcbnew.PadTool.PushPadSettings` | Push Pad Properties to Other Pads... |  | pending |  |
| `pcbnew.PadTool.defaultPadProperties` | Default Pad Properties... |  | pending |  |
| `pcbnew.PadTool.enumeratePads` | Renumber Pads... |  | pending |  |
| `pcbnew.PadTool.explodePad` | Edit Pad as Graphic Shapes | `Ctrl+E` | pending |  |
| `pcbnew.PadTool.placePad` | Add Pad |  | pending |  |
| `pcbnew.PadTool.recombinePad` | Finish Pad Edit | `Ctrl+E` | pending |  |
| `pcbnew.PointEditor.addCorner` | Create Corner | `Ins` | pending |  |
| `pcbnew.PointEditor.arcKeepCenter` | Keep Arc Center, Adjust Radius |  | pending |  |
| `pcbnew.PointEditor.arcKeepEndpoint` | Keep Arc Endpoints or Direction of Starting Point |  | pending |  |
| `pcbnew.PointEditor.arcKeepRadius` | Keep Arc Radius and Center, adjust angle |  | pending |  |
| `pcbnew.PointEditor.chamferCorner` | Chamfer Corner |  | pending |  |
| `pcbnew.PointEditor.removeCorner` | Remove Corner |  | pending |  |
| `pcbnew.PositionRelative.interactiveOffsetTool` | Interactive Offset Tool |  | pending |  |
| `pcbnew.PositionRelative.positionRelative` | Position Relative To... | `Shift+P` | pending |  |
| `pcbnew.ZoneFiller.zoneFill` | Draft Fill Selected Zone(s) |  | pending |  |
| `pcbnew.ZoneFiller.zoneFillAll` | Fill All Zones | `B` | N/A (dialog-bound: RunAction opens modal) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.ZoneFiller.zoneFillDirty` |  |  | pending |  |
| `pcbnew.ZoneFiller.zoneUnfill` | Unfill Selected Zone(s) |  | pending |  |
| `pcbnew.ZoneFiller.zoneUnfillAll` | Unfill All Zones | `Ctrl+B` | pending |  |
| `pcbnew.lengthTuner.AmplDecrease` | Decrease Amplitude | `4` | pending |  |
| `pcbnew.lengthTuner.AmplIncrease` | Increase Amplitude | `3` | pending |  |
| `pcbnew.lengthTuner.SpacingDecrease` | Decrease Spacing | `2` | pending |  |
| `pcbnew.lengthTuner.SpacingIncrease` | Increase Spacing | `1` | pending |  |

## Tier B — selection / view / appearance / inspection (238 actions)

| Action | Friendly name | Hotkey | Status | Notes |
|---|---|---|---|---|
| `common.Control.activatePointEditor` |  |  | pending |  |
| `common.Control.addLibrary` | Add Library... |  | pending |  |
| `common.Control.centerContents` |  |  | pending |  |
| `common.Control.centerJustify` | Center Justify |  | pending |  |
| `common.Control.centerSelection` | Pan to Center Selected Objects |  | pending |  |
| `common.Control.collapseAll` | Collapse All |  | pending |  |
| `common.Control.cursor45Crosshairs` | 45 Degree Crosshairs |  | pending |  |
| `common.Control.cursorClick` | Click | `Enter` | pending |  |
| `common.Control.cursorDblClick` | Double-click | `End` | pending |  |
| `common.Control.cursorDown` | Cursor Down | `Down` | pending |  |
| `common.Control.cursorDownFast` | Cursor Down Fast | `Ctrl+Down` | pending |  |
| `common.Control.cursorFullCrosshairs` | Full-Window Crosshairs |  | pending |  |
| `common.Control.cursorLeft` | Cursor Left | `Left` | pending |  |
| `common.Control.cursorLeftFast` | Cursor Left Fast | `Ctrl+Left` | pending |  |
| `common.Control.cursorRight` | Cursor Right | `Right` | pending |  |
| `common.Control.cursorRightFast` | Cursor Right Fast | `Ctrl+Right` | pending |  |
| `common.Control.cursorSmallCrosshairs` | Small crosshairs |  | pending |  |
| `common.Control.cursorUp` | Cursor Up | `Up` | pending |  |
| `common.Control.cursorUpFast` | Cursor Up Fast | `Ctrl+Up` | pending |  |
| `common.Control.ddaddLibrary` |  |  | pending |  |
| `common.Control.editGridOrigin` | Grid Origin... |  | pending |  |
| `common.Control.editGrids` | Edit Grids... |  | pending |  |
| `common.Control.expandAll` | Expand All |  | pending |  |
| `common.Control.gridFast1` | Switch to Fast Grid 1 | `Alt+1` | pending |  |
| `common.Control.gridFast2` | Switch to Fast Grid 2 | `Alt+2` | pending |  |
| `common.Control.gridFastCycle` | Cycle Fast Grid | `Alt+4` | pending |  |
| `common.Control.gridNext` | Switch to Next Grid | `N` | pending |  |
| `common.Control.gridPreset` |  |  | pending |  |
| `common.Control.gridPrev` | Switch to Previous Grid | `Shift+N` | pending |  |
| `common.Control.gridResetOrigin` | Reset Grid Origin |  | pending |  |
| `common.Control.gridSetOrigin` | Grid Origin |  | pending |  |
| `common.Control.hideLibraryTree` | Hide Library Tree |  | pending |  |
| `common.Control.highContrastMode` | Inactive Layer View Mode |  | pending |  |
| `common.Control.highContrastModeCycle` | Inactive Layer View Mode (3-state) | `H` | pending |  |
| `common.Control.imperialUnits` | Inches |  | pending |  |
| `common.Control.leftJustify` | Left Justify |  | pending |  |
| `common.Control.libraryTreeSearch` | Focus Library Tree Search Field | `Ctrl+L` | pending |  |
| `common.Control.magneticSnapActiveLayer` | Snap to Objects on the Active Layer Only |  | pending |  |
| `common.Control.magneticSnapAllLayers` | Snap to Objects on All Layers |  | pending |  |
| `common.Control.magneticSnapToggle` | Toggle Snapping Between Active and All Layers | `Shift+S` | pending |  |
| `common.Control.metricUnits` | Millimeters |  | pending |  |
| `common.Control.mils` | Mils |  | pending |  |
| `common.Control.new` | New... | `Ctrl+N` | pending |  |
| `common.Control.newLibrary` | New Library... |  | pending |  |
| `common.Control.open` | Open... | `Ctrl+O` | pending |  |
| `common.Control.openDirectory` | Open in file explorer... |  | pending |  |
| `common.Control.openWithTextEditor` | Edit in a Text Editor... |  | pending |  |
| `common.Control.pageSettings` | Page Settings... |  | pending |  |
| `common.Control.panDown` | Pan Down | `Shift+Down` | pending |  |
| `common.Control.panLeft` | Pan Left | `Shift+Left` | pending |  |
| `common.Control.panRight` | Pan Right | `Shift+Right` | pending |  |
| `common.Control.panUp` | Pan Up | `Shift+Up` | pending |  |
| `common.Control.pinLibrary` | Pin Library |  | pending |  |
| `common.Control.plot` | Plot... |  | pending |  |
| `common.Control.print` | Print... | `Ctrl+P` | pending |  |
| `common.Control.quit` | Quit |  | pending |  |
| `common.Control.redoZoom` | Redo Last Zoom |  | pending |  |
| `common.Control.refreshPreview` |  |  | pending |  |
| `common.Control.resetLocalCoords` | Reset Local Coordinates | `Space` | pending |  |
| `common.Control.revert` | Revert |  | pending |  |
| `common.Control.rightJustify` | Right Justify |  | pending |  |
| `common.Control.save` | Save | `Ctrl+S` | pending |  |
| `common.Control.saveAll` | Save All |  | pending |  |
| `common.Control.saveAs` | Save As... | `Ctrl+Shift+S` | pending |  |
| `common.Control.saveCopy` | Save a Copy... |  | pending |  |
| `common.Control.selectColumns` | Select Columns... |  | pending |  |
| `common.Control.show3DViewer` | 3D Viewer | `Alt+3` | pending |  |
| `common.Control.showCalculatorTools` | Calculator Tools |  | pending |  |
| `common.Control.showContextMenu` | Show Context Menu |  | pending |  |
| `common.Control.showDatasheet` | Show Datasheet | `D` | pending |  |
| `common.Control.showFootprintBrowser` | Footprint Library Browser |  | pending |  |
| `common.Control.showFootprintEditor` | Footprint Editor |  | pending |  |
| `common.Control.showLibraryTree` | Library Tree |  | pending |  |
| `common.Control.showProjectManager` | Switch to Project Manager |  | pending |  |
| `common.Control.showProperties` | Properties |  | pending |  |
| `common.Control.showSymbolBrowser` | Symbol Library Browser |  | pending |  |
| `common.Control.showSymbolEditor` | Symbol Editor |  | pending |  |
| `common.Control.toggleBoundingBoxes` | Draw Bounding Boxes |  | pending |  |
| `common.Control.toggleCursor` | Always Show Crosshairs |  | pending |  |
| `common.Control.toggleGrid` | Show Grid |  | pending |  |
| `common.Control.toggleGridOverrides` | Grid Overrides | `Ctrl+Shift+G` | pending |  |
| `common.Control.togglePolarCoords` | Polar Coordinates |  | pending |  |
| `common.Control.toggleUnits` | Switch units | `Ctrl+U` | pending |  |
| `common.Control.undoZoom` | Undo Last Zoom |  | pending |  |
| `common.Control.unpinLibrary` | Unpin Library |  | pending |  |
| `common.Control.updateFind` |  |  | pending |  |
| `common.Control.updatePcbFromSchematic` | Update PCB from Schematic... | `F8` | pending |  |
| `common.Control.updatePreferences` |  |  | pending |  |
| `common.Control.updateSchematicFromPCB` | Update Schematic from PCB... |  | pending |  |
| `common.Control.updateUnits` |  |  | pending |  |
| `common.Control.zoomCenter` | Center on Cursor | `F4` | pending |  |
| `common.Control.zoomFitObjects` | Zoom to All Objects | `Ctrl+Home` | pending |  |
| `common.Control.zoomFitScreen` | Zoom to Fit | `Home` | pending |  |
| `common.Control.zoomFitSelection` | Zoom to Selected Objects |  | pending |  |
| `common.Control.zoomIn` | Zoom In at Cursor | `F1` | pending |  |
| `common.Control.zoomInCenter` | Zoom In |  | pending |  |
| `common.Control.zoomInHorizontally` | Zoom In Horizontally |  | pending |  |
| `common.Control.zoomInVertically` | Zoom In Vertically |  | pending |  |
| `common.Control.zoomOut` | Zoom Out at Cursor | `F2` | pending |  |
| `common.Control.zoomOutCenter` | Zoom Out |  | pending |  |
| `common.Control.zoomOutHorizontally` | Zoom Out Horizontally |  | pending |  |
| `common.Control.zoomOutVertically` | Zoom Out Vertically |  | pending |  |
| `common.Control.zoomPreset` |  |  | pending |  |
| `common.Control.zoomRedraw` | Refresh | `F5` | pending |  |
| `common.Control.zoomTool` | Zoom to Selection Area | `Ctrl+F5` | pending |  |
| `common.Interactive.cancel` | Cancel |  | pending |  |
| `common.Interactive.copy` | Copy | `Ctrl+C` | pending |  |
| `common.Interactive.copyAsText` | Copy as Text | `Ctrl+Shift+C` | pending |  |
| `common.Interactive.cut` | Cut | `Ctrl+X` | pending |  |
| `common.Interactive.cycleArcEditMode` | Cycle Arc Editing Mode | `Ctrl+Space` | pending |  |
| `common.Interactive.delete` | Delete | `Del` | pending |  |
| `common.Interactive.deleteTool` | Interactive Delete Tool |  | pending |  |
| `common.Interactive.duplicate` | Duplicate | `Ctrl+D` | pending |  |
| `common.Interactive.find` | Find | `Ctrl+F` | pending |  |
| `common.Interactive.findAndReplace` | Find and Replace | `Ctrl+Alt+F` | pending |  |
| `common.Interactive.findNext` | Find Next | `F3` | pending |  |
| `common.Interactive.findNextMarker` | Find Next Marker | `Ctrl+Shift+F3` | pending |  |
| `common.Interactive.findPrevious` | Find Previous | `Shift+F3` | pending |  |
| `common.Interactive.finish` | Finish | `End` | pending |  |
| `common.Interactive.groupEnter` | Enter Group |  | pending |  |
| `common.Interactive.groupLeave` | Leave Group |  | pending |  |
| `common.Interactive.measureTool` | Measure Tool | `Ctrl+Shift+M` | pending |  |
| `common.Interactive.paste` | Paste | `Ctrl+V` | pending |  |
| `common.Interactive.pasteSpecial` | Paste Special... | `Ctrl+Shift+V` | pending |  |
| `common.Interactive.redo` | Redo | `Ctrl+Y` | pending |  |
| `common.Interactive.replaceAll` | Replace All |  | pending |  |
| `common.Interactive.replaceAndFindNext` | Replace and Find Next |  | pending |  |
| `common.Interactive.search` | Search | `Ctrl+G` | pending |  |
| `common.Interactive.selectAll` | Select All | `Ctrl+A` | pending |  |
| `common.Interactive.selectSetLasso` | Lasso |  | pending |  |
| `common.Interactive.selectSetRect` | Rectangle |  | pending |  |
| `common.Interactive.undo` | Undo | `Ctrl+Z` | pending |  |
| `common.Interactive.unselectAll` | Unselect All | `Ctrl+Shift+A` | pending |  |
| `common.Interactive.updateMenu` |  |  | pending |  |
| `common.InteractiveSelection` |  |  | pending |  |
| `common.InteractiveSelection.Rows` | Select Row(s) |  | pending |  |
| `common.InteractiveSelection.SelectColumns` | Select Column(s) |  | pending |  |
| `common.InteractiveSelection.SelectTable` | Select Table |  | pending |  |
| `common.InteractiveSelection.clear` |  |  | pending |  |
| `common.InteractiveSelection.cursor` |  |  | pending |  |
| `common.InteractiveSelection.reselectItem` |  |  | pending |  |
| `common.InteractiveSelection.selectItem` |  |  | pending |  |
| `common.InteractiveSelection.selectItems` |  |  | pending |  |
| `common.InteractiveSelection.selectionMenu` |  |  | pending |  |
| `common.InteractiveSelection.selectionTool` | Select item(s) |  | pending |  |
| `common.InteractiveSelection.unselectItem` |  |  | pending |  |
| `common.InteractiveSelection.unselectItems` |  |  | pending |  |
| `pcbnew.Control.DdAppendBoard` |  |  | pending |  |
| `pcbnew.Control.changeTrackLayerNext` | Switch Track to Next Layer | `Ctrl++` | pending |  |
| `pcbnew.Control.changeTrackLayerPrev` | Switch Track to Previous Layer | `Ctrl+-` | pending |  |
| `pcbnew.Control.ddImportFootprint` |  |  | pending |  |
| `pcbnew.Control.flipBoard` | Flip Board View |  | pending |  |
| `pcbnew.Control.fpAutoZoom` | Automatic zoom |  | pending |  |
| `pcbnew.Control.graphicOutlines` | Sketch Graphic Items |  | pending |  |
| `pcbnew.Control.hideDynamicRatsnest` |  |  | pending |  |
| `pcbnew.Control.layerAlphaDec` | Decrease Layer Opacity | `{` | pending |  |
| `pcbnew.Control.layerAlphaInc` | Increase Layer Opacity | `}` | pending |  |
| `pcbnew.Control.layerBottom` | Switch to Copper (B.Cu) Layer | `PgDn` | pending |  |
| `pcbnew.Control.layerChanged` |  |  | pending |  |
| `pcbnew.Control.layerInner1` | Switch to Inner Layer 1 |  | pending |  |
| `pcbnew.Control.layerInner10` | Switch to Inner Layer 10 |  | pending |  |
| `pcbnew.Control.layerInner11` | Switch to Inner Layer 11 |  | pending |  |
| `pcbnew.Control.layerInner12` | Switch to Inner Layer 12 |  | pending |  |
| `pcbnew.Control.layerInner13` | Switch to Inner Layer 13 |  | pending |  |
| `pcbnew.Control.layerInner14` | Switch to Inner Layer 14 |  | pending |  |
| `pcbnew.Control.layerInner15` | Switch to Inner Layer 15 |  | pending |  |
| `pcbnew.Control.layerInner16` | Switch to Inner Layer 16 |  | pending |  |
| `pcbnew.Control.layerInner17` | Switch to Inner Layer 17 |  | pending |  |
| `pcbnew.Control.layerInner18` | Switch to Inner Layer 18 |  | pending |  |
| `pcbnew.Control.layerInner19` | Switch to Inner Layer 19 |  | pending |  |
| `pcbnew.Control.layerInner2` | Switch to Inner Layer 2 |  | pending |  |
| `pcbnew.Control.layerInner20` | Switch to Inner Layer 20 |  | pending |  |
| `pcbnew.Control.layerInner21` | Switch to Inner Layer 21 |  | pending |  |
| `pcbnew.Control.layerInner22` | Switch to Inner Layer 22 |  | pending |  |
| `pcbnew.Control.layerInner23` | Switch to Inner Layer 23 |  | pending |  |
| `pcbnew.Control.layerInner24` | Switch to Inner Layer 24 |  | pending |  |
| `pcbnew.Control.layerInner25` | Switch to Inner Layer 25 |  | pending |  |
| `pcbnew.Control.layerInner26` | Switch to Inner Layer 26 |  | pending |  |
| `pcbnew.Control.layerInner27` | Switch to Inner Layer 27 |  | pending |  |
| `pcbnew.Control.layerInner28` | Switch to Inner Layer 28 |  | pending |  |
| `pcbnew.Control.layerInner29` | Switch to Inner Layer 29 |  | pending |  |
| `pcbnew.Control.layerInner3` | Switch to Inner Layer 3 |  | pending |  |
| `pcbnew.Control.layerInner30` | Switch to Inner Layer 30 |  | pending |  |
| `pcbnew.Control.layerInner4` | Switch to Inner Layer 4 |  | pending |  |
| `pcbnew.Control.layerInner5` | Switch to Inner Layer 5 |  | pending |  |
| `pcbnew.Control.layerInner6` | Switch to Inner Layer 6 |  | pending |  |
| `pcbnew.Control.layerInner7` | Switch to Inner Layer 7 |  | pending |  |
| `pcbnew.Control.layerInner8` | Switch to Inner Layer 8 |  | pending |  |
| `pcbnew.Control.layerInner9` | Switch to Inner Layer 9 |  | pending |  |
| `pcbnew.Control.layerNext` | Switch to Next Layer | `+` | pending |  |
| `pcbnew.Control.layerPairPresetCycle` | Cycle Layer Pair Presets | `Shift+V` | pending |  |
| `pcbnew.Control.layerPrev` | Switch to Previous Layer | `-` | pending |  |
| `pcbnew.Control.layerToggle` | Toggle Layer | `V` | pending |  |
| `pcbnew.Control.layerTop` | Switch to Component (F.Cu) layer | `PgUp` | pending |  |
| `pcbnew.Control.localRatsnestTool` | Local Ratsnest |  | pending |  |
| `pcbnew.Control.netColorMode` | Net Color Mode (3-state) |  | pending |  |
| `pcbnew.Control.nextFootprint` | Display next footprint |  | pending |  |
| `pcbnew.Control.padDisplayMode` | Sketch Pads |  | pending |  |
| `pcbnew.Control.previousFootprint` | Display previous footprint |  | pending |  |
| `pcbnew.Control.ratsnestLineMode` | Curved Ratsnest Lines |  | pending |  |
| `pcbnew.Control.ratsnestModeCycle` | Ratsnest Mode (3-state) |  | pending |  |
| `pcbnew.Control.rehatchShapes` |  |  | pending |  |
| `pcbnew.Control.repairBoard` | Repair Board |  | pending |  |
| `pcbnew.Control.showLayersManager` | Appearance |  | pending |  |
| `pcbnew.Control.showNetInspector` | Net Inspector |  | pending |  |
| `pcbnew.Control.showPadNumbers` | Show Pad Numbers |  | pending |  |
| `pcbnew.Control.showRatsnest` | Show Ratsnest |  | pending |  |
| `pcbnew.Control.textOutlines` | Sketch Text Items |  | pending |  |
| `pcbnew.Control.trackDisplayMode` | Sketch Tracks | `K` | pending |  |
| `pcbnew.Control.updateLocalRatsnest` |  |  | pending |  |
| `pcbnew.Control.viaDisplayMode` | Sketch Vias |  | pending |  |
| `pcbnew.Control.zoneDisplayDisable` | Draw Zone Outlines |  | pending |  |
| `pcbnew.Control.zoneDisplayEnable` | Draw Zone Fills |  | pending |  |
| `pcbnew.Control.zoneDisplayOutlines` | Draw Zone Fill Fracture Borders |  | pending |  |
| `pcbnew.Control.zoneDisplayTesselation` | Draw Zone Fill Triangulation |  | pending |  |
| `pcbnew.Control.zoneDisplayToggle` | Toggle Zone Display |  | pending |  |
| `pcbnew.Control.zonesManager` | Zone Manager... |  | pending |  |
| `pcbnew.InspectionTool.DiffFootprint` | Compare Footprint with Library |  | pending |  |
| `pcbnew.InspectionTool.InspectClearance` | Clearance Resolution |  | pending |  |
| `pcbnew.InspectionTool.InspectConstraints` | Constraints Resolution |  | pending |  |
| `pcbnew.InspectionTool.ShowBoardStatistics` | Show Board Statistics |  | pending |  |
| `pcbnew.InspectionTool.ShowFootprintAssociations` | Show Footprint Associations |  | pending |  |
| `pcbnew.InteractiveSelection.DeselectNet` | Deselect All Tracks in Net |  | pending |  |
| `pcbnew.InteractiveSelection.FilterSelection` | Filter Selected Items... |  | pending |  |
| `pcbnew.InteractiveSelection.GrabUnconnected` | Grab Nearest Unconnected Footprints | `Shift+O` | pending |  |
| `pcbnew.InteractiveSelection.SelectConnection` | Select/Expand Connection | `U` | pending |  |
| `pcbnew.InteractiveSelection.SelectNet` | Select All Tracks in Net |  | pending |  |
| `pcbnew.InteractiveSelection.SelectNetChain` | Select All Tracks in Net Chain |  | pending |  |
| `pcbnew.InteractiveSelection.SelectOnSchematic` | Select on Schematic |  | pending |  |
| `pcbnew.InteractiveSelection.SelectOnSheet` | Sheet |  | pending |  |
| `pcbnew.InteractiveSelection.SelectSameSheet` | Items in Same Hierarchical Sheet |  | pending |  |
| `pcbnew.InteractiveSelection.SelectUnconnected` | Select All Unconnected Footprints | `O` | pending |  |
| `pcbnew.InteractiveSelection.SyncSelection` |  |  | pending |  |
| `pcbnew.InteractiveSelection.SyncSelectionWithNets` |  |  | pending |  |
| `pcbnew.InteractiveSelection.unrouteSegment` | Unroute Segment | `Backspace` | pending |  |
| `pcbnew.InteractiveSelection.unrouteSelected` | Unroute Selected |  | pending |  |
| `pcbnew.Picker.selectItemInteractively` |  |  | pending |  |
| `pcbnew.Picker.selectPointInteractively` |  |  | pending |  |

## Tier C — app-level (file, library, wizards, scripting, design blocks, misc) (136 actions)

| Action | Friendly name | Hotkey | Status | Notes |
|---|---|---|---|---|
| `common.API.pluginsReload` | Refresh Plugins |  | pending |  |
| `common.Checker.excludeMarker` | Exclude Marker |  | pending |  |
| `common.Checker.nextMarker` | Next Marker |  | pending |  |
| `common.Checker.prevMarker` | Previous Marker |  | pending |  |
| `common.Embed.embededFile` | Embedded Files |  | pending |  |
| `common.Embed.extractFile` | Extract File |  | pending |  |
| `common.Embed.removeFile` | Remove File |  | pending |  |
| `common.InteractivePicker.pickerSubTool` |  |  | pending |  |
| `common.InteractivePicker.pickerTool` |  |  | pending |  |
| `common.SuiteControl.about` | About KiCad |  | pending |  |
| `common.SuiteControl.configurePaths` | Configure Paths... |  | pending |  |
| `common.SuiteControl.donate` | Donate |  | pending |  |
| `common.SuiteControl.getInvolved` | Get Involved |  | pending |  |
| `common.SuiteControl.gettingStarted` | Getting Started with KiCad |  | pending |  |
| `common.SuiteControl.help` | Help |  | pending |  |
| `common.SuiteControl.listHotKeys` | List Hotkeys... | `Ctrl+F1` | pending |  |
| `common.SuiteControl.openPreferences` | Preferences... | `Ctrl+,` | pending |  |
| `common.SuiteControl.reportBug` | Report Bug |  | pending |  |
| `common.SuiteControl.showDesignBLockLibTable` | Manage Design Block Libraries... |  | pending |  |
| `common.SuiteControl.showFootprintLibTable` | Manage Footprint Libraries... |  | pending |  |
| `common.SuiteControl.showSymbolLibTable` | Manage Symbol Libraries... |  | pending |  |
| `common.TableEditor.addColAfter` | Add Column After |  | pending |  |
| `common.TableEditor.addColBefore` | Add Column Before |  | pending |  |
| `common.TableEditor.addRowAbove` | Add Row Above |  | pending |  |
| `common.TableEditor.addRowBelow` | Add Row Below |  | pending |  |
| `common.TableEditor.deleteColumns` | Delete Column(s) |  | pending |  |
| `common.TableEditor.deleteRows` | Delete Row(s) |  | pending |  |
| `common.TableEditor.exportTableCSV` | Export Table to CSV |  | pending |  |
| `common.TableEditor.mergeCells` | Merge Cells |  | pending |  |
| `common.TableEditor.unmergeCell` | Unmerge Cells |  | pending |  |
| `eeschema.Interactive.decrementPrimary` | Decrement Primary |  | pending |  |
| `eeschema.Interactive.decrementSecondary` | Decrement Secondary |  | pending |  |
| `eeschema.Interactive.increment` | Increment |  | pending |  |
| `eeschema.Interactive.incrementPrimary` | Increment Primary |  | pending |  |
| `eeschema.Interactive.incrementSecondary` | Increment Secondary |  | pending |  |
| `pcbnew.DRCTool.runDRC` | Design Rules Checker |  | pending |  |
| `pcbnew.DRETool.drcRuleEditor` | DRC Rule Editor |  | pending |  |
| `pcbnew.EditorControl.EditFpInFpEditor` | Open in Footprint Editor | `Ctrl+E` | pending |  |
| `pcbnew.EditorControl.EditLibFpInFpEditor` | Edit Library Footprint... | `Ctrl+Shift+E` | pending |  |
| `pcbnew.EditorControl.angleSnapModeChanged` |  |  | pending |  |
| `pcbnew.EditorControl.appendBoard` | Append Board... |  | pending |  |
| `pcbnew.EditorControl.assignNetclass` | Assign Netclass... |  | pending |  |
| `pcbnew.EditorControl.autoTrackWidth` | Automatically select track width |  | pending |  |
| `pcbnew.EditorControl.boardSetup` | Board Setup... |  | pending |  |
| `pcbnew.EditorControl.clearHighlight` | Clear Net Highlighting | `~` | pending |  |
| `pcbnew.EditorControl.collect3DModels` | Collect And Embed 3D Models |  | pending |  |
| `pcbnew.EditorControl.drillOrigin` | Drill/Place File Origin |  | pending |  |
| `pcbnew.EditorControl.drillResetOrigin` | Reset Drill Origin |  | pending |  |
| `pcbnew.EditorControl.drillSetOrigin` |  |  | pending |  |
| `pcbnew.EditorControl.exportFootprintAssociations` | Export Footprint Association (.cmp) File... |  | pending |  |
| `pcbnew.EditorControl.exportFootprints` | Export Footprints... |  | pending |  |
| `pcbnew.EditorControl.exportGenCAD` | Export GenCAD... |  | pending |  |
| `pcbnew.EditorControl.exportHyperlynx` | Hyperlynx... |  | pending |  |
| `pcbnew.EditorControl.exportIDF` | Export IDFv3... |  | pending |  |
| `pcbnew.EditorControl.exportSTEP` | Export STEP/GLB/BREP/XAO/PLY/STL... |  | pending |  |
| `pcbnew.EditorControl.exportSpecctraDSN` | Export Specctra DSN... |  | pending |  |
| `pcbnew.EditorControl.exportVRML` | Export VRML... |  | pending |  |
| `pcbnew.EditorControl.findByProperties` | Find by Properties... |  | pending |  |
| `pcbnew.EditorControl.generateBOM` | Bill of Materials... |  | pending |  |
| `pcbnew.EditorControl.generateD356File` | IPC-D-356 Netlist File... |  | pending |  |
| `pcbnew.EditorControl.generateDrillFiles` | Drill Files (.drl)... |  | pending |  |
| `pcbnew.EditorControl.generateGerbers` | Gerbers (.gbr)... |  | pending |  |
| `pcbnew.EditorControl.generateIPC2581File` | IPC-2581 File (.xml)... |  | pending |  |
| `pcbnew.EditorControl.generateODBPPFile` | ODB++ Output File... |  | pending |  |
| `pcbnew.EditorControl.generatePosFile` | Component Placement (.pos, .gbr)... |  | pending |  |
| `pcbnew.EditorControl.generateReportFile` | Footprint Report (.rpt)... |  | pending |  |
| `pcbnew.EditorControl.hideNet` | Hide Net in Ratsnest |  | pending |  |
| `pcbnew.EditorControl.highlightItem` |  |  | pending |  |
| `pcbnew.EditorControl.highlightNet` | Highlight Net | ``` | pending |  |
| `pcbnew.EditorControl.highlightNetChain` | Highlight Net Chain |  | pending |  |
| `pcbnew.EditorControl.highlightNetSelection` | Highlight Net |  | pending |  |
| `pcbnew.EditorControl.importNetlist` | Import Netlist... |  | pending |  |
| `pcbnew.EditorControl.importSpecctraSession` | Import Specctra Session... |  | pending |  |
| `pcbnew.EditorControl.lineMode45` | Line Modes |  | pending |  |
| `pcbnew.EditorControl.lineModeFree` | Line Modes |  | pending |  |
| `pcbnew.EditorControl.lineModeNext` | Line Modes | `Shift+Space` | pending |  |
| `pcbnew.EditorControl.lineModeOrthonal` | Line Modes |  | pending |  |
| `pcbnew.EditorControl.lock` | Lock |  | pending |  |
| `pcbnew.EditorControl.openNonKicadBoard` | Import Non-KiCad Board File... |  | pending |  |
| `pcbnew.EditorControl.placeFootprint` | Place Footprints | `A` | pending |  |
| `pcbnew.EditorControl.rescueAutosave` | Rescue |  | pending |  |
| `pcbnew.EditorControl.setTerminalPad` | Set Terminal Pad |  | pending |  |
| `pcbnew.EditorControl.showEeschema` | Switch to Schematic Editor |  | pending |  |
| `pcbnew.EditorControl.showNet` | Show Net in Ratsnest |  | pending |  |
| `pcbnew.EditorControl.toggleLastNetHighlight` | Toggle Last Net Highlight |  | pending |  |
| `pcbnew.EditorControl.toggleLock` | Toggle Lock | `L` | pending |  |
| `pcbnew.EditorControl.toggleNetHighlight` | Toggle Net Highlight | `Alt+`` | pending |  |
| `pcbnew.EditorControl.trackViaSizeChanged` |  |  | pending |  |
| `pcbnew.EditorControl.trackWidthDec` | Switch Track Width to Previous | `Shift+W` | pending |  |
| `pcbnew.EditorControl.trackWidthInc` | Switch Track Width to Next | `W` | pending |  |
| `pcbnew.EditorControl.unlock` | Unlock |  | pending |  |
| `pcbnew.EditorControl.viaSizeDec` | Decrease Via Size | `\` | pending |  |
| `pcbnew.EditorControl.viaSizeInc` | Increase Via Size | `'` | pending |  |
| `pcbnew.EditorControl.zoneDuplicate` | Duplicate Zone onto Layer... |  | pending |  |
| `pcbnew.EditorControl.zoneMerge` | Merge Zones |  | pending |  |
| `pcbnew.EditorControl.zonePriorityLower` | Lower |  | pending |  |
| `pcbnew.EditorControl.zonePriorityMoveToBottom` | Move to Bottom |  | pending |  |
| `pcbnew.EditorControl.zonePriorityMoveToTop` | Move to Top |  | pending |  |
| `pcbnew.EditorControl.zonePriorityRaise` | Raise |  | pending |  |
| `pcbnew.FpWizard.exportFpToEditor` | Export footprint to editor |  | pending |  |
| `pcbnew.FpWizard.resetWizardPrms` | Reset wizard parameters |  | pending |  |
| `pcbnew.FpWizard.showWizards` | Show wizards selector |  | pending |  |
| `pcbnew.InteractiveDiffPhaseSkew` | Show relative skew of diff pair tracks |  | pending |  |
| `pcbnew.ModuleEditor.checkFootprint` | Footprint Checker |  | pending |  |
| `pcbnew.ModuleEditor.closeFootprintTab` | Close Footprint Tab |  | pending |  |
| `pcbnew.ModuleEditor.copyFootprint` | Copy Footprint |  | pending |  |
| `pcbnew.ModuleEditor.createFootprint` | Create Footprint... |  | pending |  |
| `pcbnew.ModuleEditor.cutFootprint` | Cut Footprint |  | pending |  |
| `pcbnew.ModuleEditor.deleteFootprint` | Delete Footprint from Library |  | pending |  |
| `pcbnew.ModuleEditor.duplicateFootprint` | Duplicate Footprint |  | pending |  |
| `pcbnew.ModuleEditor.editFootprint` | Edit Footprint |  | pending |  |
| `pcbnew.ModuleEditor.exportFootprint` | Export Current Footprint... |  | pending |  |
| `pcbnew.ModuleEditor.footprintProperties` | Footprint Properties... |  | pending |  |
| `pcbnew.ModuleEditor.importFootprint` | Import Footprint... |  | pending |  |
| `pcbnew.ModuleEditor.loadFootprintFromBoard` | Load footprint from current PCB |  | pending |  |
| `pcbnew.ModuleEditor.newFootprint` | New Footprint | `Ctrl+N` | pending |  |
| `pcbnew.ModuleEditor.nextFootprintTab` | Next Footprint Tab |  | pending |  |
| `pcbnew.ModuleEditor.padTable` | Pad Table... |  | pending |  |
| `pcbnew.ModuleEditor.pasteFootprint` | Paste Footprint |  | pending |  |
| `pcbnew.ModuleEditor.pinFootprintTab` | Pin Footprint Tab |  | pending |  |
| `pcbnew.ModuleEditor.prevFootprintTab` | Previous Footprint Tab |  | pending |  |
| `pcbnew.ModuleEditor.renameFootprint` | Rename Footprint... |  | pending |  |
| `pcbnew.ModuleEditor.repairFootprint` | Repair Footprint |  | pending |  |
| `pcbnew.ModuleEditor.saveFootprintToBoard` | Insert footprint into PCB |  | pending |  |
| `pcbnew.Multichannel.generatePlacementRuleAreas` | Generate Placement Rule Areas... |  | pending |  |
| `pcbnew.Multichannel.repeatLayout` | Repeat Layout... |  | pending |  |
| `pcbnew.PcbDesignBlockControl.deleteDesignBlock` | Delete Design Block |  | pending |  |
| `pcbnew.PcbDesignBlockControl.editDesignBlockProperties` | Properties... |  | pending |  |
| `pcbnew.PcbDesignBlockControl.saveBoardAsDesignBlock` | Save Board as Design Block... |  | pending |  |
| `pcbnew.PcbDesignBlockControl.saveSelectionAsDesignBlock` | Save Selection as Design Block... |  | pending |  |
| `pcbnew.PcbDesignBlockControl.showDesignBlockPanel` | Design Blocks |  | pending |  |
| `pcbnew.PcbDesignBlockControl.updateDesignBlockFromBoard` | Update Design Block from Board |  | pending |  |
| `pcbnew.PcbDesignBlockControl.updateDesignBlockFromSelection` | Update Design Block from Selection |  | pending |  |
| `pcbnew.ReannotateTool.ShowReannotateDialog` | Geographical Reannotate... |  | pending |  |
| `pcbnew.ScriptingTool.pluginsShowFolder` | Open Plugin Directory |  | pending |  |
| `pcbnew.TableEditor.editTable` | Edit Table... | `Ctrl+E` | pending |  |
