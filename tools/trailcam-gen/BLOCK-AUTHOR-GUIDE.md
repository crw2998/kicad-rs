# Block author guide — trailcam-gen

You are writing ONE Rust module that builds one hardware block of a 12 V trail
camera schematic by driving the `Builder` helper. The four blocks connect to
each other ONLY through shared **net names** (below). Get the names exactly
right and the blocks wire together automatically.

## Your deliverable

A single file `src/<block>.rs` exposing exactly:

```rust
use crate::builder::*;
use kicad_sch::ElectricalPinType as Et;

pub fn build(b: &mut Builder) {
    // define your block-specific parts, then place + connect them
}
```

Do **not** edit any other file. Do **not** define the common passives (R, C, L,
D, LED, SW_PUSH) — they already exist (see "Common parts"). Give every
block-specific library symbol a UNIQUE name (e.g. "ESP32-WROOM-32", "OV2640",
"MP1584EN", "AMS1117-3.3", "uSD_Socket", connectors like "Conn_01x02").

## Builder API (the ONLY API you use)

```rust
// ---- units ----
mm(v: f64) -> i32            // mm -> internal units
at(x: f64, y: f64) -> Vector2I   // mm point -> IU point  (kicad_math::vector2d::Vector2I)
//   NOTE: at() SNAPS to the 1.27 mm grid — including for text.

// ---- defining a library symbol ----
// pins are in LOCAL symbol coords (mm), origin at the symbol's placement point,
// +X right and +Y DOWN (screen coords — see "Coordinates" below).
Pin::new(num: &str, name: &str, x: f64, y: f64, side: Side, typ: Et) -> Pin
//   side: Side::Left | Side::Right | Side::Top | Side::Bottom
//         = which FACE OF THE BODY the pin sits on (see "Pin sides" below)
//   typ: Et::Input | Output | Bidi | Passive | PowerIn | PowerOut | Tristate
//        | OpenCollector | Unspecified | Nc  ...
Pin::new_oriented(num, name, x, y, o: PinOrientation, typ)  // raw KiCad escape hatch
rect(x1,y1,x2,y2) -> LibSymbolDrawing   // body outline (local mm)
seg(x1,y1,x2,y2)  -> LibSymbolDrawing   // a line (local mm)
poly(&[(x,y), …])  -> LibSymbolDrawing  // an open polyline (local mm)

b.define(name: &str, default_value: &str, prefix: &str, pins: &[Pin], body: Vec<LibSymbolDrawing>)
//   prefix is the reference letter(s): "U", "J", "C", "R", "L", "D", "SW", ...

// ---- placing a part (returns a handle that resolves pin -> absolute point) ----
let u = b.place(name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym;
let p: Vector2I = u.pin("13");   // absolute connection point of pin "13"

// ---- placing a ROTATED / MIRRORED part ----
let r = b.place_rot("R", "R1", "10k", "R_0402", x, y, Rot::R90, Mirror::None);
let d = b.place_real_rot("Device:D", "D1", "1N4148", "", x, y, Rot::R90, Mirror::None);
// …or the full form, which also positions the Reference/Value text:
let c = b.place_with(
    Place::real("Device:C", "C1", "100nF", "C_0402", x, y)
        .rot(Rot::R270)
        .mirror(Mirror::Y)
        .ref_at(-7.0, 0.0)      // sheet-frame mm offsets from the origin
        .value_at(7.0, 0.0),
);
// `Sym` answers everything about the placed part:
u.pin("13"); u.pin_by_name("VCC"); u.pins_by_name("GND"); u.pin_list();
u.pos(); u.transform(); u.local_pins(); u.map(local_point);
u.reference();   // the FINAL refdes — `place*` renumbers on collision

// ---- connecting ----
b.power(kind: &str, at_point: Vector2I)   // place a power symbol on a pin: "+12V" "+5V" "+3V3" "GND"
b.net(name: &str, pts: &[Vector2I])       // join all pts onto ONE global net (global labels)
b.glabel(p: Vector2I, name: &str)         // single global label at p
b.wire(a: Vector2I, b: Vector2I)          // a real wire — CONNECTS a to b
b.wires(pts: &[Vector2I])                 // a multi-segment run (L- or Z-route)
b.tee(p: Vector2I)                        // branch point: splits the wires through p + adds the dot
b.junction(p: Vector2I)                   // just the dot (prefer `tee` at a branch)
b.no_connect(p: Vector2I)                 // mark an intentionally unconnected pin
b.text(p: Vector2I, s: &str)              // notes text

// ---- placing by PIN, not by origin (use this for wire-first authoring) ----
let r = b.place_pin_at(Place::real("Device:R","R1","10k","",0.0,0.0).rot(Rot::R180),
                       "1", at(100.0, 60.0));   // pin "1" lands EXACTLY there
//   `pin` matches pin NUMBERS first, then pin NAMES. The `(x,y)` in the Place
//   is ignored. Works at every Rot/Mirror — no more hard-coding the 3.81 mm
//   Device:R pin offset.
r.bbox();        // (top-left, bottom-right) on the sheet: body AND pins
r.body_bbox();   // …body graphics only

// ---- routing helpers ----
b.route_hv(a, z) -> Vector2I   // L-route, horizontal leg first; returns the corner
b.route_vh(a, z) -> Vector2I   // L-route, vertical leg first
b.route_z_h(a, z, x)           // Z-route, dog-leg on the vertical line x
b.route_z_v(a, z, y)           // Z-route, dog-leg on the horizontal line y
b.fan(&pins, &rows, x_out) -> Vec<Vector2I>
//   Order-preserving, non-crossing fan from a pin column to arbitrary rows,
//   each route in its own 2.54 mm lane, all ending at x_out. Asserts that the
//   pins and the rows are monotone the same way (that IS "order preserving").

// ---- measuring text (so you never have to estimate it) ----
text_width_mm(s: &str, size_mm: f64) -> f64     // real stroke-font width
text_height_mm(s: &str, size_mm: f64) -> f64
DEFAULT_TEXT_MM                                  // 1.27 mm, what every field uses

// ---- checking the sheet WITHOUT rendering it ----
let report = b.lint();                 // see "Linting" below
report.assert_clean();                 // or count(LintKind::…) in a test

// ---- writing ----
b.cleanup_now() -> Vec<String>          // run the schematic cleanup early (see below)
b.set_cleanup(false)                    // opt out of it at write time
b.load_fp_lib("Resistor_SMD", "/usr/share/kicad/footprints/Resistor_SMD.pretty");
//   …so `save()` can emit an fp-lib-table row and ERC's footprint_link_issues
//   stays quiet. `b.footprint_libs_unresolved(dir)` lists what it cannot place.
```

