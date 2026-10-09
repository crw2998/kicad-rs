#!/usr/bin/env node
// Follow-view keystone — proves the live read-only follow loop is BYTE-EXACT.
//
// Loop under test: an agent mutates a .kicad_pcb via the CLI (pcbui act / pcbr /
// any external whole-file writer) → `pcbui serve` watches the file → pushes the
// whole board bytes over a WebSocket → the browser (web/app, ?follow=1) re-parses
// + re-renders it, preserving the viewport.
//
// For each state (initial + 3 mutations) we assert the browser's rendered RGBA —
// read straight from the wasm frame via the byte-exact `applyScenario` path (the
// M3 contract) on the EXACT bytes the WS delivered — is BYTE-IDENTICAL to native
// `pcbui render` of the file on disk, at the same (fit) viewport, within 10 s of
// the mutation. Plus: a viewport-preservation proof and a torn-write proof.
//
// Wave-2 supervision checks (extend, never weaken, the 10-check keystone):
//   - the changed-item diff in the meta frame names the exact mutated KIID
//     (footprint highlight source);
//   - the recent-tags list in the meta frame grows on a `--tag` mutation
//     (history panel source);
//   - a {type:"drc"} request returns located markers on a board with KNOWN
//     violations (qa/issue2512) — the in-process kicad-drc overlay.
//
// Prereqs (built beforehand — this runs Chromium, so it must NOT trigger a
// cargo build; keep rustc and Chromium apart per the resource rules):
//   scripts/build-web.sh   (web/dist + web/pkg)
//   cargo build -p pcbui   (target/debug/pcbui)
//   cargo build --release -p pcbr   (optional; mutation (b) falls back to act)
//
// Usage: node harness/follow-view/e2e.mjs

import { readFileSync, writeFileSync, existsSync, mkdirSync, copyFileSync, rmSync } from "node:fs";
import { execFileSync, spawn } from "node:child_process";
import { createHash as _hash } from "node:crypto";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "node:http";
import http from "node:http";
import { setTimeout as sleep } from "node:timers/promises";
import { Harness } from "../gui-parity/browser/capture.mjs";
import { nativeRgba } from "../gui-parity/browser/native.mjs";

const __dirname = fileURLToPath(new URL(".", import.meta.url));
const REPO = join(__dirname, "..", "..");
const RIG = join(REPO, "harness", "gui-parity");
const WEB_DIST = join(REPO, "web", "dist");
const PCBUI = join(REPO, "target", "debug", "pcbui");
const PCBR = ["release","debug"].map(p => join(REPO, "target", p, "pcbr")).find(existsSync) ?? join(REPO, "target", "debug", "pcbr");
const OUT = join(__dirname, "out");
const TMP = join(OUT, "work");
const [W, H] = [1286, 1045];
const SCEN = "m1-basic/ca-aa0-fit-def";
const BOARD_SRC = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pcb";
const PRO_SRC = "/usr/share/kicad/demos/interf_u/interf_u.kicad_pro";
// Two known interf_u footprint KIIDs (stable demo board).
const FP_A = "00000000-0000-0000-0000-0000322d32a0";
const FP_B = "00000000-0000-0000-0000-000032307dc0";
const DEADLINE_MS = 10000;

const rt = (p) => readFileSync(p, "utf8");
const sha1 = (buf) => _hash("sha1").update(buf).digest("hex");

function buildInputs(boardPath) {
  const scen = JSON.parse(rt(join(RIG, "scenarios", `${SCEN}.json`)));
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

/** Max per-channel delta over the RGBA buffers → mismatch count. 0 = identical. */
function diff(a, b) {
  const da = a.data ?? a.rgba, db = b.data ?? b.rgba;
  if (a.width !== b.width || a.height !== b.height) return { mismatched: -1, maxd: 255, size: true };
  const n = a.width * a.height;
  let mm = 0, maxd = 0;
  for (let i = 0; i < n; i++) {
    const o = i * 4;
    let d = 0;
    for (let c = 0; c < 4; c++) d = Math.max(d, Math.abs(da[o + c] - db[o + c]));
    if (d > 0) mm++;
    if (d > maxd) maxd = d;
  }
  return { mismatched: mm, maxd, size: false };
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = createServer();
    s.on("error", reject);
    s.listen(0, "127.0.0.1", () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });
}

