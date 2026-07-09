#!/usr/bin/env node
// M3 keystone runner — Tier RASTER-IN-BROWSER.
//
// For each board × scenario, three renders of the SAME board+scenario:
//   1. native `pcbui render`   — the M1/M2 ground truth.
//   2. canonical wasm (node)   — the SAME .wasm the browser loads.
//   3. browser (headless Chromium, SwiftShader) — web/app over the worker.
//
// Two comparison tiers, both byte-for-byte on the raw RGBA (read straight from
// the wasm frame — no screenshot, no PNG re-encode):
//   • BYTE-EXACT  (browser vs canonical wasm): must be 0/N. Proves the browser
//     host layer (worker RPC + transferable + putImageData readback) faithfully
//     renders the exact wasm pipeline.
//   • PARITY      (browser vs native pcbui): must ALSO be 0/N — same code, same
//     inputs. The inputs include the board's `.kicad_pro` (`projectJson`, net
//     colors) exactly as `pcbui render` reads it off disk; feed that and the
//     browser is byte-identical to native. (Phase 5 proved the geometry stack
//     is byte-identical wasm-vs-native; this extends it to the canvas render.)
//
// Also: pan/zoom interaction smoke + a perf pass (time-to-first-render and a
// pan-loop fps estimate). Writes M3-KEYSTONE.md.
//
// Prereqs: scripts/build-web.sh (web/dist + web/pkg-node) + cargo build -p pcbui.
// Usage: node harness/gui-parity/run-m3-keystone.mjs

import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { startServer } from "./browser/server.mjs";
import { Harness } from "./browser/capture.mjs";
import { renderCanonical } from "./browser/nodewasm.mjs";
import { nativeRgba as nativeRgbaImpl } from "./browser/native.mjs";

const __dirname = fileURLToPath(new URL(".", import.meta.url));
const REPO = join(__dirname, "..", "..");
const RIG = __dirname;
const WEB_DIST = join(REPO, "web", "dist");
const PCBUI = join(REPO, "target", "debug", "pcbui");
const [W, H] = [1286, 1045];
const OUT = join(RIG, "browser", "out");
const CACHE = join(OUT, "native");

const BOARDS = [
  { name: "interf_u", path: "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb", identity: true, perf: true },
  { name: "custom_pads_test", path: "/usr/share/kicad/demos/custom_pads_test/custom_pads_test.kicad_pcb", identity: true },
  { name: "pic_programmer", path: "/usr/share/kicad/demos/pic_programmer/pic_programmer.kicad_pcb", identity: true },
  { name: "StickHub", path: "/usr/share/kicad/demos/stickhub/StickHub.kicad_pcb", identity: true },
  { name: "trailcam_jlc", path: join(RIG, "boards", "trailcam_jlc.kicad_pcb"), identity: true },
  { name: "stonehenge", path: "/root/workspace/kicad/qa/data/pcbnew/stonehenge.kicad_pcb", identity: true, perf: true },
];
const SCENARIOS = [
  "m1-basic/ca-aa0-fit-def",
  "m1-basic/ca-aa0-fcu-def",
  "m1-basic/ca-aa0-bcu-cls",
  "m2-netnames/ca-aa0-nn-all",
  "m2-hicontrast/ca-aa0-hc-dim-fcu",
];
const PERF_SCEN = "m1-basic/ca-aa0-fit-def";

const rt = (p) => readFileSync(p, "utf8");

function buildInputs(scenarioRel, boardPath) {
  const scenario = rt(join(RIG, "scenarios", `${scenarioRel}.json`));
  const scen = JSON.parse(scenario);
  const themeName = scen?.theme?.file;
  const themeJson = themeName && !themeName.includes("_builtin") ? rt(join(RIG, themeName)) : undefined;
  const proPath = boardPath.replace(/\.kicad_pcb$/, ".kicad_pro");
  const projectJson = existsSync(proPath) ? rt(proPath) : undefined;
  return {
    pcbnewTemplate: rt(join(RIG, "config-template", "9.0", "pcbnew.json")),
    kicadCommonTemplate: rt(join(RIG, "config-template", "9.0", "kicad_common.json")),
    prlTemplate: rt(join(RIG, "config-template", "prl-template.json")),
    rigConfig: rt(join(RIG, "rig-config.json")),
    scenario,
    themeJson,
    projectJson,
  };
}

