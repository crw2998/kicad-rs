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
| A | board-mutating editing | 188 | 0 | 1 | 19 | 67 |
| B | selection / view / appearance / inspection | 238 | 236 | 0 | 2 | 0 |
| C | app-level (file, library, wizards, scripting, design blocks, misc) | 136 | 132 | 0 | 4 | 0 |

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
| `common.Groups.groupProperties` |  |  | N/A (not registered for the board frame) |  |
| `common.Groups.selectNewGroupMember` |  |  | N/A (not registered for the board frame) |  |
| `common.Interactive.addToGroup` | Add Items |  | N/A (not registered for the board frame) |  |
| `common.Interactive.group` | Group Items |  | N/A (not registered for the board frame) | capability: `pcbui create group --items K,…` (undo-capable; pcbnew accepts the grouped board) |
| `common.Interactive.removeFromGroup` | Remove Items |  | N/A (not registered for the board frame) |  |
| `common.Interactive.ungroup` | Ungroup Items |  | N/A (not registered for the board frame) | capability: `pcbui create ungroup --item GROUP_KIID` |
| `pcbnew.AlignAndDistribute.alignBottom` | Align to Bottom |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.alignCenterX` | Align to Horizontal Center |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.alignCenterY` | Align to Vertical Center |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.alignLeft` | Align to Left |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 2 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.alignRight` | Align to Right |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.alignTop` | Align to Top |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 2 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | Distribute Horizontally by Centers |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.distributeHorizontallyGaps` | Distribute Horizontally with Even Gaps |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | Distribute Vertically by Centers |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.AlignAndDistribute.distributeVerticallyGaps` | Distribute Vertically with Even Gaps |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.Array.createArray` | Create Array... | `Ctrl+T` | no-op-verified |  |
| `pcbnew.Autoplacer.autoplaceOffboard` | Place Off-Board Footprints |  | N/A (dialog) |  |
| `pcbnew.Autoplacer.autoplaceSelected` | Place Selected Footprints |  | N/A (dialog) |  |
| `pcbnew.Convert.convertToArc` | Create Arc from Selection |  | interactive-M5 |  |
| `pcbnew.Convert.convertToKeepout` | Create Rule Area from Selection... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.convertToLines` | Create Lines from Selection... |  | interactive-M5 |  |
| `pcbnew.Convert.convertToPoly` | Create Polygon from Selection... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.convertToTracks` | Create Tracks from Selection |  | interactive-M5 |  |
| `pcbnew.Convert.convertToZone` | Create Zone from Selection... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.Convert.outsetItems` | Create Outsets from Selection... |  | interactive-M5 |  |
| `pcbnew.Generator.genCacnelEdit` |  |  | N/A (not registered for the board frame) |  |
| `pcbnew.Generator.genFinishEdit` |  |  | N/A (not registered for the board frame) |  |
| `pcbnew.Generator.genRemove` |  |  | no-op-verified |  |
| `pcbnew.Generator.genStartEdit` |  |  | no-op-verified |  |
| `pcbnew.Generator.genUpdateEdit` |  |  | no-op-verified |  |
| `pcbnew.Generator.regenerateAll` | Rebuild All Generators |  | no-op-verified |  |
| `pcbnew.Generator.regenerateAllTuning` | Update All Tuning Patterns |  | no-op-verified |  |
| `pcbnew.Generator.regenerateSelected` | Rebuild Selected Generators |  | no-op-verified |  |
| `pcbnew.Generator.showManager` | Generators Manager |  | no-op-verified |  |
| `pcbnew.GlobalEdit.changeFootprint` | Change Footprint... |  | N/A (dialog) |  |
| `pcbnew.GlobalEdit.changeFootprints` | Change Footprints... |  | N/A (dialog) |  |
| `pcbnew.GlobalEdit.cleanupGraphics` | Cleanup Graphics... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.cleanupTracksAndVias` | Cleanup Tracks & Vias... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.editTeardrops` | Edit Teardrops... |  | N/A (dialog) |  |
| `pcbnew.GlobalEdit.editTextAndGraphics` | Edit Text & Graphics Properties... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.editTracksAndVias` | Edit Track & Via Properties... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.globalDeletions` | Global Deletions... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.migrate3DModels` | Migrate 3D Models... |  | N/A (not registered for the board frame) |  |
| `pcbnew.GlobalEdit.removeUnusedPads` | Remove Unused Pads... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.swapLayers` | Swap Layers... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.GlobalEdit.updateFootprint` | Update Footprint... |  | N/A (dialog) |  |
| `pcbnew.GlobalEdit.updateFootprints` | Update Footprints from Library... |  | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.alignedDimension` | Draw Aligned Dimensions |  | interactive-M5 | capability: `pcbui create dimension` (create-oracle accept+twin-diff; pcbnew Update() recompute matches our serialized text) |
| `pcbnew.InteractiveDrawing.applyDesignBlockLayout` | Apply Design Block Layout |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.arc` | Draw Arcs | `Ctrl+Shift+A` | interactive-M5 | capability: `pcbui create arc` (create-oracle accept+twin-diff) |
| `pcbnew.InteractiveDrawing.arcPosture` | Switch Arc Posture | `/` | no-op-verified |  |
| `pcbnew.InteractiveDrawing.barcode` | Add Barcode |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.bezier` | Draw Bezier Curve | `Ctrl+Shift+B` | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.centerDimension` | Draw Center Dimensions |  | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.changeDimensionArrows` | Switch Dimension Arrows |  | no-op-verified |  |
| `pcbnew.InteractiveDrawing.circle` | Draw Circles | `Ctrl+Shift+C` | interactive-M5 | capability: `pcbui create circle` (create-oracle accept+twin-diff) |
| `pcbnew.InteractiveDrawing.closeOutline` | Close Outline |  | no-op-verified |  |
| `pcbnew.InteractiveDrawing.copperThievingZone` | Draw Copper Thieving Zone |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.ddImportGraphics` |  |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.decWidth` | Decrease Line Width | `Ctrl+-` | no-op-verified |  |
| `pcbnew.InteractiveDrawing.deleteLastPoint` | Delete Last Point | `Backspace` | no-op-verified |  |
| `pcbnew.InteractiveDrawing.drawTable` | Draw Tables |  | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.ellipse` | Draw Ellipse |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.ellipseArc` | Draw Elliptical Arcs |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.graphicPolygon` | Draw Polygons | `Ctrl+Shift+P` | N/A (dialog) | capability: `pcbui create poly` (create-oracle accept+twin-diff) |
| `pcbnew.InteractiveDrawing.incWidth` | Increase Line Width | `Ctrl++` | no-op-verified |  |
| `pcbnew.InteractiveDrawing.leader` | Draw Leaders |  | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.line` | Draw Lines | `Ctrl+Shift+L` | interactive-M5 | capability: `pcbui create line` (create-oracle accept+twin-diff) |
| `pcbnew.InteractiveDrawing.orthogonalDimension` | Draw Orthogonal Dimensions | `Ctrl+Shift+H` | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.placeCharacteristics` | Add Board Characteristics |  | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.placeDesignBlock` | Place Design Block | `Shift+B` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.placeImportedGraphics` | Import Graphics... | `Ctrl+Shift+F` | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.placeLinkedDesignBlock` | Place Linked Design Block |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.placePoint` | Place Point |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.placeReferenceImage` | Place Reference Images |  | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.placeStackup` | Add Stackup Table |  | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.radialDimension` | Draw Radial Dimensions |  | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.rectangle` | Draw Rectangles |  | interactive-M5 | capability: `pcbui create rect` (create-oracle accept+twin-diff) |
| `pcbnew.InteractiveDrawing.ruleArea` | Draw Rule Areas | `Ctrl+Shift+K` | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.saveToLinkedDesignBlock` | Save to Linked Design Block |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveDrawing.setAnchor` | Place the Footprint Anchor | `Ctrl+Shift+N` | no-op-verified |  |
| `pcbnew.InteractiveDrawing.similarZone` | Add a Similar Zone | `Ctrl+Shift+.` | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.text` | Draw Text | `Ctrl+Shift+T` | N/A (dialog) | capability: `pcbui create text` (dialog-bound; verified via create-oracle accept+twin-diff, see harness/action-parity/CAPABILITY-AUDIT.md) |
| `pcbnew.InteractiveDrawing.textbox` | Draw Text Boxes |  | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.via` | Place Vias | `Ctrl+Shift+X` | interactive-M5 |  |
| `pcbnew.InteractiveDrawing.zone` | Draw Filled Zones | `Alt+Z` | N/A (dialog) |  |
| `pcbnew.InteractiveDrawing.zoneCutout` | Add a Zone Cutout | `Shift+C` | N/A (dialog) |  |
| `pcbnew.InteractiveEdit.FindMove` | Get and Move Footprint | `T` | N/A (dialog) |  |
| `pcbnew.InteractiveEdit.chamferLines` | Chamfer Lines... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.changeTrackWidth` | Change Track Width |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.deleteFull` | Delete Full Track | `Shift+Del` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 3 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.dogboneCorners` | Dogbone Corners... |  | interactive-M5 |  |
| `pcbnew.InteractiveEdit.duplicateIncrementPads` | Duplicate and Increment | `Ctrl+Shift+D` | interactive-M5 |  |
| `pcbnew.InteractiveEdit.editVertices` | Edit Corners... |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveEdit.extendLines` | Extend Lines to Meet |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.filletLines` | Fillet Lines... |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.filletTracks` | Fillet Tracks |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.flip` | Change Side / Flip | `F` | verified-against-oracle | kicad-pcb-tools; 4/5 cases pass (residual = zone-refill/render-cache, see M4-KEYSTONE.md) |
| `pcbnew.InteractiveEdit.healShapes` | Heal Shapes |  | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.intersectPolygons` | Intersect Polygons |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.mergePolygons` | Merge Polygons |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.mirrorHoriontally` | Mirror Horizontally |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.mirrorVertically` | Mirror Vertically |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.moveCorner` | Move Corner To... |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.moveExact` | Move Exactly... | `Shift+M` | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.moveMidpoint` | Move Midpoint To... |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.packAndMoveFootprints` | Pack and Move Footprints | `P` | interactive-M5 |  |
| `pcbnew.InteractiveEdit.properties` | Properties... | `E` | N/A (dialog) | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.InteractiveEdit.rotateCcw` | Rotate Counterclockwise | `R` | verified-against-oracle | kicad-pcb-tools; 4/5 cases pass (residual = zone-refill/render-cache, see M4-KEYSTONE.md) |
| `pcbnew.InteractiveEdit.rotateCw` | Rotate Clockwise | `Shift+R` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 3 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.simplifyPolygons` | Simplify Polygons |  | interactive-M5 |  |
| `pcbnew.InteractiveEdit.skip` | Skip | `Tab` | no-op-verified |  |
| `pcbnew.InteractiveEdit.subtractPolygons` | Subtract Polygons |  | no-op-verified |  |
| `pcbnew.InteractiveEdit.swap` | Swap | `Alt+S` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 2 oracle case(s) pass after+undo |
| `pcbnew.InteractiveEdit.swapGateNets` | Swap Gate Nets |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveEdit.swapPadNets` | Swap Pad Nets |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveMove.copyWithReference` | Copy with Reference... |  | interactive-M5 |  |
| `pcbnew.InteractiveMove.move` | Move | `M` | interactive-M5 |  |
| `pcbnew.InteractiveMove.moveIndividually` | Move Individually | `Ctrl+M` | interactive-M5 |  |
| `pcbnew.InteractiveMove.moveWithReference` | Move with Reference... |  | interactive-M5 |  |
| `pcbnew.InteractiveRouter.AttemptFinish` | Attempt Finish | `F` | no-op-verified |  |
| `pcbnew.InteractiveRouter.Autoroute` | Attempt Finish Selected (Autoroute) | `Shift+F` | no-op-verified |  |
| `pcbnew.InteractiveRouter.BreakTrack` | Break Track |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.CancelCurrentItem` | Cancel Current Item |  | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.ContinueFromEnd` | Route From Other End | `Ctrl+E` | no-op-verified |  |
| `pcbnew.InteractiveRouter.CustomTrackViaSize` | Custom Track/Via Size... | `Q` | N/A (dialog) |  |
| `pcbnew.InteractiveRouter.CycleRouterMode` | Cycle Router Mode |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.DiffPair` | Route Differential Pair | `6` | interactive-M5 |  |
| `pcbnew.InteractiveRouter.DiffPairDialog` | Differential Pair Dimensions... |  | N/A (dialog) |  |
| `pcbnew.InteractiveRouter.Drag45Degree` | Drag 45 Degree Mode | `D` | no-op-verified |  |
| `pcbnew.InteractiveRouter.DragFreeAngle` | Drag Free Angle | `G` | no-op-verified |  |
| `pcbnew.InteractiveRouter.HighlightMode` | Router Highlight Mode |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.InlineDrag` |  |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.PlaceBlindVia` | Place Blind/Buried Via | `Shift+Alt+V` | no-op-verified |  |
| `pcbnew.InteractiveRouter.PlaceMicroVia` | Place Microvia | `Ctrl+V` | no-op-verified |  |
| `pcbnew.InteractiveRouter.PlaceVia` | Place Through Via | `V` | no-op-verified |  |
| `pcbnew.InteractiveRouter.RouteSelected` | Route Selected | `Shift+X` | no-op-verified |  |
| `pcbnew.InteractiveRouter.RouteSelectedFromEnd` | Route Selected From Other End | `Shift+E` | no-op-verified |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceBlindVia` | Select Layer and Place Blind/Buried Via... | `Alt+<` | no-op-verified |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceMicroVia` | Select Layer and Place Micro Via... |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceVia` | Select Layer and Place Through Via... | `<` | no-op-verified |  |
| `pcbnew.InteractiveRouter.SelectLayerPair` | Set Layer Pair... |  | N/A (dialog) |  |
| `pcbnew.InteractiveRouter.SettingsDialog` | Interactive Router Settings... | `Ctrl+<` | N/A (dialog) |  |
| `pcbnew.InteractiveRouter.ShoveMode` | Router Shove Mode |  | no-op-verified |  |
| `pcbnew.InteractiveRouter.SingleTrack` | Route Single Track | `X` | interactive-M5 |  |
| `pcbnew.InteractiveRouter.SwitchPosture` | Switch Track Posture | `/` | no-op-verified |  |
| `pcbnew.InteractiveRouter.SwitchRounding45` | Track Corner Mode 45 | `Ctrl+W` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.SwitchRounding90` | Track Corner Mode 90 | `Ctrl+Alt+W` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.SwitchRoundingArc45` | Track Corner Mode Arc 45 | `Ctrl+Shift+W` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.SwitchRoundingArc90` | Track Corner Mode Arc 90 | `Alt+W` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.SwitchRoundingToNext` | Track Corner Mode Switch | `Ctrl+/` | N/A (not registered for the board frame) |  |
| `pcbnew.InteractiveRouter.UndoLastSegment` | Undo Last Segment | `Backspace` | no-op-verified |  |
| `pcbnew.InteractiveRouter.WalkaroundMode` | Router Walkaround Mode |  | no-op-verified |  |
| `pcbnew.LengthTuner.Settings` | Length Tuning Settings | `Ctrl+L` | no-op-verified |  |
| `pcbnew.LengthTuner.TuneDiffPair` | Tune Length of a Differential Pair | `8` | interactive-M5 |  |
| `pcbnew.LengthTuner.TuneDiffPairSkew` | Tune Skew of a Differential Pair | `9` | interactive-M5 |  |
| `pcbnew.LengthTuner.TuneSingleTrack` | Tune Length of a Single Track | `7` | interactive-M5 |  |
| `pcbnew.MicrowaveTool.createFunctionShape` | Draw Microwave Polygonal Shapes |  | interactive-M5 |  |
| `pcbnew.MicrowaveTool.createGap` | Draw Microwave Gaps |  | interactive-M5 |  |
| `pcbnew.MicrowaveTool.createLine` | Draw Microwave Lines |  | interactive-M5 |  |
| `pcbnew.MicrowaveTool.createStub` | Draw Microwave Stubs |  | interactive-M5 |  |
| `pcbnew.MicrowaveTool.createStubArc` | Draw Microwave Arc Stubs |  | interactive-M5 |  |
| `pcbnew.PadTool.ApplyPadSettings` | Paste Default Pad Properties to Selected |  | no-op-verified |  |
| `pcbnew.PadTool.CopyPadSettings` | Copy Pad Properties to Default |  | no-op-verified |  |
| `pcbnew.PadTool.PushPadSettings` | Push Pad Properties to Other Pads... |  | no-op-verified |  |
| `pcbnew.PadTool.defaultPadProperties` | Default Pad Properties... |  | no-op-verified |  |
| `pcbnew.PadTool.enumeratePads` | Renumber Pads... |  | no-op-verified |  |
| `pcbnew.PadTool.explodePad` | Edit Pad as Graphic Shapes | `Ctrl+E` | no-op-verified |  |
| `pcbnew.PadTool.placePad` | Add Pad |  | no-op-verified |  |
| `pcbnew.PadTool.recombinePad` | Finish Pad Edit | `Ctrl+E` | no-op-verified |  |
| `pcbnew.PointEditor.addCorner` | Create Corner | `Ins` | interactive-M5 |  |
| `pcbnew.PointEditor.arcKeepCenter` | Keep Arc Center, Adjust Radius |  | interactive-M5 |  |
| `pcbnew.PointEditor.arcKeepEndpoint` | Keep Arc Endpoints or Direction of Starting Point |  | interactive-M5 |  |
| `pcbnew.PointEditor.arcKeepRadius` | Keep Arc Radius and Center, adjust angle |  | interactive-M5 |  |
| `pcbnew.PointEditor.chamferCorner` | Chamfer Corner |  | interactive-M5 |  |
| `pcbnew.PointEditor.removeCorner` | Remove Corner |  | interactive-M5 |  |
| `pcbnew.PositionRelative.interactiveOffsetTool` | Interactive Offset Tool |  | N/A (not registered for the board frame) |  |
| `pcbnew.PositionRelative.positionRelative` | Position Relative To... | `Shift+P` | no-op-verified |  |
| `pcbnew.ZoneFiller.zoneFill` | Draft Fill Selected Zone(s) |  | interactive-M5 |  |
| `pcbnew.ZoneFiller.zoneFillAll` | Fill All Zones | `B` | implemented | action-parity rig 2026-07-09: RunAction pops a modal dialog under Xvfb, blocking the IPC event loop -> no headless ground truth via the RunAction oracle (drive via staged UpdateItems/DeleteItems instead). See harness/action-parity/FEASIBILITY.md. |
| `pcbnew.ZoneFiller.zoneFillDirty` |  |  | no-op-verified |  |
| `pcbnew.ZoneFiller.zoneUnfill` | Unfill Selected Zone(s) |  | interactive-M5 |  |
| `pcbnew.ZoneFiller.zoneUnfillAll` | Unfill All Zones | `Ctrl+B` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.lengthTuner.AmplDecrease` | Decrease Amplitude | `4` | no-op-verified |  |
| `pcbnew.lengthTuner.AmplIncrease` | Increase Amplitude | `3` | no-op-verified |  |
| `pcbnew.lengthTuner.SpacingDecrease` | Decrease Spacing | `2` | no-op-verified |  |
| `pcbnew.lengthTuner.SpacingIncrease` | Increase Spacing | `1` | no-op-verified |  |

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
| `common.Interactive.delete` | Delete | `Del` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 4 oracle case(s) pass after+undo |
| `common.Interactive.deleteTool` | Interactive Delete Tool |  | pending |  |
| `common.Interactive.duplicate` | Duplicate | `Ctrl+D` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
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
| `pcbnew.EditorControl.lock` | Lock |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 2 oracle case(s) pass after+undo |
| `pcbnew.EditorControl.openNonKicadBoard` | Import Non-KiCad Board File... |  | pending |  |
| `pcbnew.EditorControl.placeFootprint` | Place Footprints | `A` | pending | capability: `pcbui create footprint --lib …` (add a NEW footprint from a .pretty library; create-oracle accept, pcbnew LoadBoard + reference/pad/pos confirmed) |
| `pcbnew.EditorControl.rescueAutosave` | Rescue |  | pending |  |
| `pcbnew.EditorControl.setTerminalPad` | Set Terminal Pad |  | pending |  |
| `pcbnew.EditorControl.showEeschema` | Switch to Schematic Editor |  | pending |  |
| `pcbnew.EditorControl.showNet` | Show Net in Ratsnest |  | pending |  |
| `pcbnew.EditorControl.toggleLastNetHighlight` | Toggle Last Net Highlight |  | pending |  |
| `pcbnew.EditorControl.toggleLock` | Toggle Lock | `L` | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 2 oracle case(s) pass after+undo |
| `pcbnew.EditorControl.toggleNetHighlight` | Toggle Net Highlight | `Alt+`` | pending |  |
| `pcbnew.EditorControl.trackViaSizeChanged` |  |  | pending |  |
| `pcbnew.EditorControl.trackWidthDec` | Switch Track Width to Previous | `Shift+W` | pending |  |
| `pcbnew.EditorControl.trackWidthInc` | Switch Track Width to Next | `W` | pending |  |
| `pcbnew.EditorControl.unlock` | Unlock |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
| `pcbnew.EditorControl.viaSizeDec` | Decrease Via Size | `\` | pending |  |
| `pcbnew.EditorControl.viaSizeInc` | Increase Via Size | `'` | pending |  |
| `pcbnew.EditorControl.zoneDuplicate` | Duplicate Zone onto Layer... |  | pending |  |
| `pcbnew.EditorControl.zoneMerge` | Merge Zones |  | verified-against-oracle | kicad-pcb-tools + `pcbui act`; 1 oracle case(s) pass after+undo |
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