### Coordinates (read once, save an hour)

* **Sheet and local symbol coordinates are screen coordinates: +X right, +Y
  DOWN.** A pin above the body has a NEGATIVE local `y`.
* `.kicad_sym` *files* are Y-UP. The reader flips Y when it loads a library, so
  a real symbol's pins and field offsets arrive in this Y-down frame and you
  never deal with the file convention. (If you compare a `Pin::new` y against a
  number you read out of a `.kicad_sym`, negate it.)
* `Rot` turns the symbol **counter-clockwise as you look at the sheet**
  (= the `SYM_ORIENT_*` matrices; with Y down that is CCW on screen):

  | rot  | local (1,0) becomes | local (0,1) becomes |
  |------|---------------------|---------------------|
  | R0   | (1,0) right         | (0,1) down          |
  | R90  | (0,-1) **up**       | (1,0) right         |
  | R180 | (-1,0) left         | (0,-1) up           |
  | R270 | (0,1) down          | (-1,0) left         |

  Worked example: `Device:D` is drawn horizontally with the cathode (pin 2) at
  local +X, so **R90 puts the cathode on top** and R270 puts it at the bottom.
  `Mirror` is applied *after* the rotation; `Mirror::Y` flips left↔right.
* Everything a `Sym` returns is already transformed, and the label/power
  helpers (`glabel`, `power`, `pwr_flag`) stub outward from the *transformed*
  pin — so they work on rotated parts.

### Pin sides (this one bit two independent authors)

`Side` names the face of the **body** the pin sits on, i.e. the stub points
away from the body in that direction. KiCad's own `PinOrientation` names the
opposite thing — the direction the pin line is *drawn from its connection
point* — so the two are inverses:

| pin sits on … | `Side`         | KiCad `PinOrientation` |
|---------------|----------------|------------------------|
| left face     | `Side::Left`   | `Right`                |
| right face    | `Side::Right`  | `Left`                 |
| top face      | `Side::Top`    | `Down`                 |
| bottom face   | `Side::Bottom` | `Up`                   |