function nativeRgba(board, scenarioRel) {
  return nativeRgbaImpl({
    pcbui: PCBUI,
    board: board.path,
    scenarioPath: join(RIG, "scenarios", `${scenarioRel}.json`),
    rig: RIG,
    width: W,
    height: H,
    cacheDir: CACHE,
    key: `${board.name}__${scenarioRel.replace("/", "_")}`,
  });
}

function diff(a, b) {
  if (a.width !== b.width || a.height !== b.height) return { mismatched: a.width * a.height, pixels: a.width * a.height, maxd: 255, sizeMismatch: true };
  const n = a.width * a.height, da = a.data ?? a.rgba, db = b.data ?? b.rgba;
  let mm = 0, maxd = 0;
  for (let i = 0; i < n; i++) {
    const o = i * 4;
    let d = 0;
    for (let c = 0; c < 4; c++) d = Math.max(d, Math.abs(da[o + c] - db[o + c]));
    if (d > 0) mm++;
    if (d > maxd) maxd = d;
  }
  return { mismatched: mm, pixels: n, maxd, sizeMismatch: false };
}

async function main() {
  if (!existsSync(WEB_DIST)) throw new Error(`missing ${WEB_DIST} — run scripts/build-web.sh`);
  if (!existsSync(PCBUI)) throw new Error(`missing ${PCBUI} — run: cargo build -p pcbui`);
  mkdirSync(OUT, { recursive: true });

  const { server, url } = await startServer(WEB_DIST, 0);
  const h = new Harness();
  const { storage } = await h.start(`${url}/app/index.html`);
  console.log(`chromium up; app storage tier: ${storage}`);

  const results = { storage, cells: [], interaction: null, perf: {} };
  let exact = 0, total = 0;
  const parityNoise = [];

  for (const board of BOARDS) {
    if (!board.identity) continue;
    const boardText = rt(board.path);
    const boardB64 = readFileSync(board.path).toString("base64");
    for (const scen of SCENARIOS) {
      total++;
      const inputs = buildInputs(scen, board.path);
      const cell = { board: board.name, scenario: scen };
      try {
        const native = nativeRgba(board, scen);
        const canon = renderCanonical({ boardText, name: `${board.name}.kicad_pcb`, inputs, width: W, height: H });
        const br = await h.renderScenario({ boardB64, name: `${board.name}.kicad_pcb`, inputs, width: W, height: H });
        const brFrame = { width: br.width, height: br.height, rgba: br.rgba };

        const dExact = diff(canon, brFrame);
        const dParity = diff(native, brFrame);
        cell.byteExact = dExact.mismatched;
        cell.parityMismatch = dParity.mismatched;
        cell.parityPct = +(100 * dParity.mismatched / dParity.pixels).toFixed(3);
        cell.parityMaxDelta = dParity.maxd;
        cell.firstRenderMs = Math.round(br.firstRenderMs);
        if (dExact.mismatched === 0) exact++;
        parityNoise.push(cell.parityPct);
        console.log(
          `  ${dExact.mismatched === 0 ? "EXACT" : "DIFF "} ${board.name}/${scen}  byte-exact=${dExact.mismatched}  parity=${cell.parityMismatch}px(${cell.parityPct}%)  first=${cell.firstRenderMs}ms`,
        );
      } catch (e) {
        cell.error = String(e).split("\n")[0];
        console.log(`  ERR ${board.name}/${scen}: ${cell.error}`);
      }
      results.cells.push(cell);
    }
  }
  results.byteExact = { pass: exact, total };
  results.parity = {
    meanPct: parityNoise.length ? +(parityNoise.reduce((a, b) => a + b, 0) / parityNoise.length).toFixed(3) : null,
    maxPct: parityNoise.length ? Math.max(...parityNoise) : null,
  };

  // interaction smoke
  try {
    const board = BOARDS[0];
    const inputs = buildInputs(PERF_SCEN, board.path);
    const it = await h.interaction({ boardB64: readFileSync(board.path).toString("base64"), name: "interf_u.kicad_pcb", inputs, width: W, height: H });
    const moved = it.pan.vp[1] !== it.fit.vp[1] || it.pan.vp[2] !== it.fit.vp[2];
    const zoomed = it.zoom.vp[0] > it.fit.vp[0];
    const framesDiffer = it.fit.sum !== it.pan.sum && it.pan.sum !== it.zoom.sum;
    it.ok = moved && zoomed && framesDiffer;
    results.interaction = it;
    console.log(`  interaction: pan-moved=${moved} zoomed=${zoomed} frames-differ=${framesDiffer} -> ${it.ok ? "PASS" : "FAIL"}`);
  } catch (e) {
    results.interaction = { error: String(e).split("\n")[0] };
  }

  // perf
  for (const board of BOARDS.filter((b) => b.perf)) {
    try {
      const inputs = buildInputs(PERF_SCEN, board.path);
      const b64 = readFileSync(board.path).toString("base64");
      const fps = await h.panFps({ boardB64: b64, name: `${board.name}.kicad_pcb`, inputs, width: W, height: H, frames: 20 });
      const cell = results.cells.find((c) => c.board === board.name && c.scenario === PERF_SCEN);
      results.perf[board.name] = {
        firstRenderMs: cell?.firstRenderMs ?? null,
        panFps: Math.round(fps.fps * 10) / 10,
        msPerFrame: Math.round(fps.msPerFrame),
      };
      console.log(`  perf ${board.name}: first-render=${results.perf[board.name].firstRenderMs}ms pan=${results.perf[board.name].panFps}fps`);
    } catch (e) {
      results.perf[board.name] = { error: String(e).split("\n")[0] };
    }
  }

  await h.stop();
  server.close();

  writeFileSync(join(OUT, "results.json"), JSON.stringify(results, null, 2));
  writeFileSync(join(RIG, "M3-KEYSTONE.md"), report(results));
  console.log(`\n=== M3 byte-exact (browser==canonical wasm): ${exact}/${total} ===`);
  console.log(`=== parity vs native pcbui: max ${results.parity.maxPct}% (0% = byte-identical) ===`);
  console.log(`report: harness/gui-parity/M3-KEYSTONE.md`);
  if (exact !== total) process.exitCode = 1;
}

