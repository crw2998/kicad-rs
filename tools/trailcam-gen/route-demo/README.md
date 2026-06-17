# trail-camera place-and-route demo (pcbr)

End-to-end **placement + routing** of the `trailcam-gen` schematic (37 components,
41 nets, a 12 V ESP32-WROOM-32 + OV2640 + microSD board) driven entirely by the
`pcbr` harness on a 100×100 mm, 4-layer board. This is the first real-board
shakedown of the harness — the schematic was authored by a program
(`trailcam-gen`), and so was each placement (`place.py` per strategy).

## Result (independently re-verified with `pcbr status/conflicts/netcheck/drc`)

| Strategy | Placement idea | Routed | DRC | Conflicts | Netcheck | Vias |
|---|---|---|---|---|---|---|
| **blocks** | functional-block clustering | **98/98 ✓** | 1* | 0 | OK pad-for-pad | 58 |
| force | force-directed (ratsnest-min) | 77/98 | 1* | 0 | OK | 25 |
| dataflow | signal-flow linear | 76/98 | 0 | 0 | OK | 8 |

`*` The single DRC error on blocks/force is `items_not_allowed — keepout area of
J2`: the substitute microSD footprint (`microSD_HC_Hirose_DM3AT-SF-PEJM5`) has its
own pad 11 grazing its own keepout zone. It is a footprint-library geometry quirk,
**not** an inter-net copper short (conflicts = 0 proves electrical cleanliness).

**`blocks/routed.kicad_pcb` is a fully-routed, conflict-free, netlist-equivalent
board.** View `blocks/routed-all-layers.png` (with refs) or `blocks/routed-signals.png`.

Functional-block clustering decisively beat the other two; the partial tracks'
shortfalls were specific, documented placement-density faults (SD pull-ups colinear
with no escape channel; camera-data pads on the ESP32 edge facing away from the
header; an over-compressed power column).

## Layout

```
base/      base.kicad_pcb (+.kicad_pro net classes), trailcam.net, parts.json,
           ratsnest.json, mkparts.py — the reproducible starting point (pcbr init output)
blocks/    place.py (placement program) + placement.json + routed.kicad_pcb (+.kicad_pro) + renders
force/     "
dataflow/  "
route_workflow.js   the orchestration script (3 parallel place→route tracks)
```

## Reproduce / re-verify

```sh
PCBR=…/target/debug/pcbr
# the base board was built (footprints from /usr/share/kicad/footprints):
#   trailcam-gen | kicad-cli-rs sch export netlist | pcbr init --layers 4 --outline 100x100 --fab jlcpcb
# re-verify any routed board (run IN-PLACE so the sibling .kicad_pro net classes apply):
$PCBR fill     --board blocks/routed.kicad_pcb
$PCBR status   --board blocks/routed.kicad_pcb --json   # routed 98/98, unconnected 0
$PCBR conflicts --board blocks/routed.kicad_pcb         # 0
$PCBR netcheck --board blocks/routed.kicad_pcb --net base/trailcam.net   # OK pad-for-pad
$PCBR drc      --board blocks/routed.kicad_pcb          # 1 (the J2 footprint keepout artifact)
```

## Harness gaps this run surfaced (to fix before the next board)

- `autoroute` ignores net-class clearance (lays 0.10 mm where Power needs 0.20 mm).
- PNS won't transition an **SMD→SMD** net onto inner layers (stays F.Cu) — the main
  completion limiter; and `route --layer In1/In2` drops the inner leg for such nets.
- `route`/`autoroute` report `completed:true,len=0` on a miss — verify with cluster `status`.
- `fill` must be re-run before every `drc` (stale GND pour → phantom shorts); routing to
  `--out <other-dir>` drops the sibling `.kicad_pro` net classes (false-clean DRC).
