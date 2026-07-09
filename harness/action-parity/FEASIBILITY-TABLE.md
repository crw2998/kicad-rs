
Verdict counts (best-of across probed boards): N/A-dialog=18, WORKS=15, interactive=13, invalid=7, no-op=16, probe-exception=2, sel-error=2

| Action | Verdict | Observed (board:status) | Meaning |
|---|---|---|---|
| `common.Interactive.delete` | WORKS | trailcam_jlc.kicad_pcb (supp):works; trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `common.Interactive.duplicate` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `common.Interactive.group` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Interactive.ungroup` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.AlignAndDistribute.alignCenterX` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignLeft` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignTop` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.Array.createArray` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Convert.convertToArc` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.Convert.convertToKeepout` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.Convert.convertToLines` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.Convert.convertToPoly` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.Convert.convertToTracks` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.Convert.convertToZone` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.Convert.outsetItems` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.EditorControl.assignNetclass` | N/A-dialog | trailcam_jlc (extra):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.EditorControl.toggleLock` | WORKS | trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.EditorControl.trackWidthDec` | no-op | trailcam_jlc (extra):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.EditorControl.trackWidthInc` | no-op | trailcam_jlc (extra):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.EditorControl.viaSizeDec` | no-op | trailcam_jlc (extra):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.EditorControl.viaSizeInc` | no-op | trailcam_jlc (extra):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.EditorControl.zoneDuplicate` | interactive | trailcam_jlc (extra):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.EditorControl.zoneMerge` | probe-exception | trailcam_jlc (extra):probe-exception | probe harness exception (usually AS_BUSY residue) |
| `pcbnew.EditorControl.zonePriorityLower` | interactive | trailcam_jlc (extra):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.EditorControl.zonePriorityRaise` | interactive | trailcam_jlc (extra):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.Generator.regenerateAll` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.regenerateSelected` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.GlobalEdit.cleanupGraphics` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.cleanupTracksAndVias` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.editTextAndGraphics` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.editTracksAndVias` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.globalDeletions` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.removeUnusedPads` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.swapLayers` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.chamferLines` | N/A-dialog | trailcam_jlc.kicad_pcb (supp):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.changeTrackWidth` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:opens-dialog | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.deleteFull` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works; trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.doDelete` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.dogboneCorners` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.duplicate` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.duplicateIncrementPads` | interactive | interf_u.kicad_pcb:interactive; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.extendLines` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.filletLines` | N/A-dialog | trailcam_jlc.kicad_pcb (supp):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.filletTracks` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.flip` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.healShapes` | N/A-dialog | trailcam_jlc.kicad_pcb (supp):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.intersectPolygons` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.lock` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.mergePolygons` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.mirrorHoriontally` | WORKS | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op; trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.mirrorVertically` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.move` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.moveExact` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.packAndMoveFootprints` | probe-exception | interf_u.kicad_pcb:probe-exception; trailcam_jlc.kicad_pcb:probe-exception | probe harness exception (usually AS_BUSY residue) |
| `pcbnew.InteractiveEdit.properties` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.rotateCcw` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.rotateCw` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.simplifyPolygons` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.subtractPolygons` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.swap` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.unlock` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.PadTool.ApplyPadSettings` | sel-error | trailcam_jlc (extra):sel-error | could not build the probe selection on this board |
| `pcbnew.PadTool.CopyPadSettings` | sel-error | trailcam_jlc (extra):sel-error | could not build the probe selection on this board |
| `pcbnew.PadTool.enumeratePads` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.placePad` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PositionRelative.positionRelative` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.ZoneFiller.zoneFill` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.ZoneFiller.zoneFillAll` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.ZoneFiller.zoneFillDirty` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.ZoneFiller.zoneUnfill` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.ZoneFiller.zoneUnfillAll` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