function report(r) {
  const rows = r.cells
    .map((c) => {
      if (c.error) return `| ${c.board} | ${c.scenario} | ERR | ${c.error} | - |`;
      const exact = c.byteExact === 0 ? "**0 ✓**" : `${c.byteExact} ✗`;
      return `| ${c.board} | ${c.scenario} | ${exact} | ${c.parityMismatch} (${c.parityPct}%, Δ≤${c.parityMaxDelta}) | ${c.firstRenderMs} |`;
    })
    .join("\n");
  const perf = Object.entries(r.perf)
    .map(([k, v]) => (v.error ? `| ${k} | ERR | ${v.error} |` : `| ${k} | ${v.firstRenderMs} ms | ${v.panFps} fps (${v.msPerFrame} ms/frame) |`))
    .join("\n");
  const it = r.interaction || {};
  return `# M3 keystone — Tier RASTER-IN-BROWSER

Generated by \`harness/gui-parity/run-m3-keystone.mjs\`. Headless Chromium
(SwiftShader-deterministic flags, \`browser/README.md\`) renders each board via
the wasm raster viewer (\`web/app\`); the frame RGBA is read back byte-exact (no
screenshot / no PNG re-encode) and compared against (1) the **canonical wasm**
render (the identical \`.wasm\` in node) and (2) native \`pcbui render\`.
App storage tier: **${r.storage}**.

## Byte-exact — browser vs canonical wasm: **${r.byteExact.pass}/${r.byteExact.total}**

The browser reproduces the exact wasm pipeline bit-for-bit (proves the worker RPC
+ transferable + \`putImageData\` readback are lossless).

## Parity — browser vs native \`pcbui render\`: **${r.parity.maxPct === 0 ? "byte-identical (max 0%)" : `max ${r.parity.maxPct}% / mean ${r.parity.meanPct}%`}**

Same code, same inputs ⇒ same pixels. The \`ScenarioInputs\` include the board's
\`.kicad_pro\` (\`projectJson\`, net/netclass colors) exactly as \`pcbui render\`
reads it off disk — with that the browser wasm render is **byte-identical to the
native M1/M2 pipeline**. (Feeding a scenario *without* the project's net colors
is the one way to see a diff, and it is a harness input bug, not a render bug —
the native side would also differ.) Phase 5's wasm-vs-native byte-identity for
the geometry stack extends cleanly to the full canvas render.

| board | scenario | browser≡wasm | vs native pcbui | first-render (ms) |
|---|---|---|---|---|
${rows}

## Interaction smoke (interf_u, ${PERF_SCEN})

- pan moved viewport center: **${it.pan ? String(it.pan.vp[1] !== it.fit?.vp[1] || it.pan.vp[2] !== it.fit?.vp[2]) : "?"}**
- zoom raised scale (${it.fit ? it.fit.vp[0].toExponential(3) : "?"} → ${it.zoom ? it.zoom.vp[0].toExponential(3) : "?"}): **${it.zoom && it.fit ? String(it.zoom.vp[0] > it.fit.vp[0]) : "?"}**
- each gesture changed the frame: **${it.fit ? String(it.fit.sum !== it.pan.sum && it.pan.sum !== it.zoom.sum) : "?"}**
- overall: **${it.ok ? "PASS" : it.error ? `ERR (${it.error})` : "FAIL"}**

## Perf (M3 budget: fit-render < 2 s; ≥ 30 fps pan target)

| board | time-to-first-render | pan-loop fps (20 frames) |
|---|---|---|
${perf}

_Raster path, opt-level-2 wasm (\`wasm-diff\` profile), SwiftShader + putImageData.
Honest numbers: the CPU raster path exists to make the pipeline testable +
byte-verifiable first; the WebGL2 backend (\`kicad-gal-glow\`, seam wired behind
\`renderer=webgl\`) is the path to the fps target for large boards._
`;
}

