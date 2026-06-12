// wasm-side runner for the Phase-5 differential harness.
//
// Loads the REAL wasm module (wasm-bindgen `--target nodejs` pkg built by
// scripts/build-wasm-pkg.sh), then for one manifest case:
//
//   1. `vfs_mount_memory(SnapshotEntry[])` with the case's input files
//      (hierarchical schematics get every sheet + project-local sym libs —
//      the same file set the native runner stages), at the same `/`-rooted
//      paths;
//   2. `Session.mounted()` — the exact worker-seam construction path
//      (web/src/worker.ts);
//   3. runs the manifest's operation list (identical to native-ref.rs);
//   4. writes each result's bytes under <out>/<case>/<op>/...
//      (the `save` op result is collected through `vfs_take_dirty()`, i.e.
//      the MemFs write-behind log — the IndexedDB-tier flush path).
//
// One case per process: wasm linear memory never shrinks, so the driver
// (scripts/run-wasm-diff.sh) spawns a fresh Node per corpus file.
//
// Usage: node run.mjs <manifest.json> <case-id> <out-root> [pkg-dir]

import * as fs from "node:fs";
import * as path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

function fail(msg) {
  console.error(`run.mjs: ${msg}`);
  process.exit(1);
}

const [manifestPath, caseId, outRoot, pkgDirArg] = process.argv.slice(2);
if (!manifestPath || !caseId || !outRoot) {
  fail("usage: node run.mjs <manifest.json> <case-id> <out-root> [pkg-dir]");
}
const pkgDir = pkgDirArg ?? path.join(here, "pkg-node");

const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
const kase = manifest.cases.find((c) => c.id === caseId);
if (!kase) fail(`no case named ${caseId} in ${manifestPath}`);

// wasm-bindgen --target nodejs emits CommonJS; require() it (this also
// synchronously instantiates the wasm module and runs the start hook).
const require = createRequire(import.meta.url);
const pkg = require(path.join(pkgDir, "kicad_wasm.js"));

// ---- mount: SnapshotEntry[] over the worker seam ---------------------------
const entries = kase.files.map((rel) => ({
  path: `/${rel}`,
  kind: "file",
  data: new Uint8Array(fs.readFileSync(path.join(kase.root, rel))),
}));
pkg.vfs_mount_memory(entries);
const session = pkg.Session.mounted();

// Mount must NOT dirty (architecture §7): anything in the log here would mean
// the seeding path is broken.
{
  const dirt = pkg.vfs_take_dirty();
  if (dirt.length > 0) fail(`vfs_mount_memory dirtied the log: ${JSON.stringify(dirt.map((d) => d.path))}`);
}

// ---- open ------------------------------------------------------------------
const isBoard = kase.kind === "board";
const openName = isBoard ? `${kase.stem}.kicad_pcb` : `${kase.stem}.kicad_sch`;
const h = isBoard ? session.openBoard(openName) : session.openSchematic(openName);

const caseOut = path.join(outRoot, kase.id);

function writeOut(op, name, bytes) {
  const dir = path.join(caseOut, op);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, name), bytes);
}

function writeJson(op, name, value) {
  writeOut(op, name, JSON.stringify(value, null, 2) + "\n");
}

const NETLIST_FORMATS = {
  netlist_kicadsexpr: "kicad_sexpr",
  netlist_kicadxml: "kicad_xml",
  netlist_orcadpcb2: "orcad_pcb2",
  netlist_cadstar: "cadstar",
  netlist_pads: "pads",
  netlist_allegro: "allegro",
};

const FAB_OUTPUTS = {
  fab_excellon: "drill_excellon",
  fab_drillgbr: "drill_gerber",
  fab_pos: "position",
  fab_ipc356: "ipc_d356",
  fab_gencad: "gencad",
};

for (const op of kase.ops) {
  try {
    if (op === "save") {
      const outName = `${kase.stem}.out.kicad_pcb`;
      session.saveBoard(h, outName);
      // Collect the write through the dirty log — the same path the worker's
      // IndexedDB write-behind flush takes.
      const dirty = pkg.vfs_take_dirty();
      const put = dirty.find((d) => d.path === `/${outName}` && d.kind === "put-file");
      if (!put || !put.data) fail(`save: no put-file for /${outName} in dirty log (${JSON.stringify(dirty.map((d) => [d.kind, d.path]))})`);
      // atomic_write's temp file may surface as a (harmless, no-op) `delete`
      // record in the coalesced log — its put was coalesced away by the
      // rename. Anything else in the log is unexpected.
      const litter = dirty.filter(
        (d) => d.path !== `/${outName}` && !(d.kind === "delete" && /\/\.[^/]*\.tmp$/.test(d.path)),
      );
      if (litter.length > 0) fail(`save: unexpected dirty entries: ${JSON.stringify(litter.map((d) => [d.kind, d.path]))}`);
      writeOut(op, outName, put.data);
    } else if (op === "nets") {
      writeJson(op, "nets.json", session.boardGetNets(h));
    } else if (op === "items") {
      const items = session.boardGetItems(h, []);
      writeOut(op, "items.jsonl", items.map((it) => JSON.stringify(it) + "\n").join(""));
    } else if (op === "drc") {
      writeJson(op, "drc.json", session.runDrc(h, kase.pro ?? undefined, kase.dru ?? undefined));
    } else if (op === "plot_svg" || op === "plot_gerber" || op === "plot_dxf") {
      // Index-prefixed: single-document SVG mode yields one output per layer,
      // all sharing the single-mode file name (matches native-ref).
      const fmt = { plot_svg: "svg", plot_gerber: "gerber", plot_dxf: "dxf" }[op];
      const files = session.plotBoard(h, fmt, undefined);
      files.forEach((f, i) => writeOut(op, `${String(i).padStart(2, "0")}-${f.file_name}`, f.bytes));
    } else if (op in FAB_OUTPUTS) {
      const files = session.exportFab(h, FAB_OUTPUTS[op]);
      for (const f of files) writeOut(op, f.file_name, f.bytes);
    } else if (op === "zonefill_save") {
      session.refillZones(h);
      writeOut(op, `${kase.stem}.refilled.kicad_pcb`, session.boardToString(h));
    } else if (op === "hierarchy") {
      writeJson(op, "hierarchy.json", session.schHierarchy(h));
    } else if (op in NETLIST_FORMATS) {
      writeOut(op, "netlist.txt", session.schNetlist(h, NETLIST_FORMATS[op]));
    } else if (op === "erc") {
      writeJson(op, "erc.json", session.runErc(h, undefined));
    } else if (op === "sch_save") {
      writeOut(op, `${kase.stem}.out.kicad_sch`, session.schematicToString(h));
    } else if (op === "sch_plot_svg") {
      const files = session.plotSchematic(h, "svg");
      files.forEach((f, i) => writeOut(op, `${String(i).padStart(2, "0")}-${f.file_name}`, f.bytes));
    } else {
      fail(`unknown op ${op}`);
    }
  } catch (e) {
    // Structured ApiError objects serialize cleanly; anything else is a trap.
    fail(`case ${kase.id} op ${op} threw: ${JSON.stringify(e) ?? e}`);
  }
}

console.error(`run.mjs: case ${kase.id} ok (${kase.ops.length} ops)`);
