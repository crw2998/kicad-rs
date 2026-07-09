
Verdict counts (best-of across probed boards): N/A-dialog=40, WORKS=20, interactive=47, invalid=34, no-op=63, probe-exception=1

| Action | Verdict | Observed (board:status) | Meaning |
|---|---|---|---|
| `common.Groups.groupProperties` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Groups.selectNewGroupMember` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Interactive.addToGroup` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Interactive.delete` | WORKS | trailcam_jlc.kicad_pcb (supp):works; trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `common.Interactive.duplicate` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `common.Interactive.group` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Interactive.removeFromGroup` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `common.Interactive.ungroup` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.AlignAndDistribute.alignBottom` | WORKS | trailcam_jlc.kicad_pcb (m4w2):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignCenterX` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignCenterY` | WORKS | trailcam_jlc.kicad_pcb (m4w2):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignLeft` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignRight` | WORKS | trailcam_jlc.kicad_pcb (m4w2):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.alignTop` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeHorizontallyGaps` | WORKS | trailcam_jlc.kicad_pcb (m4w2):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.AlignAndDistribute.distributeVerticallyGaps` | WORKS | trailcam_jlc.kicad_pcb (m4w2):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.Array.createArray` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Autoplacer.autoplaceOffboard` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.Autoplacer.autoplaceSelected` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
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
| `pcbnew.Generator.genCacnelEdit` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.Generator.genFinishEdit` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.Generator.genRemove` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.genStartEdit` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.genUpdateEdit` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.regenerateAll` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.regenerateAllTuning` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.regenerateSelected` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.Generator.showManager` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.GlobalEdit.changeFootprint` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.changeFootprints` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.cleanupGraphics` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.cleanupTracksAndVias` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.editTeardrops` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.editTextAndGraphics` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.editTracksAndVias` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.globalDeletions` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.migrate3DModels` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.GlobalEdit.removeUnusedPads` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.swapLayers` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.updateFootprint` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.GlobalEdit.updateFootprints` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.alignedDimension` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.applyDesignBlockLayout` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.arc` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.arcPosture` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.barcode` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.bezier` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.centerDimension` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.changeDimensionArrows` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.circle` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.closeOutline` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.copperThievingZone` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.ddImportGraphics` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.decWidth` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.deleteLastPoint` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.drawTable` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.ellipse` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.ellipseArc` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.graphicPolygon` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.incWidth` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.leader` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.line` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.orthogonalDimension` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.placeCharacteristics` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.placeDesignBlock` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.placeImportedGraphics` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.placeLinkedDesignBlock` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.placePoint` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.placeReferenceImage` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.placeStackup` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.radialDimension` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.rectangle` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.ruleArea` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.saveToLinkedDesignBlock` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveDrawing.setAnchor` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveDrawing.similarZone` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.text` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.textbox` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.via` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveDrawing.zone` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveDrawing.zoneCutout` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.FindMove` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.chamferLines` | N/A-dialog | trailcam_jlc.kicad_pcb (supp):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.changeTrackWidth` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:opens-dialog | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.deleteFull` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works; trailcam_jlc.kicad_pcb (supp):works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.doDelete` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.dogboneCorners` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.duplicate` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.duplicateIncrementPads` | interactive | interf_u.kicad_pcb:interactive; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.editVertices` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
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
| `pcbnew.InteractiveEdit.moveCorner` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.moveExact` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.moveMidpoint` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.packAndMoveFootprints` | interactive | interf_u.kicad_pcb:probe-exception; trailcam_jlc.kicad_pcb:probe-exception; trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.properties` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveEdit.rotateCcw` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.rotateCw` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.simplifyPolygons` | interactive | trailcam_jlc.kicad_pcb (supp):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveEdit.skip` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.subtractPolygons` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveEdit.swap` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.InteractiveEdit.swapGateNets` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.swapPadNets` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveEdit.unlock` | invalid | interf_u.kicad_pcb:invalid; trailcam_jlc.kicad_pcb:invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveMove.copyWithReference` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveMove.move` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveMove.moveIndividually` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveMove.moveWithReference` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveRouter.AttemptFinish` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.Autoroute` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.BreakTrack` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.CancelCurrentItem` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.ContinueFromEnd` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.CustomTrackViaSize` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveRouter.CycleRouterMode` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.DiffPair` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveRouter.DiffPairDialog` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveRouter.Drag45Degree` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.DragFreeAngle` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.HighlightMode` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.InlineDrag` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.PlaceBlindVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.PlaceMicroVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.PlaceVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.RouteSelected` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.RouteSelectedFromEnd` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceBlindVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceMicroVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SelLayerAndPlaceVia` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SelectLayerPair` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveRouter.SettingsDialog` | N/A-dialog | trailcam_jlc.kicad_pcb (m4w2):opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.InteractiveRouter.ShoveMode` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SingleTrack` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.InteractiveRouter.SwitchPosture` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.SwitchRounding45` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.SwitchRounding90` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.SwitchRoundingArc45` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.SwitchRoundingArc90` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.SwitchRoundingToNext` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.InteractiveRouter.UndoLastSegment` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.InteractiveRouter.WalkaroundMode` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.LengthTuner.Settings` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.LengthTuner.TuneDiffPair` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.LengthTuner.TuneDiffPairSkew` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.LengthTuner.TuneSingleTrack` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.MicrowaveTool.createFunctionShape` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.MicrowaveTool.createGap` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.MicrowaveTool.createLine` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.MicrowaveTool.createStub` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.MicrowaveTool.createStubArc` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PadTool.ApplyPadSettings` | no-op | trailcam_jlc (extra):sel-error; trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.CopyPadSettings` | no-op | trailcam_jlc (extra):sel-error; trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.PushPadSettings` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.defaultPadProperties` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.enumeratePads` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.explodePad` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.placePad` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PadTool.recombinePad` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.PointEditor.addCorner` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PointEditor.arcKeepCenter` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PointEditor.arcKeepEndpoint` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PointEditor.arcKeepRadius` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PointEditor.chamferCorner` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PointEditor.removeCorner` | interactive | trailcam_jlc.kicad_pcb (m4w2):interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.PositionRelative.interactiveOffsetTool` | invalid | trailcam_jlc.kicad_pcb (m4w2):invalid | RAS_INVALID -- action name not registered for the board frame |
| `pcbnew.PositionRelative.positionRelative` | no-op | interf_u.kicad_pcb:no-op; trailcam_jlc.kicad_pcb:no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.ZoneFiller.zoneFill` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.ZoneFiller.zoneFillAll` | N/A-dialog | interf_u.kicad_pcb:opens-dialog; trailcam_jlc.kicad_pcb:opens-dialog | pops a modal dialog -> blocks the headless event loop (N/A) |
| `pcbnew.ZoneFiller.zoneFillDirty` | no-op | trailcam_jlc.kicad_pcb (supp):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.ZoneFiller.zoneUnfill` | interactive | interf_u.kicad_pcb:timeout; trailcam_jlc.kicad_pcb:interactive | activates an interactive tool that waits for canvas events (AS_BUSY after) |
| `pcbnew.ZoneFiller.zoneUnfillAll` | WORKS | interf_u.kicad_pcb:works; trailcam_jlc.kicad_pcb:works | RunAction executes and mutates the board (undoable) |
| `pcbnew.lengthTuner.AmplDecrease` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.lengthTuner.AmplIncrease` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.lengthTuner.SpacingDecrease` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
| `pcbnew.lengthTuner.SpacingIncrease` | no-op | trailcam_jlc.kicad_pcb (m4w2):no-op | RunAction returns RAS_OK but board unchanged (needs params / wrong selection) |