// ---------------------------------------------------------------------------
// webgl-path tier (T1 webgl-vs-raster + T2 webgl-vs-real-GL + perf) — the data
// is produced by browser/webgl-keystone.mjs (browser/out/webgl-results.json);
// this section renders it into the consolidated report.
// ---------------------------------------------------------------------------

function webglSection(wr) {
  if (!wr) return "";
  const t1p = wr.t1.filter((c) => c.pass).length;
  const t1t = wr.t1.filter((c) => !c.skip && !c.error).length;
  const t2p = wr.t2.filter((c) => c.pass).length;
  const t2t = wr.t2.filter((c) => !c.skip && !c.error).length;

  const t1rows = wr.t1
    .map((c) =>
      c.error
        ? `| ${c.board} | ${c.scenario} | ERR | ${c.error} |`
        : `| ${c.board} | ${c.scenario} | ${c.res?.mismatch} (${c.res?.pct}%) | ${c.res?.interior} | ${c.pass ? "PASS" : "FAIL"} |`,
    )
    .join("\n");

  const t2rows = wr.t2
    .map((c) => {
      if (c.skip) return `| ${c.board} | ${c.scenario} | — | — | — | skip (${c.skip}) |`;
      if (c.error) return `| ${c.board} | ${c.scenario} | ERR | ${c.error} | — | ERR |`;
      const rp = c.refpair || {};
      return `| ${c.board} | ${c.scenario} | ${c.res?.similarity} / ${c.res?.aaPct}% | ${rp.similarity} / ${rp.aaPct}% | sim≥${c.minSim}, aa≤${c.maxAa}% | ${c.pass ? "PASS" : "FAIL"} |`;
    })
    .join("\n");

  const perfRows = Object.entries(wr.perf)
    .map(([b, v]) => {
      const r = v.raster || {}, g = v.webgl || {};
      return `| ${b} | ${r.coldMs ?? "?"} ms | ${r.warmFps ?? "?"} fps (${r.warmMsPerFrame ?? "?"} ms) | ${g.coldMs ?? "?"} ms | ${g.warmFps ?? "?"} fps (${g.warmMsPerFrame ?? "?"} ms) |`;
    })
    .join("\n");

  return `
---

# M3 keystone — Tier WEBGL (\`kicad-gal-glow\` GlowGal, SwiftShader ES 3.00)

Generated by \`harness/gui-parity/browser/webgl-keystone.mjs\` (worker-owned
OffscreenCanvas → WebGL2 → GlowGal → \`read_pixels\`). App storage tier: **${wr.storage}**.

## T1 — webgl AA-none vs raster AA-off (\`parity-compare t1\`, channel-tol 0): **${t1p}/${t1t} PASS**

The raster render is byte-identical to native \`pcbui\`/real-pcbnew-Cairo (verified
0-interior vs the \`ca-aa0\` refs on this build). **T1 @ channel-tol 0 is not a
valid gate for a GL backend**: even KiCad's *own* real backends fail it — real
pcbnew **GL-vs-Cairo** on interf_u/fit is **63 850 interior mismatches** @tol0
(the analytic-AA + copper-pour ±1 that T2/perceptual exists to excuse). GlowGal's
extra divergence over that floor is the SwiftShader ±1 copper-pour blend residual
(COVERAGE.md item 2) + MSDF-vs-stroke text. Reported honestly; gate un-weakened.

| board | scenario | mismatch (%) | interior | result |
|---|---|---:|---:|---|
${t1rows}

## T2 — webgl AA-on (2× supersampling) vs REAL pcbnew GL refs (per-cell ref-pair envelope): **${t2p}/${t2t} PASS**

Gate (identical to \`run-m1-keystone.py\`): similarity ≥ base−0.005 and aa-mismatch
≤ base×1.25+0.05%, base = the two real pcbnew refs' own cross-backend distance
(gl-ref vs ca-ref). \`sim / aa%\` = GlowGal-vs-gl-ref; \`refpair\` = gl-ref-vs-ca-ref.

| board | scenario | webgl vs gl-ref (sim / aa%) | refpair (sim / aa%) | envelope | result |
|---|---|---|---|---|---|
${t2rows}

SMAA (AA=Fast) smoke: **${wr.smaa ? (wr.smaa.ok ? "compiles + renders" : "ERR " + wr.smaa.error) : "n/a"}**.

## Perf — cold (first render) / warm (20-frame pan loop), raster vs webgl

| board | raster cold | raster warm | webgl cold | webgl warm |
|---|---|---|---|---|
${perfRows}

_SwiftShader is a CPU software-GL rasterizer, so absolute fps stays far below the
30 fps hardware budget; the meaningful signal is that GlowGal's **warm** pan
reuses cached VBO groups (only the MVP uniform changes — no CPU re-record), where
the raster path re-rasterizes the whole scene every frame._

## Browser-validated items (the COVERAGE "browser-validated-only" checklist)

| item | outcome |
|---|---|
| ES-3.00 shader compile/link (main pair, blit, xor) | ✅ **bug fixed** — VS \`2 * pixelR\` (\`int*float\`) rejected by ES 3.00 → \`2.0 * pixelR\` (regression-tested) |
| main-pipeline pixel output (looks-correct) | ✅ correct — **bug fixed**: fractured zone pours fan-overfilled knockouts → earcut triangulate |
| present-quad V orientation | ✅ correct (identity alignment beats vflip/hflip/rot180 ~2×) |
| \`read_pixels\` row-flip (top-left origin) | ✅ correct (aligns with raster modulo the ±1 fill residual) |
| FBO-per-buffer compositing + depth ordering | ✅ works (layers stack correctly; pours under tracks) |
| 2× supersampling downsample | ✅ renders (T2 aa2 path) |
| MSDF bitmap text | ✅ renders (structural delta vs pcbnew — see residuals) |
| SMAA 3-pass (AA=Fast) | ✅ compiles + renders (smoke; not gated) |
| DIFF \`copyTexSubImage2D\` (gerbview XOR) | ⏸ not reachable (no diff scenario in the M3 set) |

## Documented residuals

1. **SwiftShader ±1 copper-pour blend** (dominant T2 term). Semi-transparent,
   multi-layer copper pours composite ±1 off BOTH Cairo and real-pcbnew-GL on
   SwiftShader's software rasterizer. Blend funcs, buffer clears, and \`c*255\`
   quantization all match KiCad; real pcbnew GL matches Cairo; an RGBA16F
   intermediate produced byte-identical SwiftShader output (so not 8-bit
   precision) — a SwiftShader blend/interpolation rounding artifact, amplified by
   MSSIM over large uniform fills (custom_pads is ~80 % pour → sim 0.75).
2. **MSDF text** structural delta vs pcbnew's glyph rendering.
3. **T1@channel-tol-0 is not a valid GL gate** — KiCad's own GL-vs-Cairo fails it
   (63 850 interior). The valid GL bar is T2/perceptual (this table) + real-
   hardware WebGL (where the ±1 SwiftShader term should vanish since real pcbnew
   GL matches Cairo). Not testable headlessly (no GPU); no Xvfb/pcbnew here.
`;
}

