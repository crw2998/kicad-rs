// Project-mode follow viewer, end to end: `pcbui serve <project>` + headless
// Chromium + `pcbui show`. Proves the loop an agent "showing" a design relies
// on, in both directions:
//
//   agent `pcbui show …`  → server presenter → every linked browser moves
//   browser buttons/box   → same commands    → `pcbui show status` sees it
//   agent edits a sheet   → re-render + push → browser flashes / jumps to it
//
// Usage (after scripts/build-web.sh and `cargo build -p pcbui`):
//   node harness/follow-view/project-e2e.mjs [project-dir]
// The project (default: scratch/hier_demo) is copied to a temp dir first — the
// test edits files. Needs a hierarchical schematic (≥ 2 pages); a board is
// optional (board checks are skipped without one). Screenshots land in
// harness/follow-view/out/project/.

import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../..");
const require = createRequire(path.join(repo, "harness/gui-parity/browser/package.json"));
const { chromium } = require("playwright");

const srcDir = path.resolve(process.argv[2] || path.join(repo, "scratch/hier_demo"));
const pcbui = path.join(repo, "target/debug/pcbui");
const port = 8300 + Math.floor(Math.random() * 60);
const outDir = path.join(here, "out/project");
fs.mkdirSync(outDir, { recursive: true });

const work = fs.mkdtempSync(path.join(os.tmpdir(), "pcbui-project-"));
for (const f of fs.readdirSync(srcDir)) {
  if (/\.(kicad_(pro|sch|pcb|dru|prl))$/.test(f)) fs.copyFileSync(path.join(srcDir, f), path.join(work, f));
}

const results = [];
const check = (name, ok, detail = "") => {
  results.push({ name, ok, detail });
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? `  — ${detail}` : ""}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(fn, timeoutMs = 8000, stepMs = 100) {
  const t0 = Date.now();
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() - t0 > timeoutMs) return v;
    await sleep(stepMs);
  }
}
const show = (...args) => {
  try {
    return JSON.parse(execFileSync(pcbui, ["show", "--port", String(port), "--json", ...args], { encoding: "utf8" }));
  } catch (e) {
    return JSON.parse(e.stdout || "{}");
  }
};

