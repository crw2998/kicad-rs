# pcbr pad zone-connection / thermal override — design plan

Status: proposal (not implemented). Companion to `VIA_SIZING_PLAN.md`. Closes a
"detect-but-can't-remedy" gap: pcbr's DRC reports `starved_thermal`, but pcbr has no
command to fix it, so the rvE agent hand-edited the board with the `Edit` tool.

## 1. Motivation — the friction

`drc --fab jlcpcb` raised a `starved_thermal` on SW2's GND pad — a thermal-relief pad
whose fill couldn't form the required ≥2 spokes (a board-edge 0402 straddled by other
descents). pcbr can *detect* this (`zone.rs` `eval_zone_connection_for` /
zone_connections provider) but offers **no remedy** — its zone surface is only `zone`
(add a pour), `zones` (list), `fill` (re-pour). The agent's only path was the `Edit`
tool, adding `(zone_connect 2)` to the pad. That worked, but hand-editing footprint
pad internals is exactly the by-hand surgery we want to eliminate.

## 2. How KiCad does it (the model to follow)

Thermal connection is a **per-pad property with a resolution chain**, plus zone-level
geometry, plus a DRC rule for the spoke-count requirement.

**(a) Per-pad connection mode** — `ZONE_CONNECTION` enum (`pcbnew/zones.h:46`),
serialized as `(zone_connect N)`:

| value | mode | meaning |
|---|---|---|
| `-1` | INHERITED | defer to footprint/zone default |
| `0` | NONE | pad isolated from the pour |
| `1` | THERMAL | thermal relief (spokes) |
| `2` | FULL | **solid** — pad flooded by copper *(what the agent set)* |
| `3` | THT_THERMAL | thermal only for through-hole pads |

Stored as the pad's local override: `PAD::Set/GetLocalZoneConnection()`
(`pcbnew/pad.h:633-636`), default `INHERITED`. The **effective** mode is resolved by
`GetZoneConnectionOverrides()` (`pad.h:747`): **pad-local if set, else footprint
default, else the zone's pad-connection default.** Set in the GUI via Pad Properties →
"Connection to copper zones" (`dialog_pad_properties.cpp:755`); **Push Pad Properties**
(`dialog_push_pad_properties.cpp`) batch-copies it to other pads.

**(b) Per-pad thermal geometry overrides** — also on the pad:
`SetLocalThermalSpokeWidthOverride()` (`pad.h:753`) and `SetThermalSpokeAngle()`
(`pad.h:769`). These change spoke *width/angle*, not count.

**(c) Zone-level thermal settings** — `ZONE_SETTINGS` (`zone_settings.h:165-166`):
`m_ThermalReliefGap` (0.5 mm default) and `m_ThermalReliefSpokeWidth` (0.5 mm), plus
the zone's default pad connection. Widening the spoke or shrinking the gap can let a
cramped pad form its spokes.

**(d) The spoke-count requirement is a DRC rule**, not a fixed value:
`MIN_RESOLVED_SPOKES_CONSTRAINT`, evaluated per pad/zone/layer
(`drc_test_provider_zone_connections.cpp:120`; default min = 2). A custom rule can set
`min_resolved_spokes`, so relaxing the *requirement* is a rules change, not a board
edit.

So `starved_thermal` has a spectrum of legitimate KiCad remedies: change the pad's
**connection mode** (solid / none), change **spoke geometry** (width), change the
**zone default**, relax the **min-spoke rule**, or physically re-route so the pad
forms 2 spokes (the "real" fix).

## 3. Plan

### 3.1 `pcbr set-zone-connect` — per-pad connection override (primary)

```
pcbr set-zone-connect --board B --ref <FP.pad>
    --mode inherited|none|thermal|solid|tht-thermal
    [--out FILE] [--json]
```
- Sets the pad's local `ZONE_CONNECTION` (`(zone_connect N)` with the mapping above),
  mirroring the Pad Properties field. `--ref U4.2` style selector (reuse `locate`'s
  resolver). Snapshots before write (undo-able). Reports the old→new mode.
- **Batch / push form** (mirrors Push Pad Properties): `--ref U4.*` or
  `--net GND --footprint J2` style filters to set many pads at once.
- A `fill` afterwards is required to realise the change (note it in output).

### 3.2 Per-pad spoke geometry override (secondary)

```
pcbr set-thermal --board B --ref <FP.pad> [--spoke-width W] [--spoke-angle A]
```
Mirrors `SetLocalThermalSpokeWidthOverride` / `SetThermalSpokeAngle`. Lets a cramped
thermal pad keep relief but with wider/re-angled spokes. (Lower priority — width
doesn't fix a count shortage; included for completeness.)

### 3.3 Zone-level thermal settings (secondary)

Extend the existing `zone` command (or a `set-zone-thermal`):
`--thermal-gap G --spoke-width W --pad-connection thermal|solid|none|tht`. Mirrors
`ZONE_SETTINGS` so the *default* for all the zone's pads is editable, not just per-pad.

### 3.4 Spoke-count requirement = DRC rule (document, don't add board state)

Relaxing `min_resolved_spokes` is a custom-rule change (`.kicad_dru`), which pcbr's
DRC engine already parses. Document that path; don't bake a per-board knob for it.

## 4. Choosing a remedy (caveats to surface in `--help`)

- **Solid** (what the agent used) removes thermal relief: fine for a GND pour
  electrically, but the pad gets harder to hand-solder/rework. Good default for
  reflow-only / ground pads; flag the trade-off.
- **None** isolates the pad — only correct if it genuinely shouldn't connect.
- **Wider spoke** keeps relief but won't fix a *count* shortage on its own.
- The cleanest fix is often **re-routing/placement** so the pad can form 2 spokes;
  the override is the escape hatch when geometry won't allow it.

So `set-zone-connect` is the targeted, KiCad-faithful primary; the others are the rest
of the spectrum KiCad exposes.

## 5. Implementation sketch

- New `set-zone-connect` (and optional `set-thermal`) in `main.rs` + a small
  `pad_edit.rs`: resolve `--ref` → footprint+pad (reuse `locate`), set the pad's
  `zone_connect` field in the model, snapshot, write. Mirror the `ZONE_CONNECTION`
  ordinal mapping exactly (`-1/0/1/2/3`).
- `zone`/`set-zone-thermal`: write `m_ThermalReliefGap` / `m_ThermalReliefSpokeWidth`
  / pad-connection default onto the zone.
- The DRC side already resolves the effective mode (`eval_zone_connection_for`), so no
  detector change — these commands just feed it.
- Tests: a board with a `starved_thermal` pad → `set-zone-connect --mode solid` →
  `fill` → `drc` shows 0 starved_thermal, the pad serialised as `(zone_connect 2)`;
  `--mode thermal` round-trips; batch `--ref U4.*` sets all matching pads; the change
  is undo-able.

## 6. Open decisions

- Selector syntax for the batch form — glob (`U4.*`), `--net`, `--footprint`, or all
  three? Proposal: `--ref` (single or glob) + optional `--net` filter, matching how
  `locate`/`freeze` already select.
- Should `set-zone-connect` auto-`fill` (so the effect is immediate) or just mark the
  zone dirty and require an explicit `fill` (consistent with the rest of pcbr)?
  Proposal: require explicit `fill`, print a reminder — matches existing fill
  semantics and keeps the write cheap.
- `set-thermal`/zone-level: ship now or defer until a run actually needs them?
  Proposal: ship `set-zone-connect` first (the demonstrated need); defer 3.2/3.3.
