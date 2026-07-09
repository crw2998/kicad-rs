# M4 keystone — action-parity oracle verification (wave 2)

Script-written by `gen_m4_keystone.py`; regenerate with:
`python3 verify-rust.py --json verify-rust.json && python3 gen_m4_keystone.py`.

Every row replays a recorded real-pcbnew-9.0.2 ground-truth case
(oracle-refs/) through `pcbui act` — the real `kicad-tool` ToolManager
dispatching `kicad-pcb-tools` ops — then byte-compares (UUID-normalized,
both sides through our serializer) the AFTER board and the UNDO round-trip.

**Cases: 44/45 full pass (after 44/45, undo 45/45).**

## Per-case results

| Case | Family | Action(s) | After | Undo |
|---|---|---|---|---|
| ad-align-bottom | AlignDistribute | `pcbnew.AlignAndDistribute.alignBottom` | PASS | PASS |
| ad-align-centerx | AlignDistribute | `pcbnew.AlignAndDistribute.alignCenterX` | PASS | PASS |
| ad-align-centery | AlignDistribute | `pcbnew.AlignAndDistribute.alignCenterY` | PASS | PASS |
| ad-align-left | AlignDistribute | `pcbnew.AlignAndDistribute.alignLeft` | PASS | PASS |
| ad-align-right | AlignDistribute | `pcbnew.AlignAndDistribute.alignRight` | PASS | PASS |
| ad-align-top | AlignDistribute | `pcbnew.AlignAndDistribute.alignTop` | PASS | PASS |
| ad-distribute-h-centers | AlignDistribute | `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | PASS | PASS |
| ad-distribute-h-gaps | AlignDistribute | `pcbnew.AlignAndDistribute.distributeHorizontallyGaps` | PASS | PASS |
| ad-distribute-v-centers | AlignDistribute | `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | PASS | PASS |
| ad-distribute-v-gaps | AlignDistribute | `pcbnew.AlignAndDistribute.distributeVerticallyGaps` | PASS | PASS |
| cpt-flip | InteractiveEdit | `pcbnew.InteractiveEdit.flip` | PASS | PASS |
| cpt-rotate-ccw | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCcw` | PASS | PASS |
| ec-lock-C5 | EditorControl | `pcbnew.EditorControl.lock` | PASS | PASS |
| ec-togglelock-C6 | EditorControl | `pcbnew.EditorControl.toggleLock` | PASS | PASS |
| ec-unlock-P1 | EditorControl | `pcbnew.EditorControl.unlock` | PASS | PASS |
| ie-changetrackwidth | InteractiveEdit | `pcbnew.InteractiveEdit.changeTrackWidth` | PASS | PASS |
| ie-delete-R2 | InteractiveEdit | `common.Interactive.delete` | PASS | PASS |
| ie-deletefull-R1 | InteractiveEdit | `pcbnew.InteractiveEdit.deleteFull` | PASS | PASS |
| ie-duplicate-R3 | InteractiveEdit | `common.Interactive.duplicate` | PASS | PASS |
| ie-flip-C1 | InteractiveEdit | `pcbnew.InteractiveEdit.flip` | PASS | PASS |
| ie-flip-D1 | InteractiveEdit | `pcbnew.InteractiveEdit.flip` | PASS | PASS |
| ie-rotate-ccw-C1 | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCcw` | PASS | PASS |
| ie-rotate-ccw-multi | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCcw` | PASS | PASS |
| ie-rotate-cw-C1 | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCw` | PASS | PASS |
| ie-swap-C1-C2 | InteractiveEdit | `pcbnew.InteractiveEdit.swap` | PASS | PASS |
| pic-align-left | AlignDistribute | `pcbnew.AlignAndDistribute.alignLeft` | PASS | PASS |
| pic-delete | InteractiveEdit | `common.Interactive.delete` | PASS | PASS |
| pic-rotate-cw | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCw` | PASS | PASS |
| seq-rotate-flip-C2 | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCcw`, `pcbnew.InteractiveEdit.flip` | FAIL | PASS |
| seq2-rotate-unfillall | sequence | `pcbnew.InteractiveEdit.rotateCcw`, `pcbnew.ZoneFiller.zoneUnfillAll` | PASS | PASS |
| tc-align-top-fps | AlignDistribute | `pcbnew.AlignAndDistribute.alignTop` | PASS | PASS |
| tc-delete-track | InteractiveEdit | `common.Interactive.delete` | PASS | PASS |
| tc-delete-via | InteractiveEdit | `common.Interactive.delete` | PASS | PASS |
| tc-deletefull-track | InteractiveEdit | `pcbnew.InteractiveEdit.deleteFull` | PASS | PASS |
| tc-deletefull-via | InteractiveEdit | `pcbnew.InteractiveEdit.deleteFull` | PASS | PASS |
| tc-flip-fp | InteractiveEdit | `pcbnew.InteractiveEdit.flip` | PASS | PASS |
| tc-lock-track | EditorControl | `pcbnew.EditorControl.lock` | PASS | PASS |
| tc-mirror-h-tracks | InteractiveEdit | `pcbnew.InteractiveEdit.mirrorHoriontally` | PASS | PASS |
| tc-mirror-v-tracks | InteractiveEdit | `pcbnew.InteractiveEdit.mirrorVertically` | PASS | PASS |
| tc-rotate-ccw-fp | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCcw` | PASS | PASS |
| tc-rotate-cw-track | InteractiveEdit | `pcbnew.InteractiveEdit.rotateCw` | PASS | PASS |
| tc-swap-fps | InteractiveEdit | `pcbnew.InteractiveEdit.swap` | PASS | PASS |
| tc-togglelock-via | EditorControl | `pcbnew.EditorControl.toggleLock` | PASS | PASS |
| tc-zone-merge | EditorControl | `pcbnew.EditorControl.zoneMerge` | PASS | PASS |
| tc-zone-unfill-all | ZoneFiller | `pcbnew.ZoneFiller.zoneUnfillAll` | PASS | PASS |

## Per-action verification rollup (implemented actions)

| Action | Cases | After | Undo |
|---|---|---|---|
| `common.Interactive.delete` | 4 | 4/4 | 4/4 |
| `common.Interactive.duplicate` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.alignBottom` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.alignCenterX` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.alignCenterY` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.alignLeft` | 2 | 2/2 | 2/2 |
| `pcbnew.AlignAndDistribute.alignRight` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.alignTop` | 2 | 2/2 | 2/2 |
| `pcbnew.AlignAndDistribute.distributeHorizontallyCenters` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.distributeHorizontallyGaps` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.distributeVerticallyCenters` | 1 | 1/1 | 1/1 |
| `pcbnew.AlignAndDistribute.distributeVerticallyGaps` | 1 | 1/1 | 1/1 |
| `pcbnew.EditorControl.lock` | 2 | 2/2 | 2/2 |
| `pcbnew.EditorControl.toggleLock` | 2 | 2/2 | 2/2 |
| `pcbnew.EditorControl.unlock` | 1 | 1/1 | 1/1 |
| `pcbnew.EditorControl.zoneMerge` | 1 | 1/1 | 1/1 |
| `pcbnew.InteractiveEdit.changeTrackWidth` | 1 | 1/1 | 1/1 |
| `pcbnew.InteractiveEdit.deleteFull` | 3 | 3/3 | 3/3 |
| `pcbnew.InteractiveEdit.flip` | 5 | 4/5 | 5/5 |
| `pcbnew.InteractiveEdit.mirrorHoriontally` | 1 | 1/1 | 1/1 |
| `pcbnew.InteractiveEdit.mirrorVertically` | 1 | 1/1 | 1/1 |
| `pcbnew.InteractiveEdit.rotateCcw` | 6 | 5/6 | 6/6 |
| `pcbnew.InteractiveEdit.rotateCw` | 3 | 3/3 | 3/3 |
| `pcbnew.InteractiveEdit.swap` | 2 | 2/2 | 2/2 |
| `pcbnew.ZoneFiller.zoneFillAll` | 0 | 0/0 | 0/0 |
| `pcbnew.ZoneFiller.zoneUnfillAll` | 2 | 2/2 | 2/2 |

