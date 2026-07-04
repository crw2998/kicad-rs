# Smoke-set determinism report (M0 keystone)

Date: 2026-07-04. Corpus: `scenarios/smoke` (20 scenarios) x `boards.json` (5 boards)
= 100 captures in `refs/smoke` (100/100 ok, 629.5s), then
25 evenly-spaced pairs re-captured **cold** (fresh Xvfb + fresh pcbnew +
pristine config per capture) and compared by sha256 of the cropped canvas PNG.

**Result: 25/25 byte-identical. Zero mismatches.**

The sample covers both backends (OpenGL/llvmpipe: 12 pairs, Cairo: 13), AA on
(12 pairs incl. GL supersampling + Cairo 'good') and off, single-layer views, both
themes, and grid-lines scenarios, across all 5 corpus boards. One pair
(`ca-aa0-bcu` x `interf_u`, `b502be5c...`) additionally matches a third capture taken
in a separate session earlier the same day.

Environment (pinned in every per-capture manifest): kicad 9.0.2+dfsg-1,
xvfb 2:21.1.16-1.3+deb13u3, libcairo2 1.18.4-1+b1, mesa 25.0.7-2,
wxGTK 3.2.8+dfsg-2, imagemagick 8:7.1.1.43+dfsg1-1+deb13u10.
Regenerate: `python3 run-set.py --scenarios scenarios/smoke --out tmp/det-check \
    --sample 25 --verify-against refs/smoke --det-report DETERMINISM.md`

| scenario | board | run-1 sha256 (refs) | run-2 sha256 (cold rerun) | identical |
|---|---|---|---|---|
| ca-aa0-bcu | interf_u | `b502be5c160251ea` | `b502be5c160251ea` | True |
| ca-aa0-bcu | trailcam_jlc | `31f964fe8e509fad` | `31f964fe8e509fad` | True |
| ca-aa0-cls | StickHub | `9dfadb99b386bcc1` | `9dfadb99b386bcc1` | True |
| ca-aa0-fcu | pic_programmer | `3afee08606aa4afb` | `3afee08606aa4afb` | True |
| ca-aa0-fit | custom_pads_test | `7601bf67a6a31af5` | `7601bf67a6a31af5` | True |
| ca-aa0-grid | interf_u | `c5ebfd20f5cbbd57` | `c5ebfd20f5cbbd57` | True |
| ca-aa0-grid | trailcam_jlc | `61667771981510c5` | `61667771981510c5` | True |
| ca-aa2-bcu | StickHub | `b13a4b74a315b932` | `b13a4b74a315b932` | True |
| ca-aa2-cls | pic_programmer | `99a7b48107c4659c` | `99a7b48107c4659c` | True |
| ca-aa2-fcu | custom_pads_test | `7aa584f3145cdc67` | `7aa584f3145cdc67` | True |
| ca-aa2-fit | interf_u | `5d9e13bfb45d6499` | `5d9e13bfb45d6499` | True |
| ca-aa2-fit | trailcam_jlc | `c757a8bbe8e0f88d` | `c757a8bbe8e0f88d` | True |
| ca-aa2-grid | StickHub | `5dbf735b09d97b04` | `5dbf735b09d97b04` | True |
| gl-aa0-bcu | pic_programmer | `67978f6aeabf0c46` | `67978f6aeabf0c46` | True |
| gl-aa0-cls | custom_pads_test | `141bf9685482edaf` | `141bf9685482edaf` | True |
| gl-aa0-fcu | interf_u | `3add9a2281e88c6e` | `3add9a2281e88c6e` | True |
| gl-aa0-fcu | trailcam_jlc | `66a5cb02fddb9c50` | `66a5cb02fddb9c50` | True |
| gl-aa0-fit | StickHub | `3077c80e44f26ada` | `3077c80e44f26ada` | True |
| gl-aa0-grid | pic_programmer | `3e7e69215db3581c` | `3e7e69215db3581c` | True |
| gl-aa2-bcu | custom_pads_test | `d3f89abcf1600047` | `d3f89abcf1600047` | True |
| gl-aa2-cls | interf_u | `b1fcdb5ebe749e99` | `b1fcdb5ebe749e99` | True |
| gl-aa2-cls | trailcam_jlc | `0c68f1f7849c2260` | `0c68f1f7849c2260` | True |
| gl-aa2-fcu | StickHub | `265dfb757e67318a` | `265dfb757e67318a` | True |
| gl-aa2-fit | pic_programmer | `cffff5817c1e99b4` | `cffff5817c1e99b4` | True |
| gl-aa2-grid | custom_pads_test | `9f59880404189ec7` | `9f59880404189ec7` | True |


