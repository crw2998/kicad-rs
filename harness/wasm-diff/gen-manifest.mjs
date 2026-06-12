// Generates harness/wasm-diff/manifest.json — the SHARED operation manifest
// both differential runners consume (native: crates/kicad-wasm/src/bin/
// native-ref.rs; wasm: harness/wasm-diff/run.mjs). Keeping the corpus +
// operation lists as data guarantees the two sides run literally the same
// parameterization.
//
// Corpus: the 14 boards + 7 schematics of the Phase-5 agent-4 differential
// tests (crates/kicad-wasm/tests/{board,sch}_differential.rs), extended with
// 12 more boards from the kicad-pcb oracle_resave list (incl. the large
// stonehenge and vme-wren; the 85 MB jetson board is deliberately skipped —
// mounting it into a Node-hosted wasm MemFs plus its parsed model exceeds the
// 3.8 GiB VM).
//
// Usage: node gen-manifest.mjs

import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

const KICAD = "/root/workspace/kicad";
const PCBNEW = `${KICAD}/qa/data/pcbnew`;
const DEMOS = `${KICAD}/demos`;
const NETLISTS = `${KICAD}/qa/data/eeschema/netlists`;

const BOARD_OPS_FULL = [
  "save", "nets", "items", "drc",
  "plot_svg", "plot_gerber", "plot_dxf",
  "fab_excellon", "fab_drillgbr", "fab_pos", "fab_ipc356", "fab_gencad",
  "zonefill_save", // mutates the open board: always last
];
// vme-wren (69 MB board text): model + serialized copies of it are the RAM
// budget; restrict to the lifecycle ops and skip the double-load probe.
const BOARD_OPS_BIG = ["save", "nets"];

const SCH_OPS = [
  "hierarchy",
  "netlist_kicadsexpr", "netlist_kicadxml", "netlist_orcadpcb2",
  "netlist_cadstar", "netlist_pads", "netlist_allegro",
  "erc", "sch_save",
];
// SVG geometry is position/order-sensitive; legacy-format hierarchies mint
// fresh uuids per load and order some items by uuid, perturbing element order
// between two independent loads (documented by agent 4's plot test, which is
// likewise restricted to the modern-format demos).
const SCH_OPS_MODERN = [...SCH_OPS, "sch_plot_svg"];

function boardCase(id, root, stem, ops = BOARD_OPS_FULL, stabilityCheck = true) {
  const files = [`${stem}.kicad_pcb`];
  let pro = null;
  let dru = null;
  if (fs.existsSync(path.join(root, `${stem}.kicad_pro`))) {
    pro = `${stem}.kicad_pro`;
    files.push(pro);
  }
  if (fs.existsSync(path.join(root, `${stem}.kicad_dru`))) {
    dru = `${stem}.kicad_dru`;
    files.push(dru);
  }
  if (!fs.existsSync(path.join(root, `${stem}.kicad_pcb`))) {
    throw new Error(`missing board: ${root}/${stem}.kicad_pcb`);
  }
  return { id, kind: "board", root, stem, files, ops, pro, dru, stability_check: stabilityCheck };
}

function schCase(id, root, stem, ops) {
  // A hierarchy needs every sheet (+ any project-local symbol libs) present in
  // the VFS; mount the case directory's schematic-related file set. The native
  // runner stages the SAME list, so `source` paths and resolution match.
  const files = fs
    .readdirSync(root)
    .filter((f) =>
      f.endsWith(".kicad_sch") || f.endsWith(".kicad_sym") ||
      f.endsWith(".kicad_pro") || f === "sym-lib-table",
    )
    .sort();
  if (!files.includes(`${stem}.kicad_sch`)) {
    throw new Error(`missing schematic: ${root}/${stem}.kicad_sch`);
  }
  return { id, kind: "sch", root, stem, files, ops, pro: null, dru: null, stability_check: true };
}

const cases = [
  // ---- boards: agent-4 differential corpus (14) ---------------------------
  boardCase("issue12609", PCBNEW, "issue12609"),
  boardCase("issue1358", PCBNEW, "issue1358"),
  boardCase("issue14130", PCBNEW, "issue14130"),
  boardCase("issue14334", PCBNEW, "issue14334"),
  boardCase("issue15280", PCBNEW, "issue15280"),
  boardCase("issue16182", PCBNEW, "issue16182"),
  boardCase("fill_bad", PCBNEW, "fill_bad"),
  boardCase("intersectingzones", PCBNEW, "intersectingzones"),
  boardCase("issue12831", PCBNEW, "issue12831"),
  boardCase("issue18142", PCBNEW, "issue18142"),
  boardCase("ecc83-pp", `${DEMOS}/ecc83`, "ecc83-pp"),
  boardCase("pic_programmer", `${DEMOS}/pic_programmer`, "pic_programmer"),
  boardCase("microwave", `${DEMOS}/microwave`, "microwave"),
  boardCase("interf_u", `${DEMOS}/interf_u`, "interf_u"),
  // ---- boards: extension toward ~25 diverse (oracle_resave candidates) ----
  boardCase("issue4257", PCBNEW, "issue4257"),
  boardCase("issue8003", PCBNEW, "issue8003"),
  boardCase("issue12109", PCBNEW, "issue12109"),
  boardCase("issue3812", PCBNEW, "issue3812"),
  boardCase("padstacks", PCBNEW, "padstacks"),
  boardCase("complex_hierarchy_pcb", PCBNEW, "complex_hierarchy"),
  boardCase("soldermask_track_to_pad", PCBNEW, "soldermask_track_to_pad"),
  boardCase("component_classes_drc", PCBNEW, "component_classes_drc"),
  boardCase("issue5313", PCBNEW, "issue5313"),
  boardCase("stonehenge", PCBNEW, "stonehenge"), // large (1.9 MB)
  boardCase("video_pcb", `${DEMOS}/video`, "video"), // large (5.8 MB)
  boardCase("vme-wren", `${DEMOS}/vme-wren`, "vme-wren", BOARD_OPS_BIG, false), // 69 MB
  // ---- schematics: agent-4 differential corpus (7) ------------------------
  schCase("sch_complex_hierarchy", `${NETLISTS}/complex_hierarchy`, "complex_hierarchy", SCH_OPS),
  schCase("sch_bus_connection", `${NETLISTS}/bus_connection`, "bus_connection", SCH_OPS),
  schCase("sch_issue24330", `${NETLISTS}/issue24330`, "issue24330", SCH_OPS),
  schCase("sch_top_level_hier_pins", `${NETLISTS}/top_level_hier_pins`, "top_level_hier_pins", SCH_OPS),
  schCase("sch_video", `${NETLISTS}/video`, "video", SCH_OPS),
  schCase("sch_demo_complex_hierarchy", `${DEMOS}/complex_hierarchy`, "complex_hierarchy", SCH_OPS_MODERN),
  schCase("sch_demo_kit_dev_coldfire", `${DEMOS}/kit-dev-coldfire-xilinx_5213`, "kit-dev-coldfire-xilinx_5213", SCH_OPS_MODERN),
];

const here = path.dirname(fileURLToPath(import.meta.url));
const out = path.join(here, "manifest.json");
fs.writeFileSync(out, JSON.stringify({ cases }, null, 2) + "\n");
console.log(`wrote ${out}: ${cases.length} cases (${cases.filter((c) => c.kind === "board").length} boards, ${cases.filter((c) => c.kind === "sch").length} schematics)`);