## Full Tier-A feasibility totals (188 actions)

| Status | Count |
|---|---|
| no-op-verified | 58 |
| interactive-M5 | 43 |
| N/A (dialog) | 38 |
| N/A (not registered for the board frame) | 29 |
| verified-against-oracle | 19 |
| implemented | 1 |
| **Total** | **188** |

## Beyond Tier A

6 of the 26 implemented actions live outside the Tier-A table and are
verified by the same oracle loop: `common.Interactive.delete` /
`.duplicate` (Tier B) and `pcbnew.EditorControl.lock` / `.unlock` /
`.toggleLock` / `.zoneMerge` (Tier C) — see their rows in
docs/ACTIONS-PARITY.md.

`pcbnew.ZoneFiller.zoneFillAll` is dialog-bound in the GUI (progress
modal -> RunAction-unreachable headlessly) but implemented headlessly
over kicad-zone-filler and verified **via board state**: two cold fills
of the unfilled trailcam board are byte-identical, and unfill->fill
byte-identically reproduces the board's original stored fills.

## Deviations (documented, with evidence)

- **seq-rotate-flip-C2** (the one failing case): the recording's second
  action ran after the rig's recovery `Escape` cleared the API selection;
  real pcbnew's `RequestSelection` then fell back to a **cursor pick** and
  flipped the GND zone under the parked pointer (evidence: the oracle's
  after-state leaves C2 at the plain-rotate result and LEFT_RIGHT-flips zone
  `00000000-...-4cdec22b` about its own position). Cursor picking is the M5
  gesture path (collectors stubbed by design in M4); tracked there. The
  multi-action + multi-undo flow itself is verified by seq2-rotate-unfill.
- `zoneMerge` firstZone order + Clipper2 ring starts + RunAction rotate
  parameter loss: see kicad-pcb-tools/COVERAGE.md 'Oracle-verified
  behavioral findings'.