# M2 determinism spot-check

Date: 2026-07-04. 16 randomly-chosen cells (`det-check-m2.py --n 16 --seed 42`)
from the 197-cell M2 matrix (`m2-matrix.json`), re-captured **cold** (fresh Xvfb +
fresh pcbnew + pristine config per capture) and compared by sha256 of the cropped
canvas PNG. Coverage is forced for every capture path added in M2: crosshair park
(`mouse_end`), flip via `user_hotkeys` F9, sheet Home+3xF2 zoom-out (both the
builtin and the custom-wks sheet, incl. the GL backend), and `.kicad_pro`
net/netclass-color deltas.

**Result: 16/16 byte-identical.**

(1) The in-run cold rerun of this cell aborted transiently (no PNG produced, no
hash mismatch); an immediate identical re-invocation captured byte-identical to
the ref (hash shown).

Note: the per-key pointer-wiggle protocol (see README gotchas) was REQUIRED for
this result -- with the wiggle only at hotkey-sequence start, `gl-aa2-sheet-wks`
showed a pan-only mismatch across cold runs (stale zoom anchor over the racy GL
pre-fit viewport). Regenerate: `python3 det-check-m2.py --n 16 --seed 42`.

| family | scenario | board | run-1 sha256 (refs) | run-2 sha256 (cold rerun) | identical |
|---|---|---|---|---|---|
| m2-gridcursor | ca-aa0-cur-full | custom_pads_test | `3e8e0f673f9c8880` | `3e8e0f673f9c8880` | True |
| m2-flip | ca-aa0-fb-fit | trailcam_jlc | `04d686406467e2b5` | `04d686406467e2b5` | True |
| m2-sheet | ca-aa0-sheet-def | interf_u | `bd9d4eff089ba8b9` | `bd9d4eff089ba8b9` | True |
| m2-netcolors | ca-aa0-nc-all-class | interf_u | `7d41caa272060f2b` | `7d41caa272060f2b` | True |
| m2-sheetwks | gl-aa2-sheet-wks | interf_u | `0e812658b556f285` | `0e812658b556f285` | True |
| m2-core | ca-aa0-fcu | trailcam_dataflow | `d3e103755c6a37a9` | `d3e103755c6a37a9` | True |
| m2-core | ca-aa0-fcu | complex_hierarchy | `bcb66761994b4d60` | `bcb66761994b4d60` | True |
| m2-layers | gl-aa2-ly-hc-hide-in1 | kit-dev-coldfire-xilinx_5213 | `57afc9f63186aefa` | `57afc9f63186aefa` | True |
| m2-core | gl-aa2-fit | trailcam_partial | `25138af87eacad59` | `25138af87eacad59` | True |
| m2-layers | ca-aa0-ly-in2 | tinytapeout-demo | `fc33712c0668fb94` | `fc33712c0668fb94` | True |
| m2-layers | ca-aa0-ly-hc-hide-in1 | tinytapeout-demo | `ce92c0f651e7594a` | `ce92c0f651e7594a` | True |
| m2-ratsnest | ca-aa2-rn-line | trailcam_partial | `e1657e4383d1e5d2` | `e1657e4383d1e5d2` | True |
| m2-core | gl-aa2-fit | bad_triangulation_case | `a932086a1a6b6687` | `a932086a1a6b6687` | True |
| m2-gridcursor | ca-aa2-gr-lines | interf_u | `b88af4679b222633` | `b88af4679b222633` | True (1) |
| m2-hicontrast | ca-aa0-hc-dim-bcu | One-Air-Max | `4e5022ff1ec0356e` | `4e5022ff1ec0356e` | True |
| m2-core | ca-aa0-fit | microwave | `d265ed25da65fb41` | `d265ed25da65fb41` | True |
