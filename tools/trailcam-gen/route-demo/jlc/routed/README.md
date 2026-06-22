# Routed trail-camera board (JLCPCB version) — how to view

The 65×65 mm, 2-layer JLCPCB trail-camera board, routed: **91/98 connections, 0 DRC
errors (`--fab jlcpcb`), 0 inter-net conflicts, netcheck pad-for-pad OK, GND plane
on both layers, 47 vias.** (7 connections remain — a documented 2-layer density limit
at the FFC camera connector's mid-row pins; see the session notes.)

## View it (easiest first)

0. **Full KiCad 10 project (self-contained):** **`trailcam_kicad_project.zip`** — unzip and
   open `trailcam.kicad_pro` (or the `.kicad_pcb`) in **KiCad 10**. Includes the PCB, the
   schematic, and the 13 part 3D models (paths rewritten project-relative, so the 3D viewer
   works). NOTE: written in KiCad 10-dev format — needs **KiCad 10** (stable 9.0.2 won't open it).

1. **JLCPCB's free online gerber viewer** — drag **`trailcam_gerbers.zip`** onto
   <https://www.jlcpcb.com> (the PCB-order/upload page renders the exact board), or any
   online gerber viewer. This is the as-fabricated view, no software install.
2. **`board.pdf`** / **`board.svg`** / **`final91.png`** — static views, open in any
   PDF viewer / browser / image viewer. (PDF & SVG show F.Cu + B.Cu + Edge.Cuts + silk;
   the PNG shows both copper layers with reference designators.)
3. **KiCad GerbView** (ships with any KiCad version): GerbView → File → Open Gerber
   Plot File(s) → select the files inside `trailcam_gerbers.zip`. Then Open Excellon
   Drill File for `trailcam.drl`.

## The editable KiCad board
`trailcam_routed.kicad_pcb` (+ `.kicad_pro`) is the board, BUT it is written in
**KiCad 10-dev format** (`generator_version "10.99"`) by the pcbr harness — **stable
KiCad 9.0.2 will NOT open it** (only a KiCad 10 nightly will). For a stable-KiCad
workflow, use the gerbers above, or re-export from the harness.

## Files
- `trailcam_gerbers.zip` — full RS-274X gerber set + Excellon drill (`.drl`). **For fab + viewing.**
- `board.pdf`, `board.svg`, `final91.png` — portable renders.
- `trailcam_routed.kicad_pcb` / `.kicad_pro` — editable board (KiCad 10-dev only).
- The schematic is the sibling `../trailcam_jlc.kicad_sch`.
