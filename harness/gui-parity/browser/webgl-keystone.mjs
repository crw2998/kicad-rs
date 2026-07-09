// M3 webgl-path keystone: T1 (webgl AA-none vs raster AA-off) + T2 (webgl AA-on
// supersampling vs REAL pcbnew GL refs, per-cell ref-pair envelope) + perf.
//
// Renders each cell twice in one browser session (webgl + raster) from the SAME
// wasm pipeline, saves PNGs, and scores with the native `parity-compare` binary:
//   T1: parity-compare t1 <raster.png> <webgl.png> --max-mismatch-pct 0.05
//       --edge-dilate 1 --channel-tol 0   (raster == native pcbui, byte-exact)
//   T2: parity-compare t2 <gl-ref.png> <webgl.png>  gated by the per-cell
//       ref-pair envelope t2(gl-ref, ca-ref): sim >= base-0.005, aa <= base*1.25+0.05
//       (identical gate to run-m1-keystone.py).
//
// Writes browser/out/webgl-results.json. Standalone: node webgl-keystone.mjs

import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { PNG } from "pngjs";
import { startServer } from "./server.mjs";
import { Harness } from "./capture.mjs";

const __dirname = fileURLToPath(new URL(".", import.meta.url));
const REPO = join(__dirname, "..", "..", "..");
const RIG = join(__dirname, "..");
const WEB_DIST = join(REPO, "web", "dist");
const OUT = join(__dirname, "out");
const PNGDIR = join(OUT, "webgl");
const COMPARE = join(REPO, "target", "release", "parity-compare");
const [W, H] = [1286, 1045];

export const BOARDS = [
  { name: "interf_u", path: "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb", perf: true },
  { name: "custom_pads_test", path: "/usr/share/kicad/demos/custom_pads_test/custom_pads_test.kicad_pcb" },
  { name: "pic_programmer", path: "/usr/share/kicad/demos/pic_programmer/pic_programmer.kicad_pcb" },
  { name: "StickHub", path: "/usr/share/kicad/demos/stickhub/StickHub.kicad_pcb" },
  { name: "trailcam_jlc", path: join(RIG, "boards", "trailcam_jlc.kicad_pcb") },
  { name: "stonehenge", path: "/root/workspace/kicad/qa/data/pcbnew/stonehenge.kicad_pcb", perf: true },
];

// T1: webgl AA-none vs raster AA-off (both from the browser, raster == native).
const T1_SCENARIOS = [
  "m1-basic/ca-aa0-fit-def",
  "m1-basic/ca-aa0-fcu-def",
  "m1-basic/ca-aa0-bcu-cls",
  "m2-netnames/ca-aa0-nn-all",
  "m2-hicontrast/ca-aa0-hc-dim-fcu",
];
// T2: webgl AA-on (supersampling) vs real pcbnew GL refs. `family` locates the
// ref dir; `vp` the aa2 ref cell (gl-aa2-<vp> / ca-aa2-<vp>).
const T2_SCENARIOS = [
  { scen: "m1-basic/ca-aa2-fit-def", family: "m1-basic", vp: "fit-def" },
  { scen: "m1-basic/ca-aa2-fcu-def", family: "m1-basic", vp: "fcu-def" },
  { scen: "m1-basic/ca-aa2-bcu-cls", family: "m1-basic", vp: "bcu-cls" },
  { scen: "m2-netnames/ca-aa2-nn-all", family: "m2-netnames", vp: "nn-all" },
  { scen: "m2-hicontrast/ca-aa2-hc-dim-fcu", family: "m2-hicontrast", vp: "hc-dim-fcu" },
];
const PERF_SCEN = "m1-basic/ca-aa0-fit-def";
const AA_FLOOR_PCT = 0.05;

const rt = (p) => readFileSync(p, "utf8");

function buildInputs(scenarioRel, boardPath) {
  const scen = JSON.parse(rt(join(RIG, "scenarios", `${scenarioRel}.json`)));
  const themeName = scen?.theme?.file;
  const themeJson = themeName && !themeName.includes("_builtin") ? rt(join(RIG, themeName)) : undefined;
  const proPath = boardPath.replace(/\.kicad_pcb$/, ".kicad_pro");
  return {
    pcbnewTemplate: rt(join(RIG, "config-template", "9.0", "pcbnew.json")),
    kicadCommonTemplate: rt(join(RIG, "config-template", "9.0", "kicad_common.json")),
    prlTemplate: rt(join(RIG, "config-template", "prl-template.json")),
    rigConfig: rt(join(RIG, "rig-config.json")),
    scenario: JSON.stringify(scen),
    themeJson,
    projectJson: existsSync(proPath) ? rt(proPath) : undefined,
  };
}

