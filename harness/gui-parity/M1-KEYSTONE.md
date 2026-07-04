# M1 keystone: pcbui vs pcbnew 9.0.2 reference captures

- boards: 10
- T1 (cairo aa0, exact): **60/60 PASS** (gate: mismatch <= 0.05%, interior = 0, --edge-dilate 1 --channel-tol 0)
- T2 (aa2 vs both backends): **120/120 PASS** (gate: similarity >= baseline - 0.005 and aa-mismatch <= baseline x 1.25 + 0.05%; baseline = per-cell ca-ref-vs-gl-ref distance (the references' own cross-backend variance for that exact cell); fallbacks: noise-floor label, thresholds.json class)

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
| ca-aa2-fit-def | interf_u | ca | 0.99999 | 0.0 | refpair(0.8860,5.059%) >= 0.8810, <= 6.373% | PASS |
| ca-aa2-fit-def | interf_u | gl | 0.88599 | 5.0613 | refpair(0.8860,5.059%) >= 0.8810, <= 6.373% | PASS |
| ca-aa2-fit-def | custom_pads_test | ca | 0.99981 | 0.0053 | refpair(0.9657,0.378%) >= 0.9607, <= 0.523% | PASS |
| ca-aa2-fit-def | custom_pads_test | gl | 0.96544 | 0.3826 | refpair(0.9657,0.378%) >= 0.9607, <= 0.523% | PASS |
| ca-aa2-fit-def | pic_programmer | ca | 0.99994 | 0.0059 | refpair(0.9341,3.330%) >= 0.9291, <= 4.213% | PASS |
| ca-aa2-fit-def | pic_programmer | gl | 0.93396 | 3.334 | refpair(0.9341,3.330%) >= 0.9291, <= 4.213% | PASS |
| ca-aa2-fit-def | StickHub | ca | 0.99976 | 0.0011 | refpair(0.8883,0.716%) >= 0.8833, <= 0.945% | PASS |
| ca-aa2-fit-def | StickHub | gl | 0.88703 | 0.7146 | refpair(0.8883,0.716%) >= 0.8833, <= 0.945% | PASS |
| ca-aa2-fit-def | trailcam_jlc | ca | 0.99652 | 0.0036 | refpair(0.9311,2.032%) >= 0.9261, <= 2.590% | PASS |
| ca-aa2-fit-def | trailcam_jlc | gl | 0.93068 | 2.0774 | refpair(0.9311,2.032%) >= 0.9261, <= 2.590% | PASS |
| ca-aa2-fit-def | complex_hierarchy | ca | 0.99967 | 0.031 | refpair(0.9257,2.410%) >= 0.9207, <= 3.062% | PASS |
| ca-aa2-fit-def | complex_hierarchy | gl | 0.92532 | 2.4394 | refpair(0.9257,2.410%) >= 0.9207, <= 3.062% | PASS |
| ca-aa2-fit-def | carte_test | ca | 0.99998 | 0.0 | refpair(0.8987,4.489%) >= 0.8937, <= 5.661% | PASS |
| ca-aa2-fit-def | carte_test | gl | 0.8986 | 4.4928 | refpair(0.8987,4.489%) >= 0.8937, <= 5.661% | PASS |
| ca-aa2-fit-def | kit-dev-coldfire-xilinx_5213 | ca | 0.99996 | 0.0 | refpair(0.9131,5.345%) >= 0.9081, <= 6.731% | PASS |
| ca-aa2-fit-def | kit-dev-coldfire-xilinx_5213 | gl | 0.91302 | 5.33 | refpair(0.9131,5.345%) >= 0.9081, <= 6.731% | PASS |
| ca-aa2-fit-def | RoyalBlue54L-NFC-Antenna | ca | 0.99938 | 0.0129 | refpair(0.9934,0.021%) >= 0.9884, <= 0.077% | PASS |
| ca-aa2-fit-def | RoyalBlue54L-NFC-Antenna | gl | 0.99268 | 0.0495 | refpair(0.9934,0.021%) >= 0.9884, <= 0.077% | PASS |
| ca-aa2-fit-def | multichannel_mixer | ca | 0.99998 | 0.0 | refpair(0.9426,1.853%) >= 0.9376, <= 2.366% | PASS |
| ca-aa2-fit-def | multichannel_mixer | gl | 0.94249 | 1.8523 | refpair(0.9426,1.853%) >= 0.9376, <= 2.366% | PASS |
| ca-aa2-fit-cls | interf_u | ca | 0.99998 | 0.0 | refpair(0.8898,3.788%) >= 0.8848, <= 4.784% | PASS |
| ca-aa2-fit-cls | interf_u | gl | 0.88974 | 3.7875 | refpair(0.8898,3.788%) >= 0.8848, <= 4.784% | PASS |
| ca-aa2-fit-cls | custom_pads_test | ca | 0.99981 | 0.0041 | refpair(0.9610,0.267%) >= 0.9560, <= 0.384% | PASS |
| ca-aa2-fit-cls | custom_pads_test | gl | 0.96069 | 0.2712 | refpair(0.9610,0.267%) >= 0.9560, <= 0.384% | PASS |
| ca-aa2-fit-cls | pic_programmer | ca | 0.99994 | 0.0039 | refpair(0.9337,2.838%) >= 0.9287, <= 3.598% | PASS |
| ca-aa2-fit-cls | pic_programmer | gl | 0.9335 | 2.8722 | refpair(0.9337,2.838%) >= 0.9287, <= 3.598% | PASS |
| ca-aa2-fit-cls | StickHub | ca | 0.99981 | 0.0004 | refpair(0.8732,0.704%) >= 0.8682, <= 0.930% | PASS |
| ca-aa2-fit-cls | StickHub | gl | 0.87154 | 0.703 | refpair(0.8732,0.704%) >= 0.8682, <= 0.930% | PASS |
| ca-aa2-fit-cls | trailcam_jlc | ca | 0.99748 | 0.2277 | refpair(0.9399,1.415%) >= 0.9349, <= 1.819% | PASS |
| ca-aa2-fit-cls | trailcam_jlc | gl | 0.94132 | 1.4067 | refpair(0.9399,1.415%) >= 0.9349, <= 1.819% | PASS |
| ca-aa2-fit-cls | complex_hierarchy | ca | 0.99972 | 0.0233 | refpair(0.9298,2.198%) >= 0.9248, <= 2.797% | PASS |
| ca-aa2-fit-cls | complex_hierarchy | gl | 0.92944 | 2.215 | refpair(0.9298,2.198%) >= 0.9248, <= 2.797% | PASS |
| ca-aa2-fit-cls | carte_test | ca | 0.99999 | 0.0 | refpair(0.8999,3.302%) >= 0.8949, <= 4.178% | PASS |
| ca-aa2-fit-cls | carte_test | gl | 0.89979 | 3.3087 | refpair(0.8999,3.302%) >= 0.8949, <= 4.178% | PASS |
| ca-aa2-fit-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.99995 | 0.0 | refpair(0.9085,5.084%) >= 0.9035, <= 6.405% | PASS |
| ca-aa2-fit-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.90837 | 5.0791 | refpair(0.9085,5.084%) >= 0.9035, <= 6.405% | PASS |
| ca-aa2-fit-cls | RoyalBlue54L-NFC-Antenna | ca | 0.99936 | 0.0129 | refpair(0.9927,0.018%) >= 0.9877, <= 0.073% | PASS |
| ca-aa2-fit-cls | RoyalBlue54L-NFC-Antenna | gl | 0.99192 | 0.0467 | refpair(0.9927,0.018%) >= 0.9877, <= 0.073% | PASS |
| ca-aa2-fit-cls | multichannel_mixer | ca | 0.99999 | 0.0 | refpair(0.9392,1.532%) >= 0.9342, <= 1.966% | PASS |
| ca-aa2-fit-cls | multichannel_mixer | gl | 0.93904 | 1.5318 | refpair(0.9392,1.532%) >= 0.9342, <= 1.966% | PASS |
| ca-aa2-fcu-def | interf_u | ca | 0.99998 | 0.0 | refpair(0.8618,4.357%) >= 0.8568, <= 5.496% | PASS |
| ca-aa2-fcu-def | interf_u | gl | 0.8617 | 4.357 | refpair(0.8618,4.357%) >= 0.8568, <= 5.496% | PASS |
| ca-aa2-fcu-def | custom_pads_test | ca | 0.99979 | 0.0051 | refpair(0.9867,0.108%) >= 0.9817, <= 0.185% | PASS |
| ca-aa2-fcu-def | custom_pads_test | gl | 0.98638 | 0.1128 | refpair(0.9867,0.108%) >= 0.9817, <= 0.185% | PASS |
| ca-aa2-fcu-def | pic_programmer | ca | 0.99991 | 0.0027 | refpair(0.9385,2.073%) >= 0.9335, <= 2.641% | PASS |
| ca-aa2-fcu-def | pic_programmer | gl | 0.9382 | 2.0754 | refpair(0.9385,2.073%) >= 0.9335, <= 2.641% | PASS |
| ca-aa2-fcu-def | StickHub | ca | 0.99978 | 0.0 | refpair(0.8806,0.340%) >= 0.8756, <= 0.475% | PASS |
| ca-aa2-fcu-def | StickHub | gl | 0.87897 | 0.3372 | refpair(0.8806,0.340%) >= 0.8756, <= 0.475% | PASS |
| ca-aa2-fcu-def | trailcam_jlc | ca | 0.99997 | 0.0 | refpair(0.9558,0.968%) >= 0.9508, <= 1.260% | PASS |
| ca-aa2-fcu-def | trailcam_jlc | gl | 0.95565 | 0.9678 | refpair(0.9558,0.968%) >= 0.9508, <= 1.260% | PASS |
| ca-aa2-fcu-def | complex_hierarchy | ca | 0.99896 | 0.0144 | refpair(0.9384,0.869%) >= 0.9334, <= 1.137% | PASS |
| ca-aa2-fcu-def | complex_hierarchy | gl | 0.93729 | 0.8829 | refpair(0.9384,0.869%) >= 0.9334, <= 1.137% | PASS |
| ca-aa2-fcu-def | carte_test | ca | 0.99998 | 0.0 | refpair(0.9177,2.886%) >= 0.9127, <= 3.658% | PASS |
| ca-aa2-fcu-def | carte_test | gl | 0.91758 | 2.885 | refpair(0.9177,2.886%) >= 0.9127, <= 3.658% | PASS |
| ca-aa2-fcu-def | kit-dev-coldfire-xilinx_5213 | ca | 0.99996 | 0.0 | refpair(0.9311,2.764%) >= 0.9261, <= 3.505% | PASS |
| ca-aa2-fcu-def | kit-dev-coldfire-xilinx_5213 | gl | 0.93094 | 2.759 | refpair(0.9311,2.764%) >= 0.9261, <= 3.505% | PASS |
| ca-aa2-fcu-def | RoyalBlue54L-NFC-Antenna | ca | 0.99999 | 0.0 | refpair(0.9980,0.003%) >= 0.9930, <= 0.054% | PASS |
| ca-aa2-fcu-def | RoyalBlue54L-NFC-Antenna | gl | 0.998 | 0.0031 | refpair(0.9980,0.003%) >= 0.9930, <= 0.054% | PASS |
| ca-aa2-fcu-def | multichannel_mixer | ca | 0.99997 | 0.0 | refpair(0.9516,1.224%) >= 0.9466, <= 1.580% | PASS |
| ca-aa2-fcu-def | multichannel_mixer | gl | 0.95146 | 1.225 | refpair(0.9516,1.224%) >= 0.9466, <= 1.580% | PASS |
| ca-aa2-fcu-cls | interf_u | ca | 0.99999 | 0.0 | refpair(0.8702,2.836%) >= 0.8652, <= 3.595% | PASS |
| ca-aa2-fcu-cls | interf_u | gl | 0.87011 | 2.8365 | refpair(0.8702,2.836%) >= 0.8652, <= 3.595% | PASS |
| ca-aa2-fcu-cls | custom_pads_test | ca | 0.99979 | 0.0037 | refpair(0.9870,0.028%) >= 0.9820, <= 0.085% | PASS |
| ca-aa2-fcu-cls | custom_pads_test | gl | 0.98668 | 0.0313 | refpair(0.9870,0.028%) >= 0.9820, <= 0.085% | PASS |
| ca-aa2-fcu-cls | pic_programmer | ca | 0.9999 | 0.0016 | refpair(0.9359,1.660%) >= 0.9309, <= 2.125% | PASS |
| ca-aa2-fcu-cls | pic_programmer | gl | 0.9356 | 1.6894 | refpair(0.9359,1.660%) >= 0.9309, <= 2.125% | PASS |
| ca-aa2-fcu-cls | StickHub | ca | 0.99977 | 0.0 | refpair(0.8635,0.352%) >= 0.8585, <= 0.490% | PASS |
| ca-aa2-fcu-cls | StickHub | gl | 0.86134 | 0.35 | refpair(0.8635,0.352%) >= 0.8585, <= 0.490% | PASS |
| ca-aa2-fcu-cls | trailcam_jlc | ca | 0.99998 | 0.0 | refpair(0.9698,0.391%) >= 0.9648, <= 0.539% | PASS |
| ca-aa2-fcu-cls | trailcam_jlc | gl | 0.96964 | 0.3911 | refpair(0.9698,0.391%) >= 0.9648, <= 0.539% | PASS |
| ca-aa2-fcu-cls | complex_hierarchy | ca | 0.99896 | 0.0105 | refpair(0.9385,0.720%) >= 0.9335, <= 0.949% | PASS |
| ca-aa2-fcu-cls | complex_hierarchy | gl | 0.9373 | 0.7294 | refpair(0.9385,0.720%) >= 0.9335, <= 0.949% | PASS |
| ca-aa2-fcu-cls | carte_test | ca | 0.99999 | 0.0 | refpair(0.9199,1.720%) >= 0.9149, <= 2.200% | PASS |
| ca-aa2-fcu-cls | carte_test | gl | 0.91973 | 1.718 | refpair(0.9199,1.720%) >= 0.9149, <= 2.200% | PASS |
| ca-aa2-fcu-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.99998 | 0.0 | refpair(0.9205,2.100%) >= 0.9155, <= 2.675% | PASS |
| ca-aa2-fcu-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.9203 | 2.0969 | refpair(0.9205,2.100%) >= 0.9155, <= 2.675% | PASS |
| ca-aa2-fcu-cls | RoyalBlue54L-NFC-Antenna | ca | 1.0 | 0.0 | refpair(0.9974,0.003%) >= 0.9924, <= 0.054% | PASS |
| ca-aa2-fcu-cls | RoyalBlue54L-NFC-Antenna | gl | 0.9973 | 0.0033 | refpair(0.9974,0.003%) >= 0.9924, <= 0.054% | PASS |
| ca-aa2-fcu-cls | multichannel_mixer | ca | 0.99998 | 0.0 | refpair(0.9507,0.955%) >= 0.9457, <= 1.243% | PASS |
| ca-aa2-fcu-cls | multichannel_mixer | gl | 0.95058 | 0.9551 | refpair(0.9507,0.955%) >= 0.9457, <= 1.243% | PASS |
| ca-aa2-bcu-def | interf_u | ca | 0.99999 | 0.0 | refpair(0.8747,4.680%) >= 0.8697, <= 5.900% | PASS |
| ca-aa2-bcu-def | interf_u | gl | 0.87463 | 4.6814 | refpair(0.8747,4.680%) >= 0.8697, <= 5.900% | PASS |
| ca-aa2-bcu-def | custom_pads_test | ca | 0.99995 | 0.0 | refpair(0.9722,0.013%) >= 0.9672, <= 0.066% | PASS |
| ca-aa2-bcu-def | custom_pads_test | gl | 0.97164 | 0.0126 | refpair(0.9722,0.013%) >= 0.9672, <= 0.066% | PASS |
| ca-aa2-bcu-def | pic_programmer | ca | 0.9998 | 0.0063 | refpair(0.9349,2.271%) >= 0.9299, <= 2.889% | PASS |
| ca-aa2-bcu-def | pic_programmer | gl | 0.93461 | 2.2746 | refpair(0.9349,2.271%) >= 0.9299, <= 2.889% | PASS |
| ca-aa2-bcu-def | StickHub | ca | 0.99997 | 0.0012 | refpair(0.9894,0.347%) >= 0.9844, <= 0.484% | PASS |
| ca-aa2-bcu-def | StickHub | gl | 0.98932 | 0.3475 | refpair(0.9894,0.347%) >= 0.9844, <= 0.484% | PASS |
| ca-aa2-bcu-def | trailcam_jlc | ca | 0.99997 | 0.0 | refpair(0.9778,0.851%) >= 0.9728, <= 1.113% | PASS |
| ca-aa2-bcu-def | trailcam_jlc | gl | 0.97769 | 0.8513 | refpair(0.9778,0.851%) >= 0.9728, <= 1.113% | PASS |
| ca-aa2-bcu-def | complex_hierarchy | ca | 0.99922 | 0.0244 | refpair(0.9415,1.002%) >= 0.9365, <= 1.302% | PASS |
| ca-aa2-bcu-def | complex_hierarchy | gl | 0.94069 | 1.0261 | refpair(0.9415,1.002%) >= 0.9365, <= 1.302% | PASS |
| ca-aa2-bcu-def | carte_test | ca | 0.99998 | 0.0 | refpair(0.8913,3.133%) >= 0.8863, <= 3.966% | PASS |
| ca-aa2-bcu-def | carte_test | gl | 0.8912 | 3.1382 | refpair(0.8913,3.133%) >= 0.8863, <= 3.966% | PASS |
| ca-aa2-bcu-def | kit-dev-coldfire-xilinx_5213 | ca | 0.99997 | 0.0 | refpair(0.9144,4.168%) >= 0.9094, <= 5.260% | PASS |
| ca-aa2-bcu-def | kit-dev-coldfire-xilinx_5213 | gl | 0.91423 | 4.1674 | refpair(0.9144,4.168%) >= 0.9094, <= 5.260% | PASS |
| ca-aa2-bcu-def | RoyalBlue54L-NFC-Antenna | ca | 0.99985 | 0.0 | refpair(0.9200,0.005%) >= 0.9150, <= 0.056% | PASS |
| ca-aa2-bcu-def | RoyalBlue54L-NFC-Antenna | gl | 0.91878 | 0.005 | refpair(0.9200,0.005%) >= 0.9150, <= 0.056% | PASS |
| ca-aa2-bcu-def | multichannel_mixer | ca | 0.99998 | 0.0 | refpair(0.9503,1.376%) >= 0.9453, <= 1.770% | PASS |
| ca-aa2-bcu-def | multichannel_mixer | gl | 0.95025 | 1.376 | refpair(0.9503,1.376%) >= 0.9453, <= 1.770% | PASS |
| ca-aa2-bcu-cls | interf_u | ca | 0.99999 | 0.0 | refpair(0.8751,3.421%) >= 0.8701, <= 4.326% | PASS |
| ca-aa2-bcu-cls | interf_u | gl | 0.87504 | 3.421 | refpair(0.8751,3.421%) >= 0.8701, <= 4.326% | PASS |
| ca-aa2-bcu-cls | custom_pads_test | ca | 0.99994 | 0.0 | refpair(0.9655,0.011%) >= 0.9605, <= 0.064% | PASS |
| ca-aa2-bcu-cls | custom_pads_test | gl | 0.96474 | 0.0106 | refpair(0.9655,0.011%) >= 0.9605, <= 0.064% | PASS |
| ca-aa2-bcu-cls | pic_programmer | ca | 0.9998 | 0.0041 | refpair(0.9323,1.848%) >= 0.9273, <= 2.360% | PASS |
| ca-aa2-bcu-cls | pic_programmer | gl | 0.93197 | 1.8476 | refpair(0.9323,1.848%) >= 0.9273, <= 2.360% | PASS |
| ca-aa2-bcu-cls | StickHub | ca | 0.99997 | 0.0006 | refpair(0.9875,0.326%) >= 0.9825, <= 0.457% | PASS |
| ca-aa2-bcu-cls | StickHub | gl | 0.98742 | 0.3259 | refpair(0.9875,0.326%) >= 0.9825, <= 0.457% | PASS |
| ca-aa2-bcu-cls | trailcam_jlc | ca | 0.99998 | 0.0 | refpair(0.9850,0.249%) >= 0.9800, <= 0.361% | PASS |
| ca-aa2-bcu-cls | trailcam_jlc | gl | 0.98485 | 0.249 | refpair(0.9850,0.249%) >= 0.9800, <= 0.361% | PASS |
| ca-aa2-bcu-cls | complex_hierarchy | ca | 0.99919 | 0.0186 | refpair(0.9414,0.818%) >= 0.9364, <= 1.072% | PASS |
| ca-aa2-bcu-cls | complex_hierarchy | gl | 0.94056 | 0.8352 | refpair(0.9414,0.818%) >= 0.9364, <= 1.072% | PASS |
| ca-aa2-bcu-cls | carte_test | ca | 0.99998 | 0.0 | refpair(0.8929,2.132%) >= 0.8879, <= 2.715% | PASS |
| ca-aa2-bcu-cls | carte_test | gl | 0.89276 | 2.1333 | refpair(0.8929,2.132%) >= 0.8879, <= 2.715% | PASS |
| ca-aa2-bcu-cls | kit-dev-coldfire-xilinx_5213 | ca | 0.99998 | 0.0 | refpair(0.9057,3.332%) >= 0.9007, <= 4.215% | PASS |
| ca-aa2-bcu-cls | kit-dev-coldfire-xilinx_5213 | gl | 0.90559 | 3.3317 | refpair(0.9057,3.332%) >= 0.9007, <= 4.215% | PASS |
| ca-aa2-bcu-cls | RoyalBlue54L-NFC-Antenna | ca | 0.99984 | 0.0 | refpair(0.9081,0.007%) >= 0.9031, <= 0.059% | PASS |
| ca-aa2-bcu-cls | RoyalBlue54L-NFC-Antenna | gl | 0.90651 | 0.0074 | refpair(0.9081,0.007%) >= 0.9031, <= 0.059% | PASS |
| ca-aa2-bcu-cls | multichannel_mixer | ca | 0.99999 | 0.0 | refpair(0.9485,1.252%) >= 0.9435, <= 1.616% | PASS |
| ca-aa2-bcu-cls | multichannel_mixer | gl | 0.94839 | 1.2524 | refpair(0.9485,1.252%) >= 0.9435, <= 1.616% | PASS |
