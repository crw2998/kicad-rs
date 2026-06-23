# Routed trail-camera board (JLCPCB) — COMPLETE, 2-layer

65×65 mm, 2-layer. **All 100 signal connections routed; GND on a full-board pour both
layers.** Verified: **0 inter-net conflicts · 0 DRC errors (`--fab jlcpcb`) · netcheck
pad-for-pad OK** (44 nets / 145 pads) · 1146 mm track · 49 vias.
(`status` reads 95/101 — the 6 are GND pads tied through the pour, which the ratsnest
metric doesn't count; DRC confirms zero floating pads.)

This closed on 2 layers once the ESP32 camera GPIOs were **order-matched** to the OV2640
FFC connector's pad order (the bus was crossing itself before). Real OV2640 24-pin DVP
pinout; synchronous-buck power (12V→5V→3.3V).

## View it
0. **Full KiCad 10 project:** unzip `trailcam_kicad_project.zip`, open `trailcam.kicad_pro`
   in **KiCad 10** (the harness writes KiCad-10-dev format; stable 9.0.2 won't open it).
   Includes PCB + schematic + 13 part 3D models (project-relative paths, 3D view works).
1. **Gerbers:** `trailcam_gerbers.zip` → JLCPCB's online viewer or KiCad GerbView (any version).
2. **Static:** `board.pdf` / `board.svg` / `FINAL_verified.png`.

## Files
- `trailcam_kicad_project.zip` — self-contained KiCad 10 project (PCB+sch+pro+3D).
- `trailcam_gerbers.zip` — RS-274X gerbers + Excellon drill (fab + view).
- `board.pdf` / `board.svg` / `FINAL_verified.png` — portable renders.
- `trailcam_routed.kicad_pcb` / `.kicad_pro` — editable board (KiCad 10-dev).
- Schematic: `../trailcam_jlc.kicad_sch`.