function savePng(frame, path) {
  const png = new PNG({ width: frame.width, height: frame.height });
  Buffer.from(frame.rgba).copy(png.data);
  writeFileSync(path, PNG.sync.write(png));
}

function pc(args) {
  try {
    return execFileSync(COMPARE, args, { encoding: "utf8", timeout: 120000 });
  } catch (e) {
    return (e.stdout || "") + (e.stderr || "");
  }
}

function parseT1(s) {
  const m = s.match(/mismatch (\d+)\/(\d+) \(([\d.]+)%\), interior (\d+), edge-allowed (\d+) -> (\w+)/);
  if (!m) return null;
  return { mismatch: +m[1], total: +m[2], pct: +m[3], interior: +m[4], edgeAllowed: +m[5], pass: m[6] === "PASS" };
}
function parseT2(s) {
  const m = s.match(/similarity ([\d.]+), aa-mismatch ([\d.]+)% \((\d+) px, (\d+) AA-excused\), luma mean ([\d.]+) max ([\d.]+)/);
  if (!m) return null;
  return { similarity: +m[1], aaPct: +m[2], aaPx: +m[3], lumaMean: +m[5] };
}

export async function runWebgl({ boards = BOARDS } = {}) {
  if (!existsSync(WEB_DIST)) throw new Error(`missing ${WEB_DIST} — run scripts/build-web.sh`);
  if (!existsSync(COMPARE)) throw new Error(`missing ${COMPARE} — cargo build --release -p parity-compare`);
  mkdirSync(PNGDIR, { recursive: true });

  const { server, url } = await startServer(WEB_DIST, 0);
  const h = new Harness();
  const { storage } = await h.start(`${url}/app/index.html`);
  console.log(`chromium up; storage=${storage}`);

  const results = { storage, t1: [], t2: [], perf: {}, smaa: null };

  for (const board of boards) {
    const boardB64 = readFileSync(board.path).toString("base64");
    const name = `${board.name}.kicad_pcb`;

    // ---- T1: webgl AA-none vs raster AA-off ----
    for (const scen of T1_SCENARIOS) {
      const cell = { board: board.name, scenario: scen };
      try {
        const inputs = buildInputs(scen, board.path);
        const wgl = await h.renderScenario({ boardB64, name, inputs, width: W, height: H, renderer: "webgl" });
        if (wgl.error) throw new Error(`webgl: ${wgl.error}`);
        const ras = await h.renderScenario({ boardB64, name, inputs, width: W, height: H, renderer: "raster" });
        if (ras.error) throw new Error(`raster: ${ras.error}`);
        const tag = `${board.name}__${scen.replace(/\//g, "_")}`;
        const wp = join(PNGDIR, `${tag}.webgl.png`);
        const rp = join(PNGDIR, `${tag}.raster.png`);
        savePng(wgl, wp);
        savePng(ras, rp);
        const res = parseT1(pc(["t1", rp, wp, "--max-mismatch-pct", "0.05", "--edge-dilate", "1", "--channel-tol", "0"]));
        cell.res = res;
        cell.pass = !!(res && res.pass);
        cell.firstRenderMs = Math.round(wgl.firstRenderMs);
        console.log(`  T1 ${cell.pass ? "PASS" : "FAIL"} ${board.name}/${scen} mism=${res?.mismatch} pct=${res?.pct}% interior=${res?.interior}`);
      } catch (e) {
        cell.error = String(e.message || e).split("\n")[0];
        console.log(`  T1 ERR  ${board.name}/${scen}: ${cell.error}`);
      }
      results.t1.push(cell);
    }

    // ---- T2: webgl AA-on (supersampling) vs real pcbnew GL refs ----
    for (const t of T2_SCENARIOS) {
      const cell = { board: board.name, scenario: t.scen };
      const glRef = join(RIG, "refs", t.family, `gl-aa2-${t.vp}`, `${board.name}.png`);
      const caRef = join(RIG, "refs", t.family, `ca-aa2-${t.vp}`, `${board.name}.png`);
      if (!existsSync(glRef) || !existsSync(caRef)) {
        cell.skip = "no ref";
        results.t2.push(cell);
        continue;
      }
      try {
        const inputs = buildInputs(t.scen, board.path);
        const wgl = await h.renderScenario({ boardB64, name, inputs, width: W, height: H, renderer: "webgl" });
        if (wgl.error) throw new Error(`webgl: ${wgl.error}`);
        const tag = `${board.name}__${t.scen.replace(/\//g, "_")}`;
        const wp = join(PNGDIR, `${tag}.webgl.png`);
        savePng(wgl, wp);
        const res = parseT2(pc(["t2", glRef, wp]));
        const refpair = parseT2(pc(["t2", glRef, caRef]));
        let pass = false, gate = "no-refpair";
        if (res && refpair) {
          const minSim = refpair.similarity - 0.005;
          const maxAa = refpair.aaPct * 1.25 + AA_FLOOR_PCT;
          pass = res.similarity >= minSim && res.aaPct <= maxAa;
          gate = `refpair(sim>=${minSim.toFixed(4)}, aa<=${maxAa.toFixed(3)}%)`;
          cell.minSim = +minSim.toFixed(4);
          cell.maxAa = +maxAa.toFixed(3);
        }
        cell.res = res;
        cell.refpair = refpair;
        cell.pass = pass;
        cell.gate = gate;
        console.log(`  T2 ${pass ? "PASS" : "FAIL"} ${board.name}/${t.scen} sim=${res?.similarity} aa=${res?.aaPct}% | refpair sim=${refpair?.similarity} aa=${refpair?.aaPct}%`);
      } catch (e) {
        cell.error = String(e.message || e).split("\n")[0];
        console.log(`  T2 ERR  ${board.name}/${t.scen}: ${cell.error}`);
      }
      results.t2.push(cell);
    }
  }

  // ---- SMAA stability smoke (AA=Fast) on interf_u ----
  try {
    const board = boards.find((b) => b.name === "interf_u");
    const inputs = buildInputs("m2-hicontrast/ca-aa0-hc-dim-fcu", board.path);
    // force SMAA via a kicad_common AA-mode override (1 = Fast/SMAA)
    const scen = JSON.parse(inputs.scenario);
    scen.kicad_common = scen.kicad_common || {};
    scen.kicad_common.graphics = { ...(scen.kicad_common.graphics || {}), cairo_antialiasing_mode: 1 };
    inputs.scenario = JSON.stringify(scen);
    const wgl = await h.renderScenario({ boardB64: readFileSync(board.path).toString("base64"), name: "interf_u.kicad_pcb", inputs, width: W, height: H, renderer: "webgl" });
    results.smaa = wgl.error ? { ok: false, error: wgl.error } : { ok: true, active: wgl.active };
    console.log(`  SMAA smoke: ${wgl.error ? "ERR " + wgl.error : "rendered ok (" + wgl.active + ")"}`);
  } catch (e) {
    results.smaa = { ok: false, error: String(e.message || e).split("\n")[0] };
  }

  // ---- Perf: cold/warm pan, webgl vs raster ----
  for (const board of boards.filter((b) => b.perf)) {
    const inputs = buildInputs(PERF_SCEN, board.path);
    const b64 = readFileSync(board.path).toString("base64");
    const name = `${board.name}.kicad_pcb`;
    const entry = {};
    for (const r of ["raster", "webgl"]) {
      try {
        const fps = await h.panFps({ boardB64: b64, name, inputs, width: W, height: H, frames: 20, renderer: r });
        entry[r] = { coldMs: Math.round(fps.coldMs), warmFps: Math.round(fps.fps * 10) / 10, warmMsPerFrame: Math.round(fps.msPerFrame), active: fps.active };
      } catch (e) {
        entry[r] = { error: String(e.message || e).split("\n")[0] };
      }
    }
    results.perf[board.name] = entry;
    console.log(`  perf ${board.name}: raster ${entry.raster?.warmFps}fps (cold ${entry.raster?.coldMs}ms) | webgl ${entry.webgl?.warmFps}fps (cold ${entry.webgl?.coldMs}ms)`);
  }

  await h.stop();
  server.close();
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, "webgl-results.json"), JSON.stringify(results, null, 2));
  const t1p = results.t1.filter((c) => c.pass).length, t1t = results.t1.filter((c) => !c.skip).length;
  const t2p = results.t2.filter((c) => c.pass).length, t2t = results.t2.filter((c) => !c.skip).length;
  console.log(`\n=== webgl T1 ${t1p}/${t1t} PASS ; T2 ${t2p}/${t2t} PASS ===`);
  return results;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  runWebgl().catch((e) => { console.error(e); process.exit(1); });
}