const server = spawn(pcbui, ["serve", work, "--port", String(port)], { cwd: repo, stdio: ["ignore", "ignore", "pipe"] });
let serverLog = "";
server.stderr.on("data", (d) => (serverLog += d));
const browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
let exitCode = 1;
try {
  await until(() => serverLog.includes("open"), 20000);
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  page.on("pageerror", (e) => console.log("  [page error]", e.message));
  await page.goto(`http://127.0.0.1:${port}/`);
  const st = () => page.evaluate(() => window.kicadProject.state());

  // 1. Initial: the project navigator lists every page; the root page is up.
  const s0 = await until(async () => {
    const s = await st();
    return s.sheets.length > 0 && (await page.evaluate(() => window.kicadProject.schKey())) ? s : null;
  }, 30000);
  const status0 = show("status");
  check("initial page list matches server", !!s0 && s0.sheets.length === status0.pages.length, `${s0?.sheets.length} pages`);
  check("root page shown as inline SVG", (await page.locator("#sch-page svg").count()) === 1);
  const hasBoard = !!status0.board;
  await page.screenshot({ path: path.join(outDir, "1-initial.png") });

  // 2. Agent navigates → browser follows.
  const p2 = s0.sheets[1];
  show("sheet", p2.path);
  const moved = await until(async () => (await page.evaluate(() => window.kicadProject.schKey())) === p2.key);
  check("agent `sheet` moves the browser", moved, p2.path);

  // 3. Agent focuses a symbol → browser zooms in + rings it.
  const refs = status0.pages.flatMap((p) => p.symbols);
  const ref = refs.find((r) => /^[A-Z]+\d+$/.test(r));
  const fitScale = (await page.evaluate(() => window.kicadProject.schViewport()))[0];
  const focusReply = show("focus", ref);
  const zoomed = await until(async () => (await page.evaluate(() => window.kicadProject.schViewport()))[0] > fitScale * 1.5);
  const ring = await page.locator("#sch-overlay .flash.focus").count();
  check("agent `focus <REF>` zooms + rings the symbol", focusReply.ok && !!zoomed && ring === 1, `${ref}: ${focusReply.message}`);
  await page.screenshot({ path: path.join(outDir, "3-focus.png") });

  // 4. Caption.
  show("say", "Walking through the design");
  const cap = await until(() => page.locator("#caption.on").textContent().catch(() => ""));
  check("agent `say` shows a caption", !!cap && cap.includes("Walking through"), cap || "");

  // 5. Browser navigates (tree click) → the agent can read where the human is.
  const last = s0.sheets[s0.sheets.length - 1];
  await page.locator("#sheet-tree .nav-row").nth(s0.sheets.length - 1).click();
  const seen = await until(() => {
    const s = show("status");
    return s.present.view.key === last.key && s.present.by === "ui" ? s : null;
  });
  check("UI tree click is visible to `pcbui show status`", !!seen, seen?.present?.title);

  // 6. Command box → same command language.
  await page.locator("#cmd").fill(`sheet ${s0.sheets[0].path}`);
  await page.locator("#cmd").press("Enter");
  const boxed = await until(async () => (await page.evaluate(() => window.kicadProject.schKey())) === s0.sheets[0].key);
  check("UI command box runs presenter commands", !!boxed);

  // 7. Board (if the project has one): agent `board` → canvas shown.
  if (hasBoard) {
    show("board");
    const onBoard = await until(async () => !(await page.locator("#main").getAttribute("class")).includes("mode-sch"));
    await sleep(1500);
    await page.screenshot({ path: path.join(outDir, "7-board.png") });
    check("agent `board` switches to the board view", !!onBoard);
    const fitVp = await page.evaluate(() => window.kicadFollow.viewport());
    const fpRef = status0.board.footprints.find((r) => /^[A-Z]+\d+$/.test(r));
    const bf = show("focus", fpRef, "board");
    const bz = await until(async () => {
      const vp = await page.evaluate(() => window.kicadFollow.viewport());
      return vp[0] > fitVp[0] * 3 ? vp : null;
    });
    await sleep(800);
    await page.screenshot({ path: path.join(outDir, "7b-board-focus.png") });
    check("agent `focus <REF> board` zooms onto the footprint", bf.ok && !!bz, `${fpRef}: ${bf.message}`);
  }

  // 8. Agent edits a sub-sheet → pushed, tree marks it; with "jump to edited
  //    page" on, the browser switches to it and flashes the change.
  const subFile = path.join(work, status0.pages[1].file);
  const text = fs.readFileSync(subFile, "utf8");
  // A PLACED symbol's value (the first `(property "Value"` may sit in the
  // embedded lib_symbols cache, which isn't drawn).
  const placed = text.indexOf("(lib_id ");
  const re = /\(property "Value" "([^"]*)"/g;
  re.lastIndex = placed;
  const m = re.exec(text);
  const edited = text.slice(0, m.index) + `(property "Value" "${m[1]}_X"` + text.slice(m.index + m[0].length);
  fs.writeFileSync(subFile + ".tmp", edited);
  fs.renameSync(subFile + ".tmp", subFile);
  const jumped = await until(async () => {
    const k = await page.evaluate(() => window.kicadProject.schKey());
    const onSch = (await page.locator("#main").getAttribute("class")).includes("mode-sch");
    return onSch && k && k !== s0.sheets[0].key ? k : null;
  }, 10000);
  const flashes = await page.locator("#sch-overlay .flash.modified").count();
  const marked = await page.locator("#sheet-tree .nav-row.edited").count();
  await page.screenshot({ path: path.join(outDir, "8-edit.png") });
  check("sub-sheet edit: browser jumps to the page + flashes it", !!jumped && flashes > 0 && marked > 0, `flash=${flashes} marked=${marked}`);

  // 9. Unlinked viewers ignore the shared view; relinking snaps back.
  await page.locator("#linked").uncheck();
  const before = await page.evaluate(() => window.kicadProject.schKey());
  show("sheet", s0.sheets[0].path);
  await sleep(1200);
  const stayed = (await page.evaluate(() => window.kicadProject.schKey())) === before;
  await page.locator("#linked").check();
  const snapped = await until(async () => (await page.evaluate(() => window.kicadProject.schKey())) === s0.sheets[0].key);
  check("unlinked ignores agent nav; relink snaps to it", stayed && !!snapped);

  exitCode = results.every((r) => r.ok) ? 0 : 1;
} catch (e) {
  console.error("e2e crashed:", e);
  if (process.env.FOLLOW_DEBUG) console.error(serverLog);
} finally {
  await browser.close();
  server.kill();
  fs.writeFileSync(path.join(outDir, "results.json"), JSON.stringify(results, null, 2));
  console.log(`\n${results.filter((r) => r.ok).length}/${results.length} passed  (screenshots: ${path.relative(repo, outDir)})`);
  process.exit(exitCode);
}