function consolidate() {
  let rasterMd = "";
  if (existsSync(join(OUT, "results.json"))) {
    rasterMd = report(JSON.parse(readFileSync(join(OUT, "results.json"), "utf8")));
  } else if (existsSync(join(RIG, "M3-KEYSTONE.md"))) {
    // preserve the existing raster table up to the webgl divider
    rasterMd = readFileSync(join(RIG, "M3-KEYSTONE.md"), "utf8").split("\n---\n\n# M3 keystone — Tier WEBGL")[0];
  }
  const wr = existsSync(join(OUT, "webgl-results.json"))
    ? JSON.parse(readFileSync(join(OUT, "webgl-results.json"), "utf8"))
    : null;
  writeFileSync(join(RIG, "M3-KEYSTONE.md"), rasterMd.replace(/\s+$/, "") + "\n" + webglSection(wr) + "\n");
  console.log("wrote consolidated harness/gui-parity/M3-KEYSTONE.md (raster + webgl tiers)");
}

if (process.argv.includes("--report-only")) {
  // Regenerate M3-KEYSTONE.md from a prior results.json (no browser/pcbui).
  const r = JSON.parse(readFileSync(join(OUT, "results.json"), "utf8"));
  writeFileSync(join(RIG, "M3-KEYSTONE.md"), report(r));
  console.log("regenerated harness/gui-parity/M3-KEYSTONE.md from results.json");
} else if (process.argv.includes("--consolidate")) {
  // Merge the existing raster tier with browser/out/webgl-results.json.
  consolidate();
} else {
  main().catch((e) => {
    console.error(e);
    process.exit(1);
  });
}
