# M2 keystone: pcbui display-family parity vs pcbnew 9.0.2

- M1 keystone (SACRED, must hold): **T1 60/60, T2 120/120**
- M2 residual-boards (4 boards x 6 m1-basic cells): **14/24 PASS**
- M2 families T1 (197 cells, ca-aa0 strict geometry): **147/197 PASS**
- M2 families T2 (97 paired cells x 2 backends, aa2 ref-pair envelope): **182/194 PASS**

Gate (T1): `parity-compare t1 --max-mismatch-pct 0.05 --edge-dilate 1 --channel-tol 0` (mismatch <= 0.05%, interior = 0).

Regenerate:
```
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p pcbui -p parity-compare -j1
python3 harness/gui-parity/gen-m2-keystone.py --t2
```

## Per-family results

T2 gate: per-cell ref-pair envelope — ours(aa2) vs both ca-aa2 and gl-aa2 refs must satisfy `sim >= refpair - 0.005` and `aa <= refpair * 1.25 + 0.05%` (the refs' own cross-backend distance for that exact cell).

| family | T1 pass/total | T2 pass/total |
|---|---:|---:|
| core | 38/58 | 52/58 |
| flip | 3/4 | 4/4 |
| gridcursor | 18/18 | 24/24 |
| hicontrast | 18/20 | 16/16 |
| layers | 11/24 | 24/24 |
| netcolors | 16/18 | 17/18 |
| netnames | 23/24 | 23/24 |
| ratsnest | 4/10 | 4/8 |
| sheet | 3/5 | 4/4 |
| sheetwks | 1/1 | 2/2 |
| zonemodes | 12/15 | 12/12 |
| **TOTAL** | **147/197** | **182/194** |

## M2 residual-boards (m1-basic scenarios)

| scenario | board | mismatch px | % | interior | result |
|---|---|---:|---:|---:|---|
| ca-aa0-fit-def | tinytapeout-demo | 5215 | 0.3881 | 234 | FAIL |
| ca-aa0-fit-def | RoyalBlue54L-Feather-dejavu | 11878 | 0.8839 | 121 | FAIL |
| ca-aa0-fit-def | flat_hierarchy | 1 | 0.0001 | 0 | PASS |
| ca-aa0-fit-def | One-Air-Max | 564 | 0.0420 | 2 | FAIL |
| ca-aa0-fit-cls | tinytapeout-demo | 5217 | 0.3882 | 234 | FAIL |
| ca-aa0-fit-cls | RoyalBlue54L-Feather-dejavu | 11462 | 0.8529 | 76 | FAIL |
| ca-aa0-fit-cls | flat_hierarchy | 1 | 0.0001 | 0 | PASS |
| ca-aa0-fit-cls | One-Air-Max | 564 | 0.0420 | 2 | FAIL |
| ca-aa0-fcu-def | tinytapeout-demo | 2 | 0.0001 | 0 | PASS |
| ca-aa0-fcu-def | RoyalBlue54L-Feather-dejavu | 1206 | 0.0897 | 0 | FAIL |
| ca-aa0-fcu-def | flat_hierarchy | 2 | 0.0001 | 0 | PASS |
| ca-aa0-fcu-def | One-Air-Max | 0 | 0.0000 | 0 | PASS |
| ca-aa0-fcu-cls | tinytapeout-demo | 2 | 0.0001 | 0 | PASS |
| ca-aa0-fcu-cls | RoyalBlue54L-Feather-dejavu | 1206 | 0.0897 | 0 | FAIL |
| ca-aa0-fcu-cls | flat_hierarchy | 2 | 0.0001 | 0 | PASS |
| ca-aa0-fcu-cls | One-Air-Max | 0 | 0.0000 | 0 | PASS |
| ca-aa0-bcu-def | tinytapeout-demo | 0 | 0.0000 | 0 | PASS |
| ca-aa0-bcu-def | RoyalBlue54L-Feather-dejavu | 1316 | 0.0979 | 0 | FAIL |
| ca-aa0-bcu-def | flat_hierarchy | 0 | 0.0000 | 0 | PASS |
| ca-aa0-bcu-def | One-Air-Max | 8 | 0.0006 | 0 | PASS |
| ca-aa0-bcu-cls | tinytapeout-demo | 0 | 0.0000 | 0 | PASS |
| ca-aa0-bcu-cls | RoyalBlue54L-Feather-dejavu | 1316 | 0.0979 | 0 | FAIL |
| ca-aa0-bcu-cls | flat_hierarchy | 0 | 0.0000 | 0 | PASS |
| ca-aa0-bcu-cls | One-Air-Max | 8 | 0.0006 | 0 | PASS |

Failing residual-board cells belong to the clusters below (tinytapeout-demo = the M1 draw-order residual; RoyalBlue54L-Feather = zone-fill inner edge; One-Air-Max = near-miss rounding).

## Documented residuals (STOP cells with evidence)

62 T1 cells remain; each is attributed to a root-caused cluster below (no gate was weakened; no reference was edited).

### zone-fill inner-edge ~1px divergence (pcbr / downgraded boards) (36 cells)

Boards trailcam_base/partial/dataflow/blocks, multichannel_mixer-unrouted, RoyalBlue54L-Feather show ~1px of missing red F.Cu copper at every unconnected-pad clearance knockout: the 9.0.2 reference's zone fill reaches ~1px closer to each isolated pad than ours (pad copper and the zone OUTER boundary are pixel-identical; only the interior knockout edges differ). The same boards ROUTED (e.g. multichannel_mixer) render 0px in the M1 keystone, so it is specific to the many small full-clearance knockouts of UNCONNECTED pads. Ruled out: (1) it is NOT the min_thickness/2 legacy-stroked-fill inflate — both 9.0.2 (parser.cpp:6779) and our parser (zone.rs is_stroked_fill) see the `(filled_areas_thickness no)` token these downgraded boards carry and SKIP the inflate; forcing the inflate makes it worse (overshoot + a dual-layer F&B.Cu OVER-compositing divergence, ~43k px). (2) it is NOT pad clearance outlines (the netclass-clearance fix left the diff unchanged) and NOT pad copper (isolated pad edges match). It is a rasterization/fracture difference on the same stored polygon-with-holes at many-vertex knockouts; exact localization needs the frozen 9.0.2 binary (only the tagged-source is available here) — out of reach.

| family | variant | board | measured |
|---|---|---|---|
| core | fcu | RoyalBlue54L-Feather-dejavu | 1294px 0.0963% int=0 |
| core | fcu | multichannel_mixer-unrouted | 9958px 0.741% int=333 |
| core | fcu | trailcam_base | 5225px 0.3888% int=0 |
| core | fcu | trailcam_blocks | 5374px 0.3999% int=36 |
| core | fcu | trailcam_dataflow | 5340px 0.3974% int=18 |
| core | fcu | trailcam_partial | 13718px 1.0208% int=62 |
| core | fit | RoyalBlue54L-Feather-dejavu | 11992px 0.8923% int=121 |
| core | fit | RoyalBlue54L-Feather-dejavu | sim=0.80325 aa=4.3524 vs >= 0.8104 <= 5.141 |
| core | fit | multichannel_mixer-unrouted | 12703px 0.9453% int=181 |
| core | fit | multichannel_mixer-unrouted | sim=0.9273 aa=3.0257 vs >= 0.9276 <= 3.653 |
| core | fit | trailcam_base | 7410px 0.5514% int=0 |
| core | fit | trailcam_base | sim=0.96288 aa=1.5354 vs >= 0.9636 <= 1.505 |
| core | fit | trailcam_blocks | 6953px 0.5174% int=57 |
| core | fit | trailcam_dataflow | 6883px 0.5122% int=0 |
| core | fit | trailcam_partial | 13444px 1.0004% int=50 |
| core | fit | trailcam_partial | sim=0.90308 aa=2.6441 vs >= 0.9142 <= 2.621 |
| layers | ly-act-in1 | RoyalBlue54L-Feather-dejavu | 12636px 0.9403% int=75 |
| layers | ly-cusub | RoyalBlue54L-Feather-dejavu | 1381px 0.1028% int=0 |
| layers | ly-hc-dim-in1 | RoyalBlue54L-Feather-dejavu | 11747px 0.8741% int=144 |
| layers | ly-hc-hide-in1 | RoyalBlue54L-Feather-dejavu | 1286px 0.0957% int=0 |
| layers | ly-in1 | RoyalBlue54L-Feather-dejavu | 1343px 0.0999% int=0 |
| layers | ly-in2 | RoyalBlue54L-Feather-dejavu | 1395px 0.1038% int=0 |
| netcolors | nc-rats | multichannel_mixer-unrouted | 465px 0.0346% int=184 |
| ratsnest | rn-curved | multichannel_mixer-unrouted | 25684px 1.9112% int=3034 |
| ratsnest | rn-curved | multichannel_mixer-unrouted | sim=0.89215 aa=3.0231 vs >= 0.9236 <= 3.039 |
| ratsnest | rn-curved | trailcam_base | 19894px 1.4804% int=3141 |
| ratsnest | rn-curved | trailcam_partial | 16646px 1.2387% int=1427 |
| ratsnest | rn-curved | trailcam_partial | sim=0.90122 aa=2.3115 vs >= 0.9285 <= 2.111 |
| ratsnest | rn-line | multichannel_mixer-unrouted | 12650px 0.9413% int=184 |
| ratsnest | rn-line | multichannel_mixer-unrouted | sim=0.93507 aa=2.3083 vs >= 0.9353 <= 2.754 |
| ratsnest | rn-line | trailcam_base | 7384px 0.5495% int=0 |
| ratsnest | rn-line | trailcam_partial | 13410px 0.9979% int=78 |
| ratsnest | rn-line | trailcam_partial | sim=0.91866 aa=2.1687 vs >= 0.9330 <= 2.025 |
| zonemodes | zd-fracture | RoyalBlue54L-Feather-dejavu | 14892px 1.1081% int=105 |
| zonemodes | zd-outline | RoyalBlue54L-Feather-dejavu | 14917px 1.11% int=174 |
| zonemodes | zd-tri | RoyalBlue54L-Feather-dejavu | 14892px 1.1081% int=105 |

### M1 draw-order/width residual (tinytapeout-demo) (6 cells)

tinytapeout-demo carries the documented M1 T1 residual (draw-order / line-width state parity on a 4.5 MB 4-layer board; see M1 COVERAGE). It fails m2 cells (core/flip/layers/sheet) for the SAME reason, not an M2 feature. int>0 localizes to silk/copper stroke-order boundaries, unchanged by the M2 work.

| family | variant | board | measured |
|---|---|---|---|
| core | fcu | tinytapeout-demo | 393px 0.0292% int=91 |
| core | fit | tinytapeout-demo | 5655px 0.4208% int=325 |
| flip | fb-fit | tinytapeout-demo | 5524px 0.4111% int=235 |
| layers | ly-act-in1 | tinytapeout-demo | 5206px 0.3874% int=234 |
| layers | ly-hc-dim-in1 | tinytapeout-demo | 5206px 0.3874% int=234 |
| sheet | sheet-def | tinytapeout-demo | 759px 0.0565% int=0 |

### PCB_REFERENCE_IMAGE raster (stonehenge) (5 cells)

stonehenge embeds a base64 PNG reference image (scale 0.159863) covering ~1/3 of the board; 9.0.2 draws it via GAL::DrawBitmap -> cairo_paint_with_alpha under the world matrix, i.e. cairo's image-interpolation FILTER (CAIRO_FILTER_GOOD) downsamples the bitmap. Reproducing that filter pixel-exactly over a large downscaled area for the aa0 (T1) gate is infeasible: any per-pixel interpolation delta blows the 0.05% gate (observed 19.7% fit / 34.4% fcu). The image is parsed (pcb_reference_image.rs) and tiny-skia has PNG decode, but the resampling filter parity is the wall. Documented, not implemented.

| family | variant | board | measured |
|---|---|---|---|
| core | fcu | stonehenge | 462335px 34.4033% int=297810 |
| core | fit | stonehenge | 264462px 19.6791% int=128432 |
| core | fit | stonehenge | sim=0.78803 aa=18.5121 vs >= 0.9332 <= 2.094 |
| core | fit | stonehenge | sim=0.83565 aa=17.0169 vs >= 0.9332 <= 2.094 |
| sheet | sheet-def | stonehenge | 12558px 0.9345% int=1920 |

### per-layer padstack (padstacks_complex inner layers) (5 cells)

padstacks_complex (8-Cu, layer-specific pad shapes) shows a few interior px on the inner-layer (In1/In2, active-inner) views — a per-layer padstack-override rendering delta on inner copper. Small (int=4..613); root-cause localization points at inner-layer pad shape selection vs 9.0.2.

| family | variant | board | measured |
|---|---|---|---|
| layers | ly-act-in1 | padstacks_complex | 992px 0.0738% int=613 |
| layers | ly-hc-dim-in1 | padstacks_complex | 992px 0.0738% int=613 |
| layers | ly-hc-hide-in1 | padstacks_complex | 992px 0.0738% int=613 |
| layers | ly-in1 | padstacks_complex | 39px 0.0029% int=4 |
| layers | ly-in2 | padstacks_complex | 84px 0.0063% int=4 |

### near-miss color rounding (One-Air-Max) (3 cells)

One-Air-Max (4-Cu, 37 zones) misses the T1 gate by a hair (core 672px vs 671 gate, int=2; hc-dim 564/762 int=2). The interior deltas are a 1-level (1/255) color difference on the high-contrast DIM / mix path (COLOR4D->byte). Not root-caused to an exact rounding; a 1-2 px near-miss.

| family | variant | board | measured |
|---|---|---|---|
| core | fit | One-Air-Max | 672px 0.05% int=2 |
| hicontrast | hc-dim-bcu | One-Air-Max | 762px 0.0567% int=2 |
| hicontrast | hc-dim-fcu | One-Air-Max | 564px 0.042% int=2 |

### pad-clearance-outline 1px stroke edge (multinetclasses_drc fcu) (3 cells)

multinetclasses_drc's front-copper (fcu) views miss the T1 gate by ~805px (int=0, all red/bg edge) — down from 1535px after the netclass-clearance-inheritance fix, which restored the pad clearance rings for the undefined-class (CLASS1/CLASS2) pads (the fit view now PASSES at 589px). The remainder is a 1px stroke-edge divergence on the roundrect pad clearance OUTLINE (pad+clearance polygon), same class as the zone-fill knockout edges; the fcu view exposes rings the fit view hides under B.Cu copper.

| family | variant | board | measured |
|---|---|---|---|
| core | fcu | multinetclasses_drc | 805px 0.0599% int=0 |
| netnames | nn-fcu | multinetclasses_drc | 805px 0.0599% int=0 |
| netnames | nn-fcu | multinetclasses_drc | sim=0.96638 aa=0.2944 vs >= 0.9668 <= 0.357 |

### complex_hierarchy M2 furniture residual (2 cells)

complex_hierarchy carries the M1 T1 residual (486px, passes M1) plus M2 netname/ratsnest/sheet furniture; the m2-core delta is stroke-order / airwire edges, int localized to the added furniture.

| family | variant | board | measured |
|---|---|---|---|
| core | fcu | complex_hierarchy | 2148px 0.1598% int=87 |
| core | fit | complex_hierarchy | 2180px 0.1622% int=82 |

### netclass-colored pad-clearance rings (StickHub nc-all-class) (2 cells)

StickHub nc-all-class shows 0.77% (int=0), unchanged by the netclass-clearance fix. Pixel forensics: the diff is confined to the thin netclass-colored pad-clearance rings — pairs like ref pure-magenta vs test (102,134,150) (= 0.6-alpha zone green OVER magenta: our ring absent, B.Cu copper + zone showing) and ref-magenta vs test pure PWR-green (ring colored PWR where 9.0.2 says SIG). Plain-color keystone cells for this board pass at <=4px, so ring geometry is right in default mode; the divergence appears only when the scenario's class set (Default/PWR/SIG, all clearance-less; board min_clearance 0.15) drives both the ring radius (GetOwnClearance under an all-implicit rule stack) and the per-net ring color. Needs live 9.0.2 GetOwnClearance oracles per pad to arbitrate; edge-only, no interior error.

| family | variant | board | measured |
|---|---|---|---|
| netcolors | nc-all-class | StickHub | 10311px 0.7673% int=0 |
| netcolors | nc-all-class | StickHub | sim=0.87819 aa=1.1912 vs >= 0.8843 <= 0.999 |
