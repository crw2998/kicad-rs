# gui-parity reference-capture rig (M0)

Captures deterministic screenshots of the **real pcbnew 9.0.2 canvas** under Xvfb.
The cropped canvas PNGs are the golden references the kicad-rs renderer
(`kicad-gal`/`kicad-view`/`kicad-pcb-painter`, gui-plan.md §1) is image-diffed against.

There is no headless path that renders the true canvas (kicad-cli uses the PLOTTER
pipeline), so the oracle is the actual GUI: `Xvfb` + `pcbnew` + `import`, with the
board-canvas rectangle cropped out.

## Quick start

```sh
# one capture
python3 capture.py --board /usr/share/kicad/demos/interf_u/interf_u.kicad_pcb \
    --scenario scenarios/smoke/gl-aa0-fit.json --out refs/smoke

# a whole family (sequential, resumable -- skips existing refs)
python3 run-set.py --scenarios scenarios/smoke    --out refs/smoke
python3 run-set.py --scenarios scenarios/m1-basic --out refs/m1-basic

# determinism check: re-capture 25 evenly-spaced smoke pairs cold, compare hashes
# (--det-report emits the hash table; DETERMINISM.md = that table + a hand-written preamble)
python3 run-set.py --scenarios scenarios/smoke --out tmp/det-check --sample 25 \
    --verify-against refs/smoke --det-report tmp/det-table.md
```

Output layout: `<out>/<scenario-name>/<board-name>.png` + `.json` manifest
(kicad/xvfb/cairo/mesa/wx/imagemagick dpkg versions, config-template tree hash,
scenario hash, crop rect, settle iterations, png sha256).

## Capture protocol (what capture.py does)

1. **Pristine config**: `config-template/9.0/` is copied to a temp dir and pointed at
   via `KICAD_CONFIG_HOME` (verified against KiCad source `common/paths.cpp:652`:
   the env dir replaces `~/.config/kicad`, `9.0/` is appended). pcbnew rewrites its
   config on exit, so a fresh copy is used per capture and the user config is never
   touched. Scenario deltas are deep-merged into `kicad_common.json` / `pcbnew.json`.
2. **Temp project**: board + `.kicad_pro` sibling are copied to a temp dir; the
   scenario's `.kicad_prl` is generated from `config-template/prl-template.json`
   (a prl written by real pcbnew 9.0.2, so the schema is exact) + scenario deltas.
3. **Xvfb** at `1600x1200x24` on `:99`; pcbnew launched with the temp env.
4. **Load detection**: poll until the window title equals `"<name> — PCB Editor"`
   (em-dash). The title flips only after the board finishes loading; waiting on the
   frame alone races the load. Then assert **no other window exists** (load-warning
   dialogs would be burned into the screenshot -- fail loudly instead).
5. **Window geometry assert**: frame must be exactly 1600x1200 at 0,0 (template's
   `pcbnew.json` `window.{size_x,size_y,pos_x,pos_y}` -- verified those keys control
   the frame under Xvfb/no-WM).
6. **Hotkeys** (default `["Home"]` = zoom-to-fit): the pointer is first parked on the
   canvas center (`canvas_key_point`) because with no WM the X focus is pointer-based;
   XTEST keys sent while the pointer is over another widget are swallowed (validated:
   F2 zoom-out changes the canvas only with the pointer on it).
7. **Mouse park** outside the canvas (status-bar corner, `mouse_park`) so no hover
   state or crosshair contaminates the canvas.
8. **Settle-by-hash**: screenshot the root window repeatedly until N consecutive
   grabs (default 2, sentinel uses 3) are byte-identical -- robust paint-settle
   detection, no fixed sleeps.
9. **Sentinel probes**: 4 chrome pixels just outside the canvas (one per side,
   `rig-config.json probes`) must match their calibrated colors; a mismatch means the
   widget layout shifted and the whole refs set is invalid -> abort loudly.
10. **Crop** the canvas rect (`rig-config.json crop`, currently `35,98 1286x1045`)
    with `convert -crop ... +repage -strip png24:` (strip => no timestamps => the
    cropped PNG is byte-stable). Full-window PNGs are temp files and deleted.

Resource rules honored: at most one Xvfb+pcbnew pair (`--steal` kills strays first;
without it a busy display aborts), capture blocks until `MemAvailable >= --min-mem`
(default 1000 MB), all temp state under `tmp/` and removed per capture.

## Scenario JSON schema

```jsonc
{
  "name": "gl-aa0-fit",          // output dir name; defaults to the file stem
  "description": "...",
  "pcbnew":       { ... },       // deep-merged into template pcbnew.json
                                 //   graphics.canvas_type: 1=OpenGL(llvmpipe) 2=Cairo
                                 //   pcb_display.*: net_names_mode 0..3, pad_numbers,
                                 //   ratsnest_global, show_page_borders, *_fill, ...
                                 //   window.grid.{show,style}: style 0=dots 1=lines 2=cross
  "kicad_common": { ... },       // deep-merged into template kicad_common.json
                                 //   graphics.opengl_antialiasing_mode: 0 none/1 SMAA/2 supersample
                                 //   graphics.cairo_antialiasing_mode:  0 none/1 fast/2 good
  "theme": {"file": "themes/x.json"},  // color theme: copied into colors/ and selected;
                                 // "_builtin_classic" / "_builtin_default" select builtins
  "prl": {"board": {             // deep-merged into prl-template.json
      "visible_layers": "00000000_00000000_00000000_00000001",  // LSET::FmtHex, MSB-first;
                                 // F.Cu=bit0, B.Cu=bit2 (all: ffffffff_x4)
      "active_layer": 0,         // PCB_LAYER_ID (F.Cu=0, B.Cu=2)
      "zone_display_mode": 0,    // 0 filled / 1 outline / ...
      "high_contrast_mode": 0
  }},
  "visible_items_remove": ["ratsnest", "drawing_sheet", "grid"],  // GAL item names as
  "visible_items_add": [],       // serialized by 9.0.2 in the prl (see prl-template.json)
  "hotkeys": ["Home"],           // sent via XTEST with pointer on canvas; default ["Home"]
  "settle_stable": 2,            // consecutive identical screenshots required
  "timeout_s": 180               // hard cap for the whole capture
}
```