function waitHttp(port, timeoutMs = 8000) {
  const deadline = Date.now() + timeoutMs;
  return new Promise((resolve, reject) => {
    const tick = () => {
      const req = http.get({ host: "127.0.0.1", port, path: "/app/index.html" }, (res) => {
        res.resume();
        resolve();
      });
      req.on("error", () => {
        if (Date.now() > deadline) reject(new Error("server did not come up"));
        else setTimeout(tick, 100);
      });
    };
    tick();
  });
}

/** Native ground-truth RGBA for the current on-disk board (unique key per step). */
function native(board, key) {
  return nativeRgba({
    pcbui: PCBUI,
    board,
    scenarioPath: join(RIG, "scenarios", `${SCEN}.json`),
    rig: RIG,
    width: W,
    height: H,
    cacheDir: join(OUT, "native"),
    key,
  });
}

async function main() {
  if (!existsSync(WEB_DIST)) throw new Error(`missing ${WEB_DIST} — run scripts/build-web.sh`);
  if (!existsSync(PCBUI)) throw new Error(`missing ${PCBUI} — run: cargo build -p pcbui`);
  if (!existsSync(BOARD_SRC)) throw new Error(`missing demo board ${BOARD_SRC}`);
  // Fresh native ground-truth each run (keyed by step; the board content at each
  // step is deterministic, but never trust a stale cache across harness edits).
  rmSync(join(OUT, "native"), { recursive: true, force: true });
  mkdirSync(TMP, { recursive: true });

  const board = join(TMP, "board.kicad_pcb");
  copyFileSync(BOARD_SRC, board);
  if (existsSync(PRO_SRC)) copyFileSync(PRO_SRC, join(TMP, "board.kicad_pro"));
  // Fresh history each run so the tag-list-growth check is deterministic
  // (0 tags → 1 after the first `--tag`), not sensitive to prior runs.
  rmSync(`${board}.history`, { recursive: true, force: true });
  const inputs = buildInputs(board);

  const port = await freePort();
  const serve = spawn(
    PCBUI,
    ["serve", board, "--port", String(port), "--host", "127.0.0.1", "--poll-ms", "80", "--web-dist", WEB_DIST],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  serve.stdout.on("data", () => {});
  serve.stderr.on("data", (d) => process.env.FOLLOW_DEBUG && process.stderr.write(`[serve] ${d}`));

  const rows = [];
  let allPass = true;
  const h = new Harness();

  const cleanup = () => {
    try { serve.kill("SIGTERM"); } catch { /* ignore */ }
  };

  try {
    await waitHttp(port);
    // renderer=raster: byte-identity with native `pcbui render` is the CPU
    // raster contract (the viewer's default renderer is webgl).
    const url = `http://127.0.0.1:${port}/app/index.html?follow=1&renderer=raster`;
    await h.start(url);

    // Wait until the follow WS delivered + applied the initial board (seq 1).
    await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(1, ms), DEADLINE_MS);

    // Render the WS-delivered board in-browser via the byte-exact path.
    const browserRender = async () =>
      h.page.evaluate(
        async ({ inputs, w, hh }) => window.kicadFollow.renderScenario(inputs, w, hh),
        { inputs, w: W, hh: H },
      );

    // ---- assertion helper: browser (WS-delivered) === native pcbui render ----
    const checkByteExact = async (label, key) => {
      const t0 = Date.now();
      const br = await browserRender();
      const brFrame = { width: br.width, height: br.height, rgba: Buffer.from(br.b64, "base64") };
      const nat = native(board, key);
      const d = diff(nat, brFrame);
      const ms = Date.now() - t0;
      const pass = d.mismatched === 0;
      rows.push({ label, pass, mismatch: d.mismatched, maxd: d.maxd, ms });
      if (!pass) allPass = false;
      console.log(`  ${pass ? "PASS" : "FAIL"} ${label}: mismatch=${d.mismatched} maxΔ=${d.maxd} (${ms}ms)`);
      return pass;
    };

    // 1) INITIAL frame.
    await checkByteExact("initial", "s0-initial");
    // Wave-2: the fresh copy has no history yet, so the initial tag-list is empty.
    const initialTagCount = (await h.page.evaluate(() => window.kicadFollow.tags())).length;

    // 2) (a) pcbui act rotateCw --tag  (in-place atomic save + history tag).
    {
      const t0 = Date.now();
      const out = execFileSync(PCBUI, ["act", board, "pcbnew.InteractiveEdit.rotateCw", "--items", FP_A, "--tag"], { encoding: "utf8" });
      const meta = await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(2, ms), DEADLINE_MS);
      const latency = Date.now() - t0;
      const tagOk = typeof meta.tag === "string" && meta.tag.length > 0;
      rows.push({ label: "act rotateCw push", pass: meta.seq === 2 && tagOk, mismatch: "-", maxd: `tag=${meta.tag}`, ms: latency });
      if (!(meta.seq === 2 && tagOk)) allPass = false;
      console.log(`  ${meta.seq === 2 && tagOk ? "PASS" : "FAIL"} act push: seq=${meta.seq} tag=${meta.tag} (${latency}ms)  [act: ${out.trim().slice(0, 60)}]`);
      await checkByteExact("act rotateCw render", "s1-act");

      // Wave-2 check A: the changed-item diff in the meta frame names the exact
      // KIID we mutated (FP_A) as added/modified — the browser flashes it.
      const changed = meta.changed || { added: [], modified: [], removed: [] };
      const touched = [...(changed.added || []), ...(changed.modified || [])].map((c) => c.kiid);
      const kiidHit = touched.includes(FP_A);
      rows.push({ label: "highlight: mutated KIID in meta", pass: kiidHit, mismatch: kiidHit ? "FP_A ✓" : "absent", maxd: `${touched.length} changed`, ms: 0 });
      if (!kiidHit) allPass = false;
      console.log(`  ${kiidHit ? "PASS" : "FAIL"} changed-item diff names FP_A: modified=${(changed.modified || []).length} added=${(changed.added || []).length}`);

      // Wave-2 check B: the recent-tags list in the meta frame grew (the --tag
      // mint) and its newest entry is the current head tag.
      const tags = meta.tags || [];
      const tagsGrew = tags.length > initialTagCount && tags.length >= 1 && tags[0].tag === meta.tag;
      rows.push({ label: "history: tag-list grew", pass: tagsGrew, mismatch: tagsGrew ? `${initialTagCount}→${tags.length}` : "no growth", maxd: `head=${tags[0]?.tag ?? "-"}`, ms: 0 });
      if (!tagsGrew) allPass = false;
      console.log(`  ${tagsGrew ? "PASS" : "FAIL"} tag-list grew: ${initialTagCount}→${tags.length}, head=${tags[0]?.tag ?? "-"}`);
    }

    // 3) (b) pcbr fill --out tmp; atomic temp+rename over the board.
    {
      const t0 = Date.now();
      let via = "pcbr fill";
      if (existsSync(PCBR)) {
        const tmp = join(TMP, "filled.kicad_pcb");
        execFileSync(PCBR, ["fill", "--board", board, "--out", tmp], { encoding: "utf8" });
        execFileSync("mv", [tmp, board]); // temp+rename (atomic external write)
      } else {
        via = "act rotateCcw (pcbr absent)";
        execFileSync(PCBUI, ["act", board, "pcbnew.InteractiveEdit.rotateCcw", "--items", FP_A, "--tag"], { encoding: "utf8" });
      }
      const meta = await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(3, ms), DEADLINE_MS);
      const latency = Date.now() - t0;
      rows.push({ label: `${via} push`, pass: meta.seq === 3, mismatch: "-", maxd: `sha=${meta.sha.slice(0, 8)}`, ms: latency });
      if (meta.seq !== 3) allPass = false;
      console.log(`  ${meta.seq === 3 ? "PASS" : "FAIL"} ${via} push: seq=${meta.seq} (${latency}ms)`);
      await checkByteExact(`${via} render`, "s2-pcbr");
    }

    // 4) (c) raw whole-file external rewrite (Node writes the whole file directly).
    {
      const t0 = Date.now();
      const tmp = join(TMP, "external.kicad_pcb");
      execFileSync(PCBUI, ["act", board, "pcbnew.InteractiveEdit.rotateCw", "--items", FP_B, "--out", tmp], { encoding: "utf8" });
      writeFileSync(board, readFileSync(tmp)); // direct whole-file overwrite (external writer)
      const meta = await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(4, ms), DEADLINE_MS);
      const latency = Date.now() - t0;
      rows.push({ label: "raw rewrite push", pass: meta.seq === 4, mismatch: "-", maxd: `sha=${meta.sha.slice(0, 8)}`, ms: latency });
      if (meta.seq !== 4) allPass = false;
      console.log(`  ${meta.seq === 4 ? "PASS" : "FAIL"} raw rewrite push: seq=${meta.seq} (${latency}ms)`);
      await checkByteExact("raw rewrite render", "s3-raw");
    }

    // 5) VIEWPORT PRESERVATION: pan, mutate, assert the viewport survived (no re-fit).
    {
      await h.page.evaluate(() => window.kicadFollow.pan(220, 130));
      const vp1 = await h.page.evaluate(() => window.kicadFollow.viewport());
      const t0 = Date.now();
      execFileSync(PCBUI, ["act", board, "pcbnew.InteractiveEdit.rotateCcw", "--items", FP_B, "--tag"], { encoding: "utf8" });
      await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(5, ms), DEADLINE_MS);
      const vp2 = await h.page.evaluate(() => window.kicadFollow.viewport());
      const latency = Date.now() - t0;
      const eq = (x, y) => Math.abs(x - y) <= Math.max(1e-6, Math.abs(x) * 1e-9);
      const preserved = eq(vp1[0], vp2[0]) && eq(vp1[1], vp2[1]) && eq(vp1[2], vp2[2]);
      rows.push({ label: "viewport preserved", pass: preserved, mismatch: preserved ? "≡" : "moved", maxd: `scale=${vp2[0].toExponential(3)}`, ms: latency });
      if (!preserved) allPass = false;
      console.log(`  ${preserved ? "PASS" : "FAIL"} viewport preserved across push: vp1=${JSON.stringify(vp1.map((n) => +n.toFixed(2)))} vp2=${JSON.stringify(vp2.map((n) => +n.toFixed(2)))} (${latency}ms)`);
    }

    // 6) TORN WRITE: write half then the full file; a broken frame must NEVER appear.
    {
      const full = readFileSync(BOARD_SRC); // a valid board distinct from current on-disk content
      const fullSha = sha1(full);
      const half = full.subarray(0, Math.floor(full.length / 2));
      const t0 = Date.now();
      writeFileSync(board, half);
      await sleep(400); // several poll intervals: the server sees the torn half and must NOT push
      writeFileSync(board, full);
      const meta = await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(6, ms), DEADLINE_MS);
      const latency = Date.now() - t0;
      // seq advanced by exactly 1 (only the FULL file pushed, not the half) and
      // the applied content is the full file.
      const noTorn = meta.seq === 6 && meta.sha === fullSha;
      rows.push({ label: "torn-write safe", pass: noTorn, mismatch: meta.seq === 6 ? "1 push" : `${meta.seq} seq`, maxd: meta.sha === fullSha ? "full≡" : "torn!", ms: latency });
      if (!noTorn) allPass = false;
      console.log(`  ${noTorn ? "PASS" : "FAIL"} torn-write: applied seq=${meta.seq} sha=${meta.sha.slice(0, 8)} (full=${fullSha.slice(0, 8)}) (${latency}ms)`);
      // And the settled full-file render is byte-identical to native.
      await checkByteExact("torn-write settled render", "s4-torn");
    }

    // 7) DRC OVERLAY: swap in a board with KNOWN, deterministic violations
    // (qa/issue2512: isolated_copper + unconnected + via_dangling), then ask the
    // server to run DRC in-process and assert it returns located markers.
    {
      const issBase = "/root/workspace/kicad/qa/data/pcbnew/issue2512";
      if (existsSync(`${issBase}.kicad_pcb`)) {
        // Bring the sibling project so DRC uses issue2512's own netclasses.
        if (existsSync(`${issBase}.kicad_pro`)) copyFileSync(`${issBase}.kicad_pro`, join(TMP, "board.kicad_pro"));
        const t0 = Date.now();
        writeFileSync(board, readFileSync(`${issBase}.kicad_pcb`)); // whole-file swap → push
        await h.page.evaluate((ms) => window.kicadFollow.waitForSeq(7, ms), DEADLINE_MS);
        // Debug pcbui runs DRC unoptimized, so allow a generous ceiling; it
        // resolves as soon as the run finishes.
        const frame = await h.page.evaluate((ms) => window.kicadFollow.requestDrc(ms), 120000);
        const latency = Date.now() - t0;
        const markers = frame.markers || [];
        const located = markers.filter(
          (m) => Number.isFinite(m.x) && Number.isFinite(m.y) && Array.isArray(m.kiids) && m.kiids.length > 0,
        );
        const pass = !frame.error && (frame.count || 0) >= 1 && located.length >= 1;
        rows.push({
          label: "drc request → markers",
          pass,
          mismatch: pass ? `${frame.count} viol / ${located.length} located` : `count=${frame.count} err=${frame.error || "-"}`,
          maxd: `E${frame.errors}/W${frame.warnings}`,
          ms: latency,
        });
        if (!pass) allPass = false;
        console.log(`  ${pass ? "PASS" : "FAIL"} drc request: count=${frame.count} located=${located.length} (E${frame.errors}/W${frame.warnings}) (${latency}ms)`);
      } else {
        rows.push({ label: "drc request → markers", pass: true, mismatch: "SKIP (corpus absent)", maxd: "-", ms: 0 });
        console.log("  SKIP drc request: issue2512 corpus absent");
      }
    }
  } finally {
    await h.stop().catch(() => {});
    cleanup();
  }

  // ---- report ----
  mkdirSync(OUT, { recursive: true });
  const table = renderTable(rows);
  writeFileSync(join(OUT, "results.json"), JSON.stringify({ pass: allPass, rows }, null, 2));
  console.log("\n" + table);
  console.log(`\n=== follow-view keystone: ${allPass ? "PASS" : "FAIL"} ===`);
  if (!allPass) process.exitCode = 1;
}

function renderTable(rows) {
  const head = "| check | result | detail | latency |\n|---|---|---|---|";
  const body = rows
    .map((r) => `| ${r.label} | ${r.pass ? "PASS ✓" : "FAIL ✗"} | ${r.mismatch === 0 ? "0 mismatch (byte-identical)" : `${r.mismatch}${r.maxd ? " / " + r.maxd : ""}`} | ${r.ms} ms |`)
    .join("\n");
  return head + "\n" + body;
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
