# pcbr via sizing — declarative sizing + a Global-Edit port (the KiCad-faithful alternative to "normalize")

Status: proposal (not implemented). Supersedes the earlier ad-hoc `normalize --fab`
idea, which is **not a KiCad concept** (`grep normalize.*via|fab.*legal` over all of
pcbnew/ returns nothing). This plan mirrors how official KiCad actually models via
sizing, per the "follow real KiCad" rule.

## 1. Motivation — the friction

In the rvE route the agent hand-edited the board with `sed` **4×** to bump every
`(size 0.5)` via to `(size 0.6)`, because pcbr laid 0.5 mm vias (0.10 mm annular)
that fail the jlcpcb gate (`annular_min = 0.13 mm`, `fab_profiles.rs:48`). It was a
treadmill: the board default stays 0.5 mm, so every subsequent `route`/`via`
regenerated sub-fab vias, and checkpoint-restores re-imported them. The blind `sed`
is also a correctness hazard (it would clobber any intentionally-0.5 mm via and
never fixes the default).

Root cause is that **pcbr's via sizing is not declarative** and the two via-emitting
paths disagree:
- `route` takes the via diameter from `SizesSettings` via `import_sizes(board)`
  (0.5 mm), overridable only by a net-class `via_diameter` (`route.rs:354-360`).
- the standalone `via` command reads a *different* field, `custom_via_size`
  (`route.rs:1227`), and ignores net class entirely.
- `init --fab jlcpcb` stamps the **net class** via to 0.6/0.3 but leaves the
  **operational** board default at 0.5 mm — so the fab seed never reaches the
  commands that actually lay vias.

## 2. How KiCad does it (the model to follow)

**(a) Sizing is declarative; the router never lays a sub-DR via.** PNS sources the
via diameter from design settings (`pcbnew/router/pns_kicad_iface.cpp:1199-1215`):
```cpp
if( bds.UseNetClassVia() && aStartItem )   // net-class via size
    viaDiameter = <net-class via>;
else
    viaDiameter = bds.GetCurrentViaSize();  // the "current" predefined via size
```
So the via size always comes from the net class or the board's current predefined
via size — set in Board Setup → Design Rules. Under-annular vias don't get created.

**(b) Existing copper is fixed by "Global Edit Tracks & Vias"**
(`pcbnew/dialogs/dialog_global_edit_tracks_and_vias.cpp:251`): batch-set the
selected/filtered tracks & vias to **either net-class values** (the
`SetTrackSegmentWidth(item, undo, /*useNetclass=*/true)` branch) **or a specified
predefined size** (`m_setToSpecifiedValues` → pick from the via-size list), filtered
by net/layer/selection, and undo-able. This is the real operation behind "normalize."

**(c) DRC** flags the annular violation; the user remedies via (b).

## 3. Plan

### 3.1 Make pcbr via sizing declarative (the root fix — most important)

- Unify via-size resolution into one path used by BOTH `route` and `via`, mirroring
  `pns_kicad_iface`: **net-class via if the net's class defines one, else the board's
  current via size** from design settings. Retire the `SizesSettings` vs
  `custom_via_size` divergence.
- `init --fab <profile>` (and the `--fab` apply path) seeds the **board's current
  via size/drill** to the fab-legal value, not just the net class.
- Result: after `init --fab jlcpcb`, every `route`/`via`/GND-stitch lays a fab-legal
  via **by construction** — the `sed` treadmill disappears at the source, no
  remediation needed in the common case.

### 3.2 Per-op override: `route`/`via --via-size [--via-drill]`

The explicit escape hatch, equivalent to KiCad's "current via size" pick for one
operation. Defaults to the declarative size from §3.1 when omitted.

### 3.3 `pcbr edit-vias` — port of Global Edit Tracks & Vias (remediate existing copper)

```
pcbr edit-vias --board B
    ( --to-netclass | --via-size D [--via-drill d] )   # set to net-class or specified
    [--net NAME] [--layer L] [--undersized]            # filters (KiCad's net/layer filter)
    [--out FILE] [--json]
```
- `--to-netclass`: set each matching via to its net class's via size (the dialog's
  default branch). `--via-size/--via-drill`: set to a specified size.
- `--undersized` (pcbr extra): match only vias whose annular ring is below the
  active fab/design-rule minimum — i.e. fix exactly the offenders, nothing else.
  This is the safe, targeted replacement for the blind `sed`.
- Snapshots before writing (undo-able, like every pcbr write); reports
  `{changed, by_size}` in `--json`.
- (Track-width global edit — `edit-tracks --to-netclass|--width` — is the same
  dialog's other half; defer unless needed. Vias are the demonstrated pain.)

## 4. Why this over `normalize --fab`

- It's the **actual KiCad model** (declarative sizing + Global-Edit), not a bespoke
  fab verb. Faithful to the "follow real KiCad" rule.
- The root fix (§3.1) means remediation (§3.3) is rarely needed — no treadmill.
- `edit-vias` is **general** (any size change, any net/layer), not fab-specific, and
  the `--undersized` filter makes the fab-fix case a one-liner without the `sed`
  hazard.

## 5. Implementation sketch

- `route.rs`: single `resolve_via_size(board, net)` → (diameter, drill) implementing
  `UseNetClassVia ? class : board-current`; call it from both `route` and `via`;
  delete the `import_sizes`/`custom_via_size` split. Add `--via-size/--via-drill`
  plumbing.
- `fab_profiles.rs` / `init`: stamp the board current via size+drill from the
  profile (e.g. jlcpcb 0.6/0.3), alongside the existing net-class stamp.
- `main.rs` + a small `vias.rs`: `edit-vias` (filter → resize → snapshot → write).
- Tests: `init --fab jlcpcb` then `route`/`via`/stitch lays only ≥0.13 mm-annular
  vias; `edit-vias --undersized` on a board full of 0.5 mm vias → all fab-legal, no
  other via touched; net/layer filter; `--to-netclass` matches the class.

## 6. Open decisions

- Should the standalone `via` stitch default to net-class or board-current size?
  KiCad's "place via" uses the *current* via size; proposal: board-current, but honor
  the stitched net's class if it sets one (consistent with §3.1).
- Keep `via --via-size`'s relationship to `custom_via_size` (write-through, or drop
  the field)? Proposal: drop `custom_via_size` as a separate concept; the board
  current via size is the single source.
- `edit-vias` default when neither `--to-netclass` nor `--via-size` given → error
  (must choose), not a silent no-op.
