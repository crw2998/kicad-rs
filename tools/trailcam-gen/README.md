# trailcam-gen

Proof that the Rust port's data model can be driven **directly** (no GUI) to
*author* a schematic from scratch — not just read/analyze/export existing ones.

It builds a real, electrically-complete **12 V trail-camera** design:

* 12 V input → **MP1584EN** buck (5 V) → **AMS1117-3.3** LDO (3.3 V), with
  bootstrap cap, power inductor, freewheel Schottky, feedback divider,
  decoupling and a power-on LED;
* **ESP32-WROOM-32** MCU with EN/IO0 reset+boot straps (buttons), decoupling
  and UART breakout;
* **OV2640** DVP camera module (the ESP32-CAM sensor) with SCCB pull-ups;
* **microSD** push-push socket on a 4-bit SD/MMC bus with pull-ups.

37 components, 41 nets.

## How it works

`src/builder.rs` is a thin authoring layer over `kicad-sch`'s model + writer.
It hides the fiddly invariants required for a *valid, connected* file:

* IU scaling (1 mm = 10000 IU);
* the placed-symbol contract — a flattened `lib_symbol` (so `kicad-sch-conn`
  sees pins), instance `pins` (so the writer emits them), and an `(instances)`
  block carrying the reference on **every sheet path the symbol's screen is
  reached by** (derived at save time — see "Hierarchical sheets" below);
* pin connection points via the symbol transform
  (`pos + transform·lib_pin.position`, matching `symbol_pin_position`) —
  including for **rotated / mirrored** placements (`place_rot`,
  `place_real_rot`, `Place::…rot().mirror()`), where the returned `Sym`
  resolves pins through the transform and the label/power helpers stub from the
  transformed points;
* Reference/Value placement from the library's own field offsets, with
  `.ref_at()` / `.value_at()` overrides (see `BLOCK-AUTHOR-GUIDE.md`);
* power symbols and PWR_FLAGs, grid-snapping to KiCad's 1.27 mm grid, and
  automatic unique-reference de-duplication across independently-authored blocks.

### Two ways to connect — both real

**Wires.** `b.wire(a, b)` emits a wire (`SchLine` on `SchLayerId::Wire`) and
`b.junction(p)` a junction; both are first-class connectivity items, consumed
by `kicad-sch-conn`'s port of `CONNECTION_GRAPH` exactly as KiCad consumes
them. This is the normal KiCad idiom: across the 85 demo sheets shipped with
KiCad 9.0.2 there are 11 924 wires and 223 global labels, and on the three
wire-routed demos that were compared against the real `kicad-cli 9.0.2`
(`pic_programmer`, `ecc83-pp`, `complex_hierarchy`) our netlist is node-for-node
and name-for-name identical. `src/bin/wire_demo.rs` is a complete worked example
with **no labels at all**; `tests/wires.rs` pins the behaviour.

There is no autorouter and no wire tool to split a trunk for you, so **use
`b.tee(p)` at every branch point**: it splits the wires that pass through `p`
and adds the junction dot, which is the only form that means the same thing in
every KiCad version. The rule underneath: a wire **END** landing in the
**middle** of another wire does not connect on its own. A junction at that
midpoint *does* connect it — here and in KiCad from 2026-03 (`CONNECTION_GRAPH`
commit `6b8479c9`, upstream issue 23143) — but **not** in any 9.0.x, which
predates that fix and reads the same file as two nets. Splitting the trunk
removes the version dependency entirely. `BLOCK-AUTHOR-GUIDE.md` §"Routing with
wires" has the detail; `tests/wires.rs` pins every case.

**Coincidence.** A net can also be formed by *placing* a global label (same
name) or a power symbol exactly on each pin's connection point, with no wire
between them. That is what the trail-camera design uses throughout: the four
blocks (`power/esp32/camera/sdcard.rs`) were authored independently, in
parallel, by agents that never saw each other's coordinates — a shared net name
is the only thing they could agree on, and a wire needs two endpoints.
It is a legitimate style, not a workaround for missing wire support — but it is
not how a human-authored KiCad schematic usually looks, so prefer wires for
local nets inside a block.

## Run

```
cargo run -p trailcam-gen           # writes scratch/out/{trailcam.kicad_sch,
                                    #   sym-lib-table, trailcam.kicad_sym,
                                    #   power.kicad_sym}
kicad-cli-rs sch export netlist trailcam.kicad_sch -o trailcam.net
kicad-cli-rs sch erc    trailcam.kicad_sch -o trailcam.erc.rpt
kicad-cli-rs sch export svg --output . trailcam.kicad_sch
```

