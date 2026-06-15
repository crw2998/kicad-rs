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
  block carrying the reference on the root sheet path;
* pin connection points via the symbol transform
  (`pos + transform·lib_pin.position`, matching `symbol_pin_position`);
* power symbols and PWR_FLAGs, grid-snapping to KiCad's 1.27 mm grid, and
  automatic unique-reference de-duplication across independently-authored blocks.

Connectivity is by *coincidence*: a net is a set of global labels (same name)
or a power symbol placed exactly on each pin's connection point — no wire
routing geometry needed. The four blocks (`power/esp32/camera/sdcard.rs`) were
authored independently and connect only through shared net names
(`BLOCK-AUTHOR-GUIDE.md`).

## Run

```
cargo run -p trailcam-gen           # writes scratch/out/trailcam.kicad_sch
kicad-cli-rs sch export netlist trailcam.kicad_sch -o trailcam.net
kicad-cli-rs sch erc    trailcam.kicad_sch -o trailcam.erc.rpt
kicad-cli-rs sch export svg --output . trailcam.kicad_sch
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
* ERC reports **0 errors**. The ~100 remaining warnings are all *"symbol
  library not in configuration"* — the symbols are synthetic and self-contained
  (everything is in the embedded `(lib_symbols)` cache; no `sym-lib-table` is
  registered) — plus two intentional single-pin UART programming-breakout
  labels. (The +5V rail, fed through the inductor, is driven by an explicit
  `PWR_FLAG`.)
* Global labels are placed coincident with pins, so label text overlaps pin
  text in the render. A short wire stub per label would separate them; it does
  not affect the netlist.
