# Painter-agent notes for the rig (M2 netnames / netcolors)

Status from the painter side (pcbui + kicad-pcb-painter), 2026-07-04:

- pcbui `render` fully supports the m2 scenario schema as generated:
  `pcb_display.net_names_mode` / `pad_numbers`, prl `board.net_color_mode`,
  and the `"pro"` delta (deep-merged into the board's `.kicad_pro` with the
  same dict-recurse / array-replace semantics as `capture.py build_project`).

## ACTION NEEDED: m2-netcolors `nc-all-class` scenarios — add `"priority"` to every class entry

The current `pro.net_settings.classes` entries carry only `name` +
`pcb_color`. **KiCad 9.0.2 cannot load such entries**: `readNetClass`
(`common/project/net_settings.cpp`, 9.0.2, the `int priority =
entry["priority"];` line — no `contains()` guard, unlike master which
guards at master:135) does an unconditional const-json key access. With
`priority` missing this is nlohmann UB/throw, and the whole `classes`
array load aborts → **the PWR/SIG classes never exist in the capture
session** → pattern assignments resolve to implicit (colorless) netclasses
→ the reference PNGs show *no netclass colors at all*.

Verified empirically on the current `refs/m2-netcolors/ca-aa0-nc-all-class/*`:
zero pixels of `rgb(0,224,80)` / `rgb(255,0,255)` in any ref (the
magenta-ish pixels are the Margin-layer color / red+blue blends). Every
KiCad-written `.kicad_pro` always includes `priority` (9.0.2 `saveNetclass`
writes it unconditionally), so hand-written scenario classes should too:

```json
"classes": [
  { "name": "Default", "priority": 2147483647 },
  { "name": "PWR", "priority": 0, "pcb_color": "rgb(0, 224, 80)" },
  { "name": "SIG", "priority": 1, "pcb_color": "rgb(255, 0, 255)" }
]
```

After regenerating + re-capturing `m2-netcolors` (`nc-all-class` at least),
the painter side is ready — our netclass resolution (label + pattern
assignments, priority aggregation) is already unit-tested against the C++.

## FYI: current T1 status against the existing refs (painter renders)

- `m2-netnames` ca-aa0 (nn-all / nn-pads / nn-tracks / nn-fcu × 6 boards):
  20/24 PASS. The 4 FAILs are all `multinetclasses_drc` at 0.08–0.11%
  (interior 0, all edge-allowed) — a **netname-independent** rasterizer
  edge-rounding delta (identical mismatch count with netnames off; tiny
  board → huge pad-edge/area ratio). Likely covered by the in-flight
  kicad-gal AA/rounding work.
- `m2-netcolors` ca-aa0: `nc-all-net` 5/6 PASS, `nc-rats` 4/6 PASS (same
  multinetclasses_drc baseline; plus `multichannel_mixer-unrouted` which
  needs **ratsnest rendering** — nc-rats keeps `ratsnest_global: true`, and
  the unrouted board's refs are full of airwires we don't draw yet (other
  M2 work item)). `nc-all-class`: blocked on the scenario fix above.
