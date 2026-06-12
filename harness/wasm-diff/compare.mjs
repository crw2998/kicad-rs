// Byte-comparator + report generator for the Phase-5 wasm differential
// harness: compares the native-ref output tree against the wasm (Node) output
// tree, file by file, case by case, and writes harness/wasm-diff/RESULTS.md.
//
// Classification per (case, op):
//   EQUAL            every produced file is byte-identical.
//   NORMALIZED(ts)   identical after replacing wall-clock timestamps with a
//                    fixed token. The wasm build has no clock (epoch-stubbed
//                    `unix_now()`, docs/wasm-io-audit.md); the native runner
//                    emits the real date. This is the ONLY always-admissible
//                    normalization.
//   NORMALIZED(uuid) / NORMALIZED(uuid-order)
//                    identical after positional uuid normalization (and, for
//                    uuid-derived item order, sorted-line multiset compare).
//                    ONLY admissible when native-ref's double-load probe
//                    proved the input load-UNSTABLE (`_meta.json
//                    load_stable=false`): legacy-format files mint fresh v4
//                    uuids per load — parser nondeterminism documented by the
//                    agent-4 differential tests, not a wasm/native divergence.
//   DIFF             anything else: a real wasm/native divergence. Zero is
//                    the bar.
//
// Usage: node compare.mjs <manifest.json> <native-root> <wasm-root> [results.md]

import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const [manifestPath, nativeRoot, wasmRoot, resultsArg, onlyCase] = process.argv.slice(2);
if (!manifestPath || !nativeRoot || !wasmRoot) {
  console.error("usage: node compare.mjs <manifest.json> <native-root> <wasm-root> [results.md] [case-id]");
  process.exit(2);
}
const resultsPath = resultsArg ?? path.join(here, "RESULTS.md");
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
if (onlyCase) manifest.cases = manifest.cases.filter((c) => c.id === onlyCase);

// ---- normalizations ---------------------------------------------------------

// ISO-8601 date-times as emitted by kicad-plot's `iso8601_datetime('T'|' ')`
// (SVG <date>, gerber/excellon TF.CreationDate incl. the `+00:00`/`+0000`
// suffix variants, pos-file headers).
const TS_RE = /\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\+\d{2}:\d{2}|\+\d{4}|Z)?/g;
const UUID_RE = /[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}/g;

const normTs = (s) => s.replace(TS_RE, "<TS>");

/** Replace each distinct uuid with a positional token (@0, @1, ... in order of
 * first appearance) — structure and identity-relations preserved. */
function normUuid(s) {
  const map = new Map();
  return s.replace(UUID_RE, (u) => {
    if (!map.has(u)) map.set(u, `@${map.size}`);
    return map.get(u);
  });
}

const sortedLines = (s) => s.split("\n").sort().join("\n");

// ---- comparison core ---------------------------------------------------------

function listFiles(dir) {
  if (!fs.existsSync(dir)) return null;
  return fs.readdirSync(dir).filter((f) => fs.statSync(path.join(dir, f)).isFile()).sort();
}

/** Compare one op directory; returns {status, reason} */
function compareOp(caseId, op, loadStable) {
  const nDir = path.join(nativeRoot, caseId, op);
  const wDir = path.join(wasmRoot, caseId, op);
  // Runners only create an op dir when the op produces files, so a missing
  // dir means "zero output files" — identical zero-output on BOTH sides is
  // (vacuous) equality (e.g. gerber drill on a board with no holes to split
  // out). Asymmetric presence is a real divergence.
  const nFiles = listFiles(nDir) ?? [];
  const wFiles = listFiles(wDir) ?? [];
  if (nFiles.join("|") !== wFiles.join("|")) {
    return { status: "DIFF", reason: `file sets differ: native=[${nFiles}] wasm=[${wFiles}]` };
  }
  if (nFiles.length === 0) return { status: "EQUAL", reason: "no output files (both sides)" };

  let best = "EQUAL";
  for (const f of nFiles) {
    const nb = fs.readFileSync(path.join(nDir, f));
    const wb = fs.readFileSync(path.join(wDir, f));
    if (nb.equals(wb)) continue;

    const ns = nb.toString("utf8");
    const ws = wb.toString("utf8");
    if (normTs(ns) === normTs(ws)) {
      if (best === "EQUAL") best = "NORMALIZED(ts)";
      continue;
    }
    if (!loadStable) {
      const nu = normUuid(normTs(ns));
      const wu = normUuid(normTs(ws));
      if (nu === wu) {
        best = "NORMALIZED(uuid)";
        continue;
      }
      if (sortedLines(nu) === sortedLines(wu)) {
        best = "NORMALIZED(uuid-order)";
        continue;
      }
    }
    return { status: "DIFF", reason: `byte diff in ${f}: ${firstDiff(ns, ws)}` };
  }
  return { status: best, reason: "" };
}

