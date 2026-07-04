# M1 keystone: pcbui vs pcbnew 9.0.2 reference captures

- boards: 10
- T1 (cairo aa0, exact): **60/60 PASS** (gate: mismatch <= 0.05%, interior = 0, --edge-dilate 1 --channel-tol 0)
- T2 (aa2 vs both backends): **118/120 PASS** (gate: similarity >= baseline - 0.005 and aa-mismatch <= baseline x 1.25 + 0.05%; baseline = per-cell ca-ref-vs-gl-ref distance (the references' own cross-backend variance for that exact cell); fallbacks: noise-floor label, thresholds.json class)

Regenerate:

```
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build -p pcbui -p parity-compare -j1
python3 harness/gui-parity/run-m1-keystone.py
```

## T1 — cairo AA-off, exact pixel gate

| scenario | board | mismatch px | % | interior | result |
|---|---|---:|---:|---:|---|
| ca-aa0-fit-def | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-fit-def | custom_pads_test | 152 | 0.0113 | 0 | PASS |
| ca-aa0-fit-def | pic_programmer | 56 | 0.0042 | 0 | PASS |
| ca-aa0-fit-def | StickHub | 66 | 0.0049 | 0 | PASS |
| ca-aa0-fit-def | trailcam_jlc | 29 | 0.0022 | 0 | PASS |
| ca-aa0-fit-def | complex_hierarchy | 486 | 0.0362 | 0 | PASS |
| ca-aa0-fit-def | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-fit-def | kit-dev-coldfire-xilinx_5213 | 215 | 0.016 | 0 | PASS |
| ca-aa0-fit-def | RoyalBlue54L-NFC-Antenna | 373 | 0.0278 | 0 | PASS |
| ca-aa0-fit-def | multichannel_mixer | 0 | 0.0 | 0 | PASS |
| ca-aa0-fit-cls | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-fit-cls | custom_pads_test | 152 | 0.0113 | 0 | PASS |
| ca-aa0-fit-cls | pic_programmer | 56 | 0.0042 | 0 | PASS |
| ca-aa0-fit-cls | StickHub | 40 | 0.003 | 0 | PASS |
| ca-aa0-fit-cls | trailcam_jlc | 63 | 0.0047 | 0 | PASS |
| ca-aa0-fit-cls | complex_hierarchy | 486 | 0.0362 | 0 | PASS |
| ca-aa0-fit-cls | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-fit-cls | kit-dev-coldfire-xilinx_5213 | 215 | 0.016 | 0 | PASS |
| ca-aa0-fit-cls | RoyalBlue54L-NFC-Antenna | 373 | 0.0278 | 0 | PASS |
| ca-aa0-fit-cls | multichannel_mixer | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | custom_pads_test | 88 | 0.0065 | 0 | PASS |
| ca-aa0-fcu-def | pic_programmer | 57 | 0.0042 | 0 | PASS |
| ca-aa0-fcu-def | StickHub | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | trailcam_jlc | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | complex_hierarchy | 449 | 0.0334 | 0 | PASS |
| ca-aa0-fcu-def | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | kit-dev-coldfire-xilinx_5213 | 3 | 0.0002 | 0 | PASS |
| ca-aa0-fcu-def | RoyalBlue54L-NFC-Antenna | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-def | multichannel_mixer | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | custom_pads_test | 88 | 0.0065 | 0 | PASS |
| ca-aa0-fcu-cls | pic_programmer | 57 | 0.0042 | 0 | PASS |
| ca-aa0-fcu-cls | StickHub | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | trailcam_jlc | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | complex_hierarchy | 449 | 0.0334 | 0 | PASS |
| ca-aa0-fcu-cls | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | kit-dev-coldfire-xilinx_5213 | 3 | 0.0002 | 0 | PASS |
| ca-aa0-fcu-cls | RoyalBlue54L-NFC-Antenna | 0 | 0.0 | 0 | PASS |
| ca-aa0-fcu-cls | multichannel_mixer | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | custom_pads_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | pic_programmer | 72 | 0.0054 | 0 | PASS |
| ca-aa0-bcu-def | StickHub | 22 | 0.0016 | 0 | PASS |
| ca-aa0-bcu-def | trailcam_jlc | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | complex_hierarchy | 483 | 0.0359 | 0 | PASS |
| ca-aa0-bcu-def | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | kit-dev-coldfire-xilinx_5213 | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | RoyalBlue54L-NFC-Antenna | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-def | multichannel_mixer | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | interf_u | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | custom_pads_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | pic_programmer | 72 | 0.0054 | 0 | PASS |
| ca-aa0-bcu-cls | StickHub | 22 | 0.0016 | 0 | PASS |
| ca-aa0-bcu-cls | trailcam_jlc | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | complex_hierarchy | 483 | 0.0359 | 0 | PASS |
| ca-aa0-bcu-cls | carte_test | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | kit-dev-coldfire-xilinx_5213 | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | RoyalBlue54L-NFC-Antenna | 0 | 0.0 | 0 | PASS |
| ca-aa0-bcu-cls | multichannel_mixer | 0 | 0.0 | 0 | PASS |

## T2 — AA on, perceptual gate vs both backends

| scenario | board | backend | similarity | aa-mismatch % | gate | result |
|---|---|---|---:|---:|---|---|
| ca-aa2-fit-def | interf_u | ca | 0.99804 | 0.0572 | refpair(0.8860,5.059%) >= 0.8810, <= 6.373% | PASS |
| ca-aa2-fit-def | interf_u | gl | 0.88615 | 4.8083 | refpair(0.8860,5.059%) >= 0.8810, <= 6.373% | PASS |
| ca-aa2-fit-def | custom_pads_test | ca | 0.99821 | 0.0327 | refpair(0.9657,0.378%) >= 0.9607, <= 0.523% | PASS |
| ca-aa2-fit-def | custom_pads_test | gl | 0.96448 | 0.4688 | refpair(0.9657,0.378%) >= 0.9607, <= 0.523% | PASS |
| ca-aa2-fit-def | pic_programmer | ca | 0.99633 | 0.1789 | refpair(0.9341,3.330%) >= 0.9291, <= 4.213% | PASS |
| ca-aa2-fit-def | pic_programmer | gl | 0.93356 | 3.2646 | refpair(0.9341,3.330%) >= 0.9291, <= 4.213% | PASS |
| ca-aa2-fit-def | StickHub | ca | 0.9974 | 0.0894 | refpair(0.8883,0.716%) >= 0.8833, <= 0.945% | PASS |
| ca-aa2-fit-def | StickHub | gl | 0.88845 | 0.7141 | refpair(0.8883,0.716%) >= 0.8833, <= 0.945% | PASS |
| ca-aa2-fit-def | trailcam_jlc | ca | 0.99479 | 0.0431 | refpair(0.9311,2.032%) >= 0.9261, <= 2.590% | PASS |
| ca-aa2-fit-def | trailcam_jlc | gl | 0.93053 | 2.1252 | refpair(0.9311,2.032%) >= 0.9261, <= 2.590% | PASS |
| ca-aa2-fit-def | complex_hierarchy | ca | 0.99793 | 0.1011 | refpair(0.9257,2.410%) >= 0.9207, <= 3.062% | PASS |
| ca-aa2-fit-def | complex_hierarchy | gl | 0.92452 | 2.3548 | refpair(0.9257,2.410%) >= 0.9207, <= 3.062% | PASS |
| ca-aa2-fit-def | carte_test | ca | 0.99843 | 0.0618 | refpair(0.8987,4.489%) >= 0.8937, <= 5.661% | PASS |
| ca-aa2-fit-def | carte_test | gl | 0.89874 | 4.1704 | refpair(0.8987,4.489%) >= 0.8937, <= 5.661% | PASS |
| ca-aa2-fit-def | kit-dev-coldfire-xilinx_5213 | ca | 0.99399 | 0.291 | refpair(0.9131,5.345%) >= 0.9081, <= 6.731% | PASS |
| ca-aa2-fit-def | kit-dev-coldfire-xilinx_5213 | gl | 0.91249 | 5.2728 | refpair(0.9131,5.345%) >= 0.9081, <= 6.731% | PASS |
| ca-aa2-fit-def | RoyalBlue54L-NFC-Antenna | ca | 0.99912 | 0.0146 | refpair(0.9934,0.021%) >= 0.9884, <= 0.077% | PASS |
| ca-aa2-fit-def | RoyalBlue54L-NFC-Antenna | gl | 0.99263 | 0.0547 | refpair(0.9934,0.021%) >= 0.9884, <= 0.077% | PASS |
| ca-aa2-fit-def | multichannel_mixer | ca | 0.99685 | 0.0455 | refpair(0.9426,1.853%) >= 0.9376, <= 2.366% | PASS |
| ca-aa2-fit-def | multichannel_mixer | gl | 0.94188 | 1.8378 | refpair(0.9426,1.853%) >= 0.9376, <= 2.366% | PASS |
| ca-aa2-fit-cls | interf_u | ca | 0.99789 | 0.0326 | refpair(0.8898,3.788%) >= 0.8848, <= 4.784% | PASS |
| ca-aa2-fit-cls | interf_u | gl | 0.89101 | 3.5735 | refpair(0.8898,3.788%) >= 0.8848, <= 4.784% | PASS |
| ca-aa2-fit-cls | custom_pads_test | ca | 0.99803 | 0.0068 | refpair(0.9610,0.267%) >= 0.9560, <= 0.384% | PASS |
| ca-aa2-fit-cls | custom_pads_test | gl | 0.95998 | 0.2692 | refpair(0.9610,0.267%) >= 0.9560, <= 0.384% | PASS |
| ca-aa2-fit-cls | pic_programmer | ca | 0.99637 | 0.0824 | refpair(0.9337,2.838%) >= 0.9287, <= 3.598% | PASS |
| ca-aa2-fit-cls | pic_programmer | gl | 0.93278 | 2.7689 | refpair(0.9337,2.838%) >= 0.9287, <= 3.598% | PASS |
| ca-aa2-fit-cls | StickHub | ca | 0.99718 | 0.0774 | refpair(0.8732,0.704%) >= 0.8682, <= 0.930% | PASS |
| ca-aa2-fit-cls | StickHub | gl | 0.87431 | 0.6681 | refpair(0.8732,0.704%) >= 0.8682, <= 0.930% | PASS |
| ca-aa2-fit-cls | trailcam_jlc | ca | 0.99523 | 0.2759 | refpair(0.9399,1.415%) >= 0.9349, <= 1.819% | PASS |
| ca-aa2-fit-cls | trailcam_jlc | gl | 0.94112 | 1.4539 | refpair(0.9399,1.415%) >= 0.9349, <= 1.819% | PASS |
| ca-aa2-fit-cls | complex_hierarchy | ca | 0.99815 | 0.0503 | refpair(0.9298,2.198%) >= 0.9248, <= 2.797% | PASS |
| ca-aa2-fit-cls | complex_hierarchy | gl | 0.92872 | 2.112 | refpair(0.9298,2.198%) >= 0.9248, <= 2.797% | PASS |
| ca-aa2-fit-cls | carte_test | ca | 0.99833 | 0.0191 | refpair(0.8999,3.302%) >= 0.8949, <= 4.178% | PASS |
| ca-aa2-fit-cls | carte_test | gl | 0.90067 | 3.0088 | refpair(0.8999,3.302%) >= 0.8949, <= 4.178% | PASS |
| ca-aa2-fit-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.99341 | 0.2826 | refpair(0.9085,5.084%) >= 0.9035, <= 6.405% | PASS |
| ca-aa2-fit-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.90698 | 4.9982 | refpair(0.9085,5.084%) >= 0.9035, <= 6.405% | PASS |
| ca-aa2-fit-cls | RoyalBlue54L-NFC-Antenna | ca | 0.99908 | 0.0138 | refpair(0.9927,0.018%) >= 0.9877, <= 0.073% | PASS |
| ca-aa2-fit-cls | RoyalBlue54L-NFC-Antenna | gl | 0.99185 | 0.0502 | refpair(0.9927,0.018%) >= 0.9877, <= 0.073% | PASS |
| ca-aa2-fit-cls | multichannel_mixer | ca | 0.99757 | 0.0088 | refpair(0.9392,1.532%) >= 0.9342, <= 1.966% | PASS |
| ca-aa2-fit-cls | multichannel_mixer | gl | 0.93876 | 1.5109 | refpair(0.9392,1.532%) >= 0.9342, <= 1.966% | PASS |
| ca-aa2-fcu-def | interf_u | ca | 0.99747 | 0.0125 | refpair(0.8618,4.357%) >= 0.8568, <= 5.496% | PASS |
| ca-aa2-fcu-def | interf_u | gl | 0.86233 | 4.3419 | refpair(0.8618,4.357%) >= 0.8568, <= 5.496% | PASS |
| ca-aa2-fcu-def | custom_pads_test | ca | 0.9982 | 0.0382 | refpair(0.9867,0.108%) >= 0.9817, <= 0.185% | PASS |
| ca-aa2-fcu-def | custom_pads_test | gl | 0.98525 | 0.2434 | refpair(0.9867,0.108%) >= 0.9817, <= 0.185% | FAIL |
| ca-aa2-fcu-def | pic_programmer | ca | 0.99807 | 0.0368 | refpair(0.9385,2.073%) >= 0.9335, <= 2.641% | PASS |
| ca-aa2-fcu-def | pic_programmer | gl | 0.93908 | 1.9387 | refpair(0.9385,2.073%) >= 0.9335, <= 2.641% | PASS |
| ca-aa2-fcu-def | StickHub | ca | 0.99867 | 0.0488 | refpair(0.8806,0.340%) >= 0.8756, <= 0.475% | PASS |
| ca-aa2-fcu-def | StickHub | gl | 0.8798 | 0.3064 | refpair(0.8806,0.340%) >= 0.8756, <= 0.475% | PASS |
| ca-aa2-fcu-def | trailcam_jlc | ca | 0.99822 | 0.0333 | refpair(0.9558,0.968%) >= 0.9508, <= 1.260% | PASS |
| ca-aa2-fcu-def | trailcam_jlc | gl | 0.95429 | 1.0511 | refpair(0.9558,0.968%) >= 0.9508, <= 1.260% | PASS |
| ca-aa2-fcu-def | complex_hierarchy | ca | 0.99673 | 0.031 | refpair(0.9384,0.869%) >= 0.9334, <= 1.137% | PASS |
| ca-aa2-fcu-def | complex_hierarchy | gl | 0.93746 | 1.0012 | refpair(0.9384,0.869%) >= 0.9334, <= 1.137% | PASS |
| ca-aa2-fcu-def | carte_test | ca | 0.99791 | 0.0185 | refpair(0.9177,2.886%) >= 0.9127, <= 3.658% | PASS |
| ca-aa2-fcu-def | carte_test | gl | 0.9178 | 2.7798 | refpair(0.9177,2.886%) >= 0.9127, <= 3.658% | PASS |
| ca-aa2-fcu-def | kit-dev-coldfire-xilinx_5213 | ca | 0.99618 | 0.2837 | refpair(0.9311,2.764%) >= 0.9261, <= 3.505% | PASS |
| ca-aa2-fcu-def | kit-dev-coldfire-xilinx_5213 | gl | 0.93176 | 2.6822 | refpair(0.9311,2.764%) >= 0.9261, <= 3.505% | PASS |
| ca-aa2-fcu-def | RoyalBlue54L-NFC-Antenna | ca | 0.99987 | 0.0004 | refpair(0.9980,0.003%) >= 0.9930, <= 0.054% | PASS |
| ca-aa2-fcu-def | RoyalBlue54L-NFC-Antenna | gl | 0.99793 | 0.0045 | refpair(0.9980,0.003%) >= 0.9930, <= 0.054% | PASS |
| ca-aa2-fcu-def | multichannel_mixer | ca | 0.99803 | 0.0184 | refpair(0.9516,1.224%) >= 0.9466, <= 1.580% | PASS |
| ca-aa2-fcu-def | multichannel_mixer | gl | 0.95107 | 1.2506 | refpair(0.9516,1.224%) >= 0.9466, <= 1.580% | PASS |
| ca-aa2-fcu-cls | interf_u | ca | 0.9974 | 0.001 | refpair(0.8702,2.836%) >= 0.8652, <= 3.595% | PASS |
| ca-aa2-fcu-cls | interf_u | gl | 0.87203 | 2.8609 | refpair(0.8702,2.836%) >= 0.8652, <= 3.595% | PASS |
| ca-aa2-fcu-cls | custom_pads_test | ca | 0.99818 | 0.004 | refpair(0.9870,0.028%) >= 0.9820, <= 0.085% | PASS |
| ca-aa2-fcu-cls | custom_pads_test | gl | 0.98541 | 0.0348 | refpair(0.9870,0.028%) >= 0.9820, <= 0.085% | PASS |
| ca-aa2-fcu-cls | pic_programmer | ca | 0.99788 | 0.0115 | refpair(0.9359,1.660%) >= 0.9309, <= 2.125% | PASS |
| ca-aa2-fcu-cls | pic_programmer | gl | 0.93652 | 1.5617 | refpair(0.9359,1.660%) >= 0.9309, <= 2.125% | PASS |
| ca-aa2-fcu-cls | StickHub | ca | 0.99841 | 0.0436 | refpair(0.8635,0.352%) >= 0.8585, <= 0.490% | PASS |
| ca-aa2-fcu-cls | StickHub | gl | 0.86318 | 0.263 | refpair(0.8635,0.352%) >= 0.8585, <= 0.490% | PASS |
| ca-aa2-fcu-cls | trailcam_jlc | ca | 0.99854 | 0.0132 | refpair(0.9698,0.391%) >= 0.9648, <= 0.539% | PASS |
| ca-aa2-fcu-cls | trailcam_jlc | gl | 0.96874 | 0.4032 | refpair(0.9698,0.391%) >= 0.9648, <= 0.539% | PASS |
| ca-aa2-fcu-cls | complex_hierarchy | ca | 0.99653 | 0.0196 | refpair(0.9385,0.720%) >= 0.9335, <= 0.949% | PASS |
| ca-aa2-fcu-cls | complex_hierarchy | gl | 0.93768 | 0.8062 | refpair(0.9385,0.720%) >= 0.9335, <= 0.949% | PASS |
| ca-aa2-fcu-cls | carte_test | ca | 0.99763 | 0.0017 | refpair(0.9199,1.720%) >= 0.9149, <= 2.200% | PASS |
| ca-aa2-fcu-cls | carte_test | gl | 0.92063 | 1.5871 | refpair(0.9199,1.720%) >= 0.9149, <= 2.200% | PASS |
| ca-aa2-fcu-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.996 | 0.0681 | refpair(0.9205,2.100%) >= 0.9155, <= 2.675% | PASS |
| ca-aa2-fcu-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.92237 | 1.7815 | refpair(0.9205,2.100%) >= 0.9155, <= 2.675% | PASS |
| ca-aa2-fcu-cls | RoyalBlue54L-NFC-Antenna | ca | 0.99991 | 0.0004 | refpair(0.9974,0.003%) >= 0.9924, <= 0.054% | PASS |
| ca-aa2-fcu-cls | RoyalBlue54L-NFC-Antenna | gl | 0.99732 | 0.0031 | refpair(0.9974,0.003%) >= 0.9924, <= 0.054% | PASS |
| ca-aa2-fcu-cls | multichannel_mixer | ca | 0.99805 | 0.0 | refpair(0.9507,0.955%) >= 0.9457, <= 1.243% | PASS |
| ca-aa2-fcu-cls | multichannel_mixer | gl | 0.95025 | 0.9374 | refpair(0.9507,0.955%) >= 0.9457, <= 1.243% | PASS |
| ca-aa2-bcu-def | interf_u | ca | 0.99762 | 0.0224 | refpair(0.8747,4.680%) >= 0.8697, <= 5.900% | PASS |
| ca-aa2-bcu-def | interf_u | gl | 0.87678 | 4.4693 | refpair(0.8747,4.680%) >= 0.8697, <= 5.900% | PASS |
| ca-aa2-bcu-def | custom_pads_test | ca | 0.99998 | 0.0013 | refpair(0.9722,0.013%) >= 0.9672, <= 0.066% | PASS |
| ca-aa2-bcu-def | custom_pads_test | gl | 0.97206 | 0.0115 | refpair(0.9722,0.013%) >= 0.9672, <= 0.066% | PASS |
| ca-aa2-bcu-def | pic_programmer | ca | 0.99771 | 0.0566 | refpair(0.9349,2.271%) >= 0.9299, <= 2.889% | PASS |
| ca-aa2-bcu-def | pic_programmer | gl | 0.93586 | 2.0544 | refpair(0.9349,2.271%) >= 0.9299, <= 2.889% | PASS |
| ca-aa2-bcu-def | StickHub | ca | 0.99811 | 0.1621 | refpair(0.9894,0.347%) >= 0.9844, <= 0.484% | PASS |
| ca-aa2-bcu-def | StickHub | gl | 0.98812 | 0.5283 | refpair(0.9894,0.347%) >= 0.9844, <= 0.484% | FAIL |
| ca-aa2-bcu-def | trailcam_jlc | ca | 0.99927 | 0.0105 | refpair(0.9778,0.851%) >= 0.9728, <= 1.113% | PASS |
| ca-aa2-bcu-def | trailcam_jlc | gl | 0.97728 | 0.8714 | refpair(0.9778,0.851%) >= 0.9728, <= 1.113% | PASS |
| ca-aa2-bcu-def | complex_hierarchy | ca | 0.99706 | 0.0475 | refpair(0.9415,1.002%) >= 0.9365, <= 1.302% | PASS |
| ca-aa2-bcu-def | complex_hierarchy | gl | 0.94111 | 1.0061 | refpair(0.9415,1.002%) >= 0.9365, <= 1.302% | PASS |
| ca-aa2-bcu-def | carte_test | ca | 0.99761 | 0.0341 | refpair(0.8913,3.133%) >= 0.8863, <= 3.966% | PASS |
| ca-aa2-bcu-def | carte_test | gl | 0.8922 | 2.896 | refpair(0.8913,3.133%) >= 0.8863, <= 3.966% | PASS |
| ca-aa2-bcu-def | kit-dev-coldfire-xilinx_5213 | ca | 0.9965 | 0.118 | refpair(0.9144,4.168%) >= 0.9094, <= 5.260% | PASS |
| ca-aa2-bcu-def | kit-dev-coldfire-xilinx_5213 | gl | 0.91701 | 3.9039 | refpair(0.9144,4.168%) >= 0.9094, <= 5.260% | PASS |
| ca-aa2-bcu-def | RoyalBlue54L-NFC-Antenna | ca | 0.99989 | 0.0 | refpair(0.9200,0.005%) >= 0.9150, <= 0.056% | PASS |
| ca-aa2-bcu-def | RoyalBlue54L-NFC-Antenna | gl | 0.91958 | 0.0039 | refpair(0.9200,0.005%) >= 0.9150, <= 0.056% | PASS |
| ca-aa2-bcu-def | multichannel_mixer | ca | 0.99712 | 0.0897 | refpair(0.9503,1.376%) >= 0.9453, <= 1.770% | PASS |
| ca-aa2-bcu-def | multichannel_mixer | gl | 0.9491 | 1.5581 | refpair(0.9503,1.376%) >= 0.9453, <= 1.770% | PASS |
| ca-aa2-bcu-cls | interf_u | ca | 0.99718 | 0.013 | refpair(0.8751,3.421%) >= 0.8701, <= 4.326% | PASS |
| ca-aa2-bcu-cls | interf_u | gl | 0.87827 | 3.2994 | refpair(0.8751,3.421%) >= 0.8701, <= 4.326% | PASS |
| ca-aa2-bcu-cls | custom_pads_test | ca | 0.99998 | 0.0001 | refpair(0.9655,0.011%) >= 0.9605, <= 0.064% | PASS |
| ca-aa2-bcu-cls | custom_pads_test | gl | 0.96532 | 0.0092 | refpair(0.9655,0.011%) >= 0.9605, <= 0.064% | PASS |
| ca-aa2-bcu-cls | pic_programmer | ca | 0.99739 | 0.0267 | refpair(0.9323,1.848%) >= 0.9273, <= 2.360% | PASS |
| ca-aa2-bcu-cls | pic_programmer | gl | 0.93342 | 1.7476 | refpair(0.9323,1.848%) >= 0.9273, <= 2.360% | PASS |
| ca-aa2-bcu-cls | StickHub | ca | 0.99776 | 0.0433 | refpair(0.9875,0.326%) >= 0.9825, <= 0.457% | PASS |
| ca-aa2-bcu-cls | StickHub | gl | 0.9861 | 0.3128 | refpair(0.9875,0.326%) >= 0.9825, <= 0.457% | PASS |
| ca-aa2-bcu-cls | trailcam_jlc | ca | 0.99937 | 0.0132 | refpair(0.9850,0.249%) >= 0.9800, <= 0.361% | PASS |
| ca-aa2-bcu-cls | trailcam_jlc | gl | 0.98484 | 0.2387 | refpair(0.9850,0.249%) >= 0.9800, <= 0.361% | PASS |
| ca-aa2-bcu-cls | complex_hierarchy | ca | 0.99689 | 0.0256 | refpair(0.9414,0.818%) >= 0.9364, <= 1.072% | PASS |
| ca-aa2-bcu-cls | complex_hierarchy | gl | 0.94099 | 0.8191 | refpair(0.9414,0.818%) >= 0.9364, <= 1.072% | PASS |
| ca-aa2-bcu-cls | carte_test | ca | 0.99728 | 0.0071 | refpair(0.8929,2.132%) >= 0.8879, <= 2.715% | PASS |
| ca-aa2-bcu-cls | carte_test | gl | 0.89409 | 1.9674 | refpair(0.8929,2.132%) >= 0.8879, <= 2.715% | PASS |
| ca-aa2-bcu-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.99608 | 0.0649 | refpair(0.9057,3.332%) >= 0.9007, <= 4.215% | PASS |
| ca-aa2-bcu-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.91016 | 2.9979 | refpair(0.9057,3.332%) >= 0.9007, <= 4.215% | PASS |
| ca-aa2-bcu-cls | RoyalBlue54L-NFC-Antenna | ca | 0.99988 | 0.0 | refpair(0.9081,0.007%) >= 0.9031, <= 0.059% | PASS |
| ca-aa2-bcu-cls | RoyalBlue54L-NFC-Antenna | gl | 0.90757 | 0.0078 | refpair(0.9081,0.007%) >= 0.9031, <= 0.059% | PASS |
| ca-aa2-bcu-cls | multichannel_mixer | ca | 0.99686 | 0.0013 | refpair(0.9485,1.252%) >= 0.9435, <= 1.616% | PASS |
| ca-aa2-bcu-cls | multichannel_mixer | gl | 0.94709 | 1.2337 | refpair(0.9485,1.252%) >= 0.9435, <= 1.616% | PASS |

### Failing-cell evidence: the references' own cross-backend distance

For every failing cell, the same T2 metric between the two pcbnew
*reference* captures (ca ref vs gl ref) of that exact cell:

| scenario | board | ours-vs-gl (sim / aa%) | ca-ref-vs-gl-ref (sim / aa%) | envelope (sim>= / aa<=) | ref pair passes gate? |
|---|---|---|---|---|---|
| ca-aa2-fcu-def | custom_pads_test | 0.98525 / 0.2434 | 0.98668 / 0.1082 | 0.9817 / 0.185% | yes |
| ca-aa2-bcu-def | StickHub | 0.98812 / 0.5283 | 0.98937 / 0.347 | 0.9844 / 0.484% | yes |
