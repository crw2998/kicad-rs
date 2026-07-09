#!/usr/bin/env node
// GlowGal in-browser smoke probe.
//
// Drives the wasm viewer's `renderer=webgl` path (worker-owned OffscreenCanvas
// -> WebGL2 -> GlowGal) for a few board+scenario cells on headless Chromium
// (SwiftShader). Reports: active backend, any raw GL error (shader compile /
// FBO), frame stats, and a coarse raster-vs-webgl agreement signal so we know
// the GL pipeline produces the right *picture* before the full T1/T2 keystone.
//
// Usage: node harness/gui-parity/browser/probe-glow.mjs [board] [scenario]

import { readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { startServer } from "./server.mjs";
import { Harness } from "./capture.mjs";

const __dirname = fileURLToPath(new URL(".", import.meta.url));
const REPO = join(__dirname, "..", "..", "..");
const RIG = join(__dirname, "..");
const WEB_DIST = join(REPO, "web", "dist");
const [W, H] = [1286, 1045];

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

// per-image: distinct pixels, non-first-color count, mean per channel
function stats(rgba, w, h) {
  const n = w * h;
  const first = (rgba[0] << 24) | (rgba[1] << 16) | (rgba[2] << 8) | rgba[3];
  const seen = new Set();
  let nonBg = 0;
  const sum = [0, 0, 0, 0];
  for (let i = 0; i < n; i++) {
    const o = i * 4;
    const key = (rgba[o] << 24) | (rgba[o + 1] << 16) | (rgba[o + 2] << 8) | rgba[o + 3];
    if (seen.size < 4096) seen.add(key);
    if (key !== first) nonBg++;
    for (let c = 0; c < 4; c++) sum[c] += rgba[o + c];
  }
  return { distinct: seen.size, nonBg, nonBgPct: +(100 * nonBg / n).toFixed(2), mean: sum.map((s) => Math.round(s / n)) };
}

function agree(a, b, w, h) {
  const n = w * h;
  let same = 0, near = 0; // near = maxchannel delta <= 24
  for (let i = 0; i < n; i++) {
    const o = i * 4;
    let d = 0;
    for (let c = 0; c < 4; c++) d = Math.max(d, Math.abs(a[o + c] - b[o + c]));
    if (d === 0) same++;
    if (d <= 24) near++;
  }
  return { samePct: +(100 * same / n).toFixed(2), nearPct: +(100 * near / n).toFixed(2) };
}

// exact-match % of `a` against `b` under a transform of b's index mapping.
function agreeXf(a, b, w, h, xf) {
  const n = w * h;
  let same = 0;
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const [sx, sy] = xf(x, y, w, h);
      const oa = (y * w + x) * 4, ob = (sy * w + sx) * 4;
      let d = 0;
      for (let c = 0; c < 4; c++) d = Math.max(d, Math.abs(a[oa + c] - b[ob + c]));
      if (d === 0) same++;
    }
  }
  return +(100 * same / n).toFixed(2);
}

async function savePng(rgba, w, h, path) {
  const { PNG } = await import("pngjs");
  const png = new PNG({ width: w, height: h });
  Buffer.from(rgba).copy(png.data);
  const { writeFileSync } = await import("node:fs");
  writeFileSync(path, PNG.sync.write(png));
}

const BOARD = process.argv[2] || "interf_u";
const SCEN = process.argv[3] || "m1-basic/ca-aa0-fit-def";
const BOARDS = {
  interf_u: "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb",
  stonehenge: "/root/workspace/kicad/qa/data/pcbnew/stonehenge.kicad_pcb",
  trailcam_jlc: join(RIG, "boards", "trailcam_jlc.kicad_pcb"),
};
const boardPath = BOARDS[BOARD] || BOARDS.interf_u;

const { server, url } = await startServer(WEB_DIST, 0);
const h = new Harness();
const { storage } = await h.start(`${url}/app/index.html`);
console.log(`chromium up; storage=${storage}; board=${BOARD}; scenario=${SCEN}`);

const inputs = buildInputs(SCEN, boardPath);
const boardB64 = readFileSync(boardPath).toString("base64");
const name = `${BOARD}.kicad_pcb`;

const gl = await h.renderScenario({ boardB64, name, inputs, width: W, height: H, renderer: "webgl" });
if (gl.error) {
  console.log(`WEBGL ERROR: ${gl.error}`);
} else {
  const ras = await h.renderScenario({ boardB64, name, inputs, width: W, height: H, renderer: "raster" });
  const gs = stats(gl.rgba, gl.width, gl.height);
  const rs = stats(ras.rgba, ras.width, ras.height);
  const ag = agree(gl.rgba, ras.rgba, W, H);
  console.log(`  webgl:  active=${gl.active} ${gl.width}x${gl.height} first=${Math.round(gl.firstRenderMs)}ms distinct=${gs.distinct} nonBg=${gs.nonBgPct}% mean=[${gs.mean}]`);
  console.log(`  raster: active=${ras.active} ${ras.width}x${ras.height} first=${Math.round(ras.firstRenderMs)}ms distinct=${rs.distinct} nonBg=${rs.nonBgPct}% mean=[${rs.mean}]`);
  console.log(`  agree:  exact=${ag.samePct}% near(<=24)=${ag.nearPct}%`);
  // orientation diagnostics: does a flip of raster align better with webgl?
  const id = agreeXf(gl.rgba, ras.rgba, W, H, (x, y) => [x, y]);
  const vf = agreeXf(gl.rgba, ras.rgba, W, H, (x, y, w, h) => [x, h - 1 - y]);
  const hf = agreeXf(gl.rgba, ras.rgba, W, H, (x, y, w) => [w - 1 - x, y]);
  const r180 = agreeXf(gl.rgba, ras.rgba, W, H, (x, y, w, h) => [w - 1 - x, h - 1 - y]);
  console.log(`  orient: identity=${id}%  vflip=${vf}%  hflip=${hf}%  rot180=${r180}%  (best alignment reveals present/readback flips)`);
  const OUT = join(__dirname, "out");
  await import("node:fs").then((m) => m.mkdirSync(OUT, { recursive: true }));
  await savePng(gl.rgba, W, H, join(OUT, "probe-webgl.png"));
  await savePng(ras.rgba, W, H, join(OUT, "probe-raster.png"));
  console.log(`  saved: ${join(OUT, "probe-webgl.png")} + probe-raster.png`);
}

await h.stop();
server.close();