`Builder::save(dir, name)` writes the schematic **plus** a project
`sym-lib-table` and a `.kicad_sym` for every symbol the generator defined
itself, so the library nicknames on the sheet actually resolve. Use it instead
of `finish()` unless you only want the text.

### Hierarchical sheets

`save()` emits a **file set**, so a design can be split across sheets:

```rust
let div = b.sheet("divider", "divider", SheetRect::new(88.9, 33.02, 25.4, 25.4));
let pin_in  = b.sheet_pin(div, "IN",  SheetSide::Left, 7.62);
let pin_out = b.sheet_pin_shaped(div, "OUT", SheetSide::Right, 15.24, LabelFlagShape::Output);

let c = b.sheet_body(div);                 // author the child's own .kicad_sch
c.hier_label(at(50.8, 30.48), "IN", LabelFlagShape::Input);
```

`sheet_again(handle, …)` places the same child screen a second time — one
file, one set of symbols, several `(sheet …)` items.

Nothing about the hierarchical file format has to be book-kept by hand:
instance paths (`/<root uuid>/<sheet item uuid>`), the sheet item's own
`(instances)` block with its page number, and the root-only
`(sheet_instances …)` are all derived at save time. Annotation is per instance
path, so each placement of a repeated sheet gets its own reference designators
and the flattened design stays unique. A sheet pin without a matching
`hier_label` (silent connectivity loss, and the hardest hierarchy bug to see)
fails the save loudly. `tests/hierarchy.rs` pins the structure against the
KiCad C++ and `demos/complex_hierarchy`.

Three smaller examples live beside it:

```
# a fully wire-routed sheet, no labels anywhere
cargo run -p trailcam-gen --bin wire_demo -- /tmp/wire
kicad-cli-rs sch export netlist /tmp/wire/wire_demo.kicad_sch -o /tmp/wire/wire_demo.net

# the visual check for rotated / mirrored parts and field placement
cargo run -p trailcam-gen --bin orient_demo -- /tmp/orient
kicad-cli-rs sch export svg --output /tmp/orient /tmp/orient/orient_demo.kicad_sch

# a two-sheet hierarchy: root + child, sheet pins, hierarchical labels
cargo run -p trailcam-gen --bin hier_demo -- /tmp/hier
kicad-cli-rs sch export svg --output /tmp/hier/svg/ /tmp/hier/hier.kicad_sch
```

## Verification

The generated netlist connects **exactly** as designed (verified through our
own master-faithful stack, which holds 48/48 `sch export netlist` parity vs the
real kicad-cli 9.0.2 oracle on the readable corpus). The file round-trips
through our parser and renders to SVG.

Notes / honest caveats:

* Our writer emits KiCad **master** format (v20260512 / gen 10.99); the
  installed 9.0.2 oracle predates that and refuses to load it, so the oracle
  could not be used as an *independent* check here — our own stack was the
  verifier. This is the same version gap documented across the port.
* **ERC `lib_symbol_issues` noise is avoidable — this README used to say it was
  not.** The claim that the ~100 *"The current configuration does not include
  the symbol library …"* warnings are unavoidable was wrong. `sch erc` honours
  a **project-local `sym-lib-table` next to the schematic** (and expands
  `${KIPRJMOD}` in its URIs), so `Builder::save` now emits one, together with a
  `.kicad_sym` export of the synthetic `trailcam` / `power` symbols — before
  that those two nicknames could never resolve, because nothing on disk backed
  them. Measured on this design:

  | run | violations | of which `lib_symbol_issues` |
  |-----|-----------|------------------------------|
  | without the `sym-lib-table` | 106 (3 errors, 103 warnings) | 98 |
  | with it (what `save` writes) | 8 (3 errors, 5 warnings) | 0 |

  The 8 remaining findings are real and were invisible before: three
  unconnected ESP32 GPIOs, two single-pin UART breakout labels
  (`isolated_pin_label`) and three `no_connect_connected` pins.
  A second, blunter lever if you want the class gone regardless: a sibling
  `<name>.kicad_pro` containing
  `{"erc":{"rule_severities":{"lib_symbol_issues":"ignore"}}}` is honoured too.
* Global labels are **not** coincident with their pins any more: `glabel`
  draws a 2.54 mm wire stub outward from the pin (away from the body) and puts
  the label on its far end, so the label text clears the pin text. The stub
  direction comes from the pin's position relative to the body **after** the
  placement transform, so it is correct on rotated and mirrored parts too.
* Field text is placed from the library's own offsets (mapped through the
  placement transform) or, when the library gives none, just clear of the
  body-and-pins bounding box. It knows nothing about *neighbouring* symbols, so
  two parts placed 3 mm apart can still overprint each other's text — that
  needs a real autoplacer plus a text-extent query, neither of which exists
  yet.