Getting it backwards only affects the RENDER — connectivity is resolved at the
pin's connection point, which the side does not move — so it is easy to ship:
the pin line and its name get drawn on the far side of the connection point,
i.e. across the body. Earlier
versions of this guide documented the enum (then called `Dir`) as "the
direction the pin stub points", which did **not** match `Dir`'s actual mapping;
`Dir` is deprecated and its mapping is unchanged, `Side` is the one to use.

### Reference / Value text

You usually do not have to think about this:

1. a real library symbol's own field offsets are used, mapped through the
   placement transform (what eeschema does when you drop a symbol), keeping the
   library's text angle and justification;
2. a symbol that gives no offset for a field (every `b.define`d part, and
   `Device:R`'s Value) gets it placed just clear of the body-and-pins bounding
   box — Reference above, Value below, horizontal and centred — flipping to the
   other side if that is where the other field already is;
3. **except** for a 2-pin part whose pins are TOP and BOTTOM after the
   transform (a vertical `Device:R` in a series run — the commonest part on any
   schematic). Its wire runs straight down through the origin, so "below" is
   the wire. Those go **beside** the body instead, stacked with whichever field
   already sits beside it. Before this, every capacitor and every vertical
   resistor in the trail-camera design had BOTH its Reference and its Value
   printed on its own wire: `lint()` counted 20 `text_over_wire` hits, now 5.
4. `.ref_at(dx,dy)` / `.value_at(dx,dy)` override, in **sheet** mm from the
   symbol origin (what you see when you look at the render), centred and
   horizontal whatever the rotation.
5. `.ref_at_anchored(dx,dy,Anchor::Left)` / `.value_at_anchored(…)` put the
   text's **left edge** (or right edge) on the offset instead of its centre, so
   a stack of fields shares a margin whatever the strings are. Use
   `text_width_mm()` if you need the number yourself.
6. `.fields_beside(Side::Right)` is the one-call form of the commonest override
   there is: Reference over Value, clear of the body-and-pins bbox on that
   side, left-aligned to a shared margin.

`Anchor::Left`/`Right` are **emulated**: the stored justification stays
`Center`/`Center` (the only orientation-independent one — see below) and the
position is shifted by half the measured text width. So they cannot flip under
a mirror, unlike a stored `Right` justification.

Two rendering rules worth knowing if you poke fields by hand:

* a field's stored angle is swapped horizontal↔vertical when the symbol
  transform has `y1 != 0` (R90 / R270), so a field must be **stored with angle
  90 to RENDER horizontally on a 90°-rotated symbol** (`horizontal_angle()`
  computes this);
* a symbol field is plotted centred on its bounding box, and that box is built
  in the unrotated frame and then transformed — so a non-`Center` horizontal
  justification flips side under `Mirror::Y`/R180 (a `Right`-aligned field
  renders left-aligned). `Center`/`Center` is the only orientation-independent
  choice, which is what options 2 and 3 above use.

### How connectivity works (important)

There are **two** styles and both are fully supported by the connectivity
engine (`kicad-sch-conn`, a port of KiCad's `CONNECTION_GRAPH`). They mix
freely on one sheet.

**(a) Wires** — the normal KiCad idiom, and what every KiCad demo sheet uses.
`b.wire(a, b)` emits a real wire (`SchLine` on `SchLayerId::Wire`) and it
**connects**; `b.junction(p)` emits a real junction. See "Routing with wires"
below for the one rule you must know, and `src/bin/wire_demo.rs` for a complete
label-free example.

**(b) Coincidence** — connect by *placing* a global label or a power symbol on
a pin's connection point, with no wire between them. This is what the four
trail-camera blocks use, because they are authored independently and meet only
through shared net names:

1. **Power rails**: `b.power("+3V3", u.pin("2"))` ties pin 2 to the global +3V3
   rail. Use for "+12V", "+5V", "+3V3", "GND".
2. **Named signal nets**: `b.net("CAM_PCLK", &[u.pin("22")])` puts pin 22 on net
   CAM_PCLK. Any pin in ANY block placed on the same-named net is connected.
   A label-connected net needs no wire between the two ends — the shared name is
   the connection.

So to connect your chip's pin to the rest of THIS design, call
`b.net("<CONTRACT NAME>", &[u.pin("<n>")])` (for a signal) or
`b.power("<rail>", u.pin("<n>"))` (for a power/ground pin). Decoupling caps:
place a "C", then `b.power("+3V3", c.pin("1")); b.power("GND", c.pin("2"));`.
Within one block, wiring adjacent parts together with `b.wire` reads better
than giving every short hop a global name — prefer it for local nets.

### Routing with wires

**Use `b.tee(p)` at every branch point and you can skip the rest of this
section.** It is the one call that is safe in every KiCad version:

```rust
let t = at(50.0, 40.0);            // the branch point
b.wires(&[r1.pin("2"), t, at(60.0, 40.0)]);   // the trunk, as a run
b.wire(t, c1.pin("1"));            // the branch arriving at t
b.tee(t);                          // splits the trunk at t + adds the dot
```

The rules underneath, because a generator that gets them half right fails
silently:

* **A wire END landing in the MIDDLE of another wire, with no junction, does
  NOT connect** — in any KiCad, and here. The netlist just comes out with two
  nets where you wanted one, and nothing warns you.
* **Three or more coincident endpoints connect, with or without a junction.**
  The junction dot is a *visual* marker there: it is required to disambiguate a
  four-way crossing (crossing wires that do not connect vs. that do), and a
  reader expects to see one at a tee. Add it; it costs one call.
* **A junction at a wire's MIDPOINT connects the wire to what meets it there —
  but only from KiCad 2026-03 onwards.** `CONNECTION_GRAPH::updateItemConnectivity`
  gained that rule in commit `6b8479c9`, "Fix pin connectivity when junction is
  at wire midpoint" (upstream issue 23143). This port targets master and
  implements it, so an unsplit trunk with a junction at the tee **connects
  here**. Every KiCad **9.0.x predates the fix and reads the same file as two
  nets** — upstream classifies that older behaviour as the bug, but it is what
  a 9.0.x user will see.

  So this one geometry — junction, trunk *not* split — is **version-dependent**:
  one net here and in modern KiCad, two nets in 9.0.x, silently, in the netlist
  and therefore on the board. **Split the trunk and the ambiguity disappears**,
  which is exactly what `b.tee(p)` does for you. The interactive wire tool
  always splits, which is why no GUI-authored file carries the ambiguous form
  (0 of 350 corpus schematics) — only a programmatic author can create it.

All of these are pinned by `tests/wires.rs`, which runs the real connection
graph over Builder output.

**You get a safety net for all of it.** `finish()` / `save()` run a schematic
cleanup pass first (`b.set_cleanup(false)` opts out; `b.cleanup_now()` runs it
early so you can look at the result):

* every wire is **split at every junction and at every point that needs one**,
  so `tee(p)` no longer has to be called after the wires through `p` — call it
  whenever you like, or not at all;
* exact **duplicate wires are removed** and partial collinear overlaps are
  **warned** about on stderr. Both were previously silent, and both were present
  in the shipped trail-camera design.

"Needs a junction" is `JUNCTION_HELPERS::AnalyzePoint`'s own rule — three or more
wire exit angles at the point, with collinear wires merged first — so a plain
L-corner and a straight continuation get nothing, while a branch END landing
mid-trunk gets a dot and a split. That is what eeschema's wire tool does for a
human the instant the mouse is released, so the pass is catching up with the
interactive editor rather than inventing a rule. `tests/cleanup_netdiff.rs`
checks that it does not move the trail-camera netlist by a single node.

### Linting (stop rendering to find collisions)

`b.lint()` answers the questions that used to need a render — two generator
agents logged "≈25 render-look cycles this round" — as **structured findings you
can assert on**, bounded to 20 per kind / 100 total:

```rust
let report = b.lint();
assert_eq!(report.count(LintKind::SymbolGraphicOnForeignWire), 0, "{report}");
report.assert_clean();          // or just print it
```

The kinds:

| kind | what it means |
|------|---------------|
| `UnconnectedWireEnd` | a wire end touching nothing — ERC's `unconnected_wire_endpoint`, one write-and-ERC round trip earlier |
| `TextOverWire` / `TextOverSymbol` | a visible field or notes text crossing a wire / another symbol's body, measured with the real stroke font |
| `SymbolGraphicOnForeignWire` | **the one that is a correctness trap**: a symbol's drawn graphic touching a wire that is not on its net. The netlist is right and the drawing lies — a reviewer reads it as connected. It found a `+12V` arrow tip resting on a `GND` stub in this repo's own trail-camera design |
| `WireThroughSymbolBody` | a wire crossing a body it does not connect to |
| `SymbolBodiesOverlap` | "a GND symbol landing on a +3V3 symbol" |
| `OverlappingCollinearWires` | a duplicated or unsplit trunk |

`lint()` covers ONE screen; in a hierarchy call it on each `sheet_body()`
builder too. The net question it asks (`same net?`) is answered by a local,
deliberately over-connecting geometric union-find, not by the connection graph —
so it may miss a case, but it will not cry wolf on a correct sheet.

### ERC hygiene
- A power/ground rail needs at least one **driver**: give the SOURCE pin
  (regulator OUTPUT, the input-connector supply pin) type `Et::PowerOut`. Chip
  supply pins that CONSUME power are `Et::PowerIn`.
- Mark truly-unused pins with `b.no_connect(pin)`.

## Common parts (already defined — just `place` them)

| name      | pins (num → role)            | type    |
|-----------|------------------------------|---------|
| "R"       | "1" left, "2" right          | Passive |
| "C"       | "1" top, "2" bottom          | Passive |
| "L"       | "1" left, "2" right          | Passive |
| "D"       | "1" anode, "2" cathode       | Passive |
| "LED"     | "1" anode, "2" cathode       | Passive |
| "SW_PUSH" | "1" left, "2" right          | Passive |

Example: `let c1 = b.place("C","C1","100nF","C_0402", 40.0, 60.0);`

## NET CONTRACT (exact strings — do not vary)

Power rails (use `b.power`):  `+12V`  `+5V`  `+3V3`  `GND`

Signal nets (use `b.net` / `b.glabel`):

| Net        | meaning                       | ESP32 GPIO |
|------------|-------------------------------|------------|
| CAM_XCLK   | master clock TO camera        | IO0        |
| CAM_PCLK   | pixel clock FROM camera       | IO22       |
| CAM_VSYNC  | vsync FROM camera             | IO25       |
| CAM_HREF   | href FROM camera              | IO23       |
| CAM_SDA    | SCCB data (I²C)               | IO26       |
| CAM_SCL    | SCCB clock (I²C)              | IO27       |
| CAM_PWDN   | power-down TO camera          | IO32       |
| CAM_D0     | DVP data 0                    | IO5        |
| CAM_D1     | DVP data 1                    | IO18       |
| CAM_D2     | DVP data 2                    | IO19       |
| CAM_D3     | DVP data 3                    | IO21       |
| CAM_D4     | DVP data 4                    | IO36 (SVP) |
| CAM_D5     | DVP data 5                    | IO39 (SVN) |
| CAM_D6     | DVP data 6                    | IO34       |
| CAM_D7     | DVP data 7                    | IO35       |
| SD_CLK     | SD clock                      | IO14       |
| SD_CMD     | SD command                    | IO15       |
| SD_D0      | SD data 0                     | IO2        |
| SD_D1      | SD data 1                     | IO4        |
| SD_D2      | SD data 2                     | IO12       |
| SD_D3      | SD data 3                     | IO13       |

(The camera's RESET pin: tie to `+3V3` locally in the camera block — not in the
contract. SCCB pull-ups live in the camera block.)

## Layout regions (mm) — keep your parts inside yours so the render is readable

The sheet is A3 landscape (~420 × 297 mm). Place parts roughly within:

| block   | x range   | y range   |
|---------|-----------|-----------|
| power   | 25 – 120  | 30 – 120  |
| esp32   | 150 – 230 | 30 – 160  |
| camera  | 260 – 350 | 30 – 110  |
| sdcard  | 260 – 350 | 130 – 210 |

Spread parts out (≥ 12 mm between symbol origins). Connectivity is by net name,
so exact placement only affects readability, not correctness.

## Rules
- Output ONLY your one module file. Do not edit builder.rs, common.rs, main.rs,
  or another block's file.
- Do NOT spawn subagents.
- Use the common passives; do not redefine them.
- Make a real, sensible circuit (decoupling caps, pull-ups, reset/boot strapping
  as appropriate for your part). Use real JLCPCB-orderable parts.
- Your final reply is data for the orchestrator: report the parts you placed,
  every net name you connected to, and any pins you left as no-connect.