/** Human-readable first difference between two strings (line granularity). */
function firstDiff(a, b) {
  const al = a.split("\n");
  const bl = b.split("\n");
  const n = Math.max(al.length, bl.length);
  for (let i = 0; i < n; i++) {
    if (al[i] !== bl[i]) {
      const trim = (s) => (s === undefined ? "<absent>" : s.length > 160 ? s.slice(0, 160) + "..." : s);
      return `line ${i + 1}:\n      native: ${trim(al[i])}\n      wasm:   ${trim(bl[i])}`;
    }
  }
  return "lengths differ only in trailing newline?";
}

// ---- drive -------------------------------------------------------------------

const rows = [];
const diffs = [];
for (const kase of manifest.cases) {
  const metaPath = path.join(nativeRoot, kase.id, "_meta.json");
  let loadStable = true;
  if (fs.existsSync(metaPath)) {
    loadStable = JSON.parse(fs.readFileSync(metaPath, "utf8")).load_stable;
  }
  for (const op of kase.ops) {
    const { status, reason } = compareOp(kase.id, op, loadStable);
    rows.push({ caseId: kase.id, kind: kase.kind, op, status, loadStable });
    if (status === "DIFF") diffs.push({ caseId: kase.id, op, reason });
  }
}

const counts = {};
for (const r of rows) counts[r.status] = (counts[r.status] ?? 0) + 1;

// ---- report ------------------------------------------------------------------

let md = "";
md += "# wasm vs native differential results (Phase-5 keystone)\n\n";
md += `_Generated ${new Date().toISOString()} by harness/wasm-diff/compare.mjs._\n\n`;
md += `Corpus: ${manifest.cases.filter((c) => c.kind === "board").length} boards + `;
md += `${manifest.cases.filter((c) => c.kind === "sch").length} schematics; `;
md += `${rows.length} (case, operation) comparisons.\n\n`;
md += "## Summary\n\n| status | count |\n|---|---|\n";
for (const [k, v] of Object.entries(counts).sort()) md += `| ${k} | ${v} |\n`;
md += "\nNormalization envelope (nothing else is admitted):\n";
md += "- **ts**: the wasm build has no wall clock (`unix_now()` epoch-stubbed); native emits the real date. Timestamps are tokenized before comparing.\n";
md += "- **uuid / uuid-order**: admitted ONLY for inputs whose native double-load probe shows unstable serialization (`load_stable=false` in `_meta.json`): legacy-format files mint fresh v4 uuids per load (and order some items by uuid). Positional uuid tokens; sorted-line multiset where order is uuid-derived.\n\n";
md += "## Per-operation table\n\n| case | kind | op | result |\n|---|---|---|---|\n";
for (const r of rows) {
  md += `| ${r.caseId} | ${r.kind} | ${r.op} | ${r.status} |\n`;
}
if (diffs.length > 0) {
  md += "\n## DIFF details\n\n";
  for (const d of diffs) {
    md += `### ${d.caseId} / ${d.op}\n\n\`\`\`\n${d.reason}\n\`\`\`\n\n`;
  }
}
fs.writeFileSync(resultsPath, md);

console.log(`compare.mjs: ${rows.length} comparisons:`);
for (const [k, v] of Object.entries(counts).sort()) console.log(`  ${k}: ${v}`);
console.log(`report: ${resultsPath}`);
if (diffs.length > 0) {
  console.log("\nDIFFs:");
  for (const d of diffs) console.log(`  ${d.caseId}/${d.op}: ${d.reason.split("\n")[0]}`);
  process.exit(1);
}