`scenarios/smoke/` (20): `{gl,ca} x {aa0,aa2} x {fit, fcu, bcu, cls, grid}`.
`scenarios/m1-basic/` (24): `{gl,ca} x {aa0,aa2} x {fit,fcu,bcu} x {def,cls}` with
not-yet-ported features hidden (drawing sheet, ratsnest, net names, pad numbers off;
grid on, dots). `aa2` = GL "High Quality" supersampling (the KiCad 9 GL default) and
Cairo "Good"; the Cairo *shipped* default is 0/None, so an aa-default axis for Cairo
would duplicate aa0 -- documented deviation. Regenerate families with
`gen-scenarios.py` (edit there, not the JSONs).
`scenarios/noise-floor/` (4) + `scenarios/noise-floor-layers/` (8): the M0
noise-floor study matrix (m1-basic def config; fit across `boards-nf.json`,
fcu/bcu across `boards-nf-layers.json`) -- see `noise-floor/REPORT.md`, which
derives `thresholds.json` (the T2 pass bars) from the GL-vs-Cairo disagreement.

## Crop-rect calibration

`measure-crop.py` captures the empty board with `scenarios/internal/sentinel.json`
(custom theme paints background/grid/cursor/sheet pure `#FF00FF`, everything hideable
hidden) and finds the solid magenta rectangle = canvas. It then captures 3 contrasting
chrome samples (GL/Cairo, default/classic, an m1 scenario, 2 boards) and picks 4 probe
pixels adjacent to the crop that are identical across all samples. Writes
`rig-config.json`. Re-run only if a capture aborts with `LAYOUT SHIFT` (e.g. after a
package upgrade -- which also invalidates all refs; manifests pin versions).

## Boards

See `boards.json` (5 boards, all verified to load in 9.0.2) and `boards-nf.json`
(17-board noise-floor superset: adds 10 KiCad demo projects from
`/usr/share/kicad/demos` + `/root/workspace/kicad/demos`, chosen for zones / arcs /
4-8 copper layers / dimensions / heavy silkscreen, and `boards/trailcam_blocks.kicad_pcb`,
a second downgraded pcbr board). `boards/trailcam_jlc.kicad_pcb`
is generated by `boards/downgrade-board.py` from the master-format kicad-rs board:
version header 20260603->20241229, master-only tokens dropped, and kicad-rs's
name-only `(net "X")` refs rewritten into a numbered net table (pad/zone/track forms
differ). `(filled_areas_thickness no)` is injected so 9.0 does not treat the stored
fills as legacy v5 stroked fills (which pops a warning dialog and inflates polygons).

## Gotchas / validated facts

- **Board-load signal is the title**, not the frame: the frame appears seconds before
  the board is in the canvas.
- **pcbnew rewrites its whole config on exit** -- never reuse a config dir.
- **Crosshair**: template sets `window.cursor.always_show_cursor=false`; with it true,
  the crosshair persists at the last pointer position *inside* the canvas -- and
  whether it draws at startup differs between GL and Cairo (observed). Cursor
  scenarios must re-enable it deliberately and park the pointer at a fixed canvas pos.
- **Hotkeys need the pointer over the canvas** (see protocol step 6). `xdotool key
  --window` (send-event) reaches menu accelerators (ctrl+q) but canvas hotkeys are
  only reliable via XTEST + pointer-on-canvas.
- **Zoom-to-fit happens on open anyway**; the explicit Home makes it order-independent.
- **Modal dialogs melt into the canvas screenshot** -- capture.py fails on any window
  other than the main frame. First-run dialogs are suppressed by seeding fp-lib-table,
  sym-lib-table, design-block-lib-table in the template.
- **Status bar content is not deterministic across backends** (cursor coords readout
  differed GL vs Cairo); it is outside the crop. Probes deliberately sit on plain
  chrome, not on status-bar text.
- **`pkill -f pcbnew` from an agent shell can kill the agent's own wrapper** (the
  pattern matches the wrapper's cmdline). Use `pkill -x`.
- ImageMagick `-strip` on the crop keeps PNGs timestamp-free (byte-stable).
- Only `.kicad_pcb` + `.kicad_pro` are copied into the temp project dir; a project's
  custom drawing sheet (`.kicad_wks`, e.g. interf_u's) is deliberately NOT copied, so
  every capture renders the built-in default sheet (silent fallback, no dialog). Sheet
  scenarios that want the custom wks must copy it explicitly (M2 concern).
- **Boards referencing uninstalled outline fonts poison refs**: pcbnew shows a
  "Font 'X' not found; substituting 'Y'" notice that renders INTO the canvas
  (floating panel, appears seconds AFTER the load-time dialog check, races
  settle -- observed as both flaky FAILs and silently-poisoned refs on
  tinytapeout-demo / RoyalBlue54L-Feather). Fix: install the font package
  (fonts-freefont-ttf + fonts-liberation now installed for tinytapeout-demo;
  versions recorded in manifests) or patch the board copy to an installed
  family (boards/RoyalBlue54L-Feather-dejavu.kicad_pcb). Vet any new board by
  grepping for `(face "` and checking each family against `fc-list`.
- Determinism: see `DETERMINISM.md` (hash table from the cold re-run).
