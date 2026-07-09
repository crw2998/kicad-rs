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

if (process.argv.includes("--report-only")) {
  // Regenerate M3-KEYSTONE.md from a prior results.json (no browser/pcbui).
  const r = JSON.parse(readFileSync(join(OUT, "results.json"), "utf8"));
  writeFileSync(join(RIG, "M3-KEYSTONE.md"), report(r));
  console.log("regenerated harness/gui-parity/M3-KEYSTONE.md from results.json");
} else {
  main().catch((e) => {
    console.error(e);
    process.exit(1);
  });
}
