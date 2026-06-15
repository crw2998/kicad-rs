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

// ---- defining a library symbol ----
// pins are in LOCAL symbol coords (mm), origin at the symbol's placement point.
Pin::new(num: &str, name: &str, x: f64, y: f64, dir: Dir, typ: Et) -> Pin
//   dir: Dir::L | Dir::R | Dir::U | Dir::D   (direction the pin stub points, away from body)
//   typ: Et::Input | Output | Bidi | Passive | PowerIn | PowerOut | Tristate
//        | OpenCollector | Unspecified | Nc  ...
rect(x1,y1,x2,y2) -> LibSymbolDrawing   // body outline (local mm)
seg(x1,y1,x2,y2)  -> LibSymbolDrawing   // a line (local mm)

b.define(name: &str, default_value: &str, prefix: &str, pins: &[Pin], body: Vec<LibSymbolDrawing>)
//   prefix is the reference letter(s): "U", "J", "C", "R", "L", "D", "SW", ...

// ---- placing a part (returns a handle that resolves pin -> absolute point) ----
let u = b.place(name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym;
let p: Vector2I = u.pin("13");   // absolute connection point of pin "13"

// ---- connecting ----
b.power(kind: &str, at_point: Vector2I)   // place a power symbol on a pin: "+12V" "+5V" "+3V3" "GND"
b.net(name: &str, pts: &[Vector2I])       // join all pts onto ONE global net (global labels)
b.glabel(p: Vector2I, name: &str)         // single global label at p
b.wire(a: Vector2I, b: Vector2I)          // optional: cosmetic wire (NOT needed for connectivity)
b.junction(p: Vector2I)                   // optional cosmetic
b.no_connect(p: Vector2I)                 // mark an intentionally unconnected pin
b.text(p: Vector2I, s: &str)              // notes text
```

### How connectivity works (important)
A net is formed by *coincidence*. Two methods, both fully validated:
1. **Power rails**: `b.power("+3V3", u.pin("2"))` ties pin 2 to the global +3V3
   rail. Use for "+12V", "+5V", "+3V3", "GND".
2. **Named signal nets**: `b.net("CAM_PCLK", &[u.pin("22")])` puts pin 22 on net
   CAM_PCLK. Any pin in ANY block placed on the same-named net is connected.
   You do NOT need wires — placing a `b.net(name, &[pin])` at each end is enough.

So to connect your chip's pin to the rest of the design, call `b.net("<CONTRACT
NAME>", &[u.pin("<n>")])` (for a signal) or `b.power("<rail>", u.pin("<n>"))`
(for a power/ground pin). Decoupling caps: place a "C", then
`b.power("+3V3", c.pin("1")); b.power("GND", c.pin("2"));`.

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
