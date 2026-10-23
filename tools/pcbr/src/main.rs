//! `pcbr` — a PCB routing harness for an LLM agent (Phase 1: a board renderer
//! with routing overlays + a metric surface). Hand-rolled arg dispatch; every
//! query speaks both a short human line and `--json`.
//!
//! The command list is NOT duplicated here — it went stale. It lives once, in
//! the `COMMANDS` / `SECTIONS` tables below, which are what `pcbr --help`
//! prints. [R3-20]

// Dead-code detection stays LIVE (no crate-wide `#![allow(dead_code)]`): the few
// helpers that intentionally exceed current use carry a PER-ITEM
// `#[allow(dead_code)]` with a one-line why, so a NEWLY dead item is still
// flagged. [review A9]

// Native global allocator (mimalloc; root Cargo.toml note). Not on wasm32.
#[cfg(not(target_arch = "wasm32"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod autoroute;
mod clean;
mod conflicts;
mod connect;
mod fab;
mod fab_profiles;
mod fill;
mod footprint_query;
mod freeze;
mod geom;
mod identity;
mod init;
mod islands;
mod load;
mod merge;
mod metrics;
mod netcheck;
mod netindex;
mod netclass;
mod netlist;
mod outline;
mod pad_edit;
mod partition;
mod place;
mod query;
mod relayer;
mod render;
mod route;
mod route_path;
mod rule_probe;
mod score;
mod state_tag;
mod suggest;
mod text_edit;
mod util;
mod vias;
mod zone;

use std::process::Command;

use load::{die, find_pad, iu_mm, load, split_ref_pin};
use render::{render_svg, RenderOpts};

// ===========================================================================
// HELP [R3-20] — read this before you add help text.
//
// The manual used to be ONE flat `const USAGE` string (~1380 lines, ~100 KB)
// that `--help`, `<cmd> --help` AND the unknown-command error each printed in
// full. Two cohorts of field agents reported the same three consequences:
// `route --help | head -3` showed the global banner, reading one command's
// section meant `sed -n 'A,Bp'` on a dumped file, and a typo'd subcommand
// buried its own error under 700 lines. Paging `--help` also blew a 29 KB
// tool-output limit.
//
// The PROSE is unchanged — agents called it accurate and authoritative. Only
// the access changed: it is a table of `Section`s keyed by topic, and
// `print_help` serves the index, one topic, or the lot.
//
// TO ADD HELP FOR A NEW COMMAND: add a `Section` (in manual order) AND a
// `CommandHelp` row. `tests/section_35_help.rs` fails if you add a dispatch
// arm without an index row, or vice versa.
// TO EDIT EXISTING HELP: edit the section body in place. Bodies are RAW
// strings (`r#"…"#`), so a `"` in your text no longer breaks the build — that
// was the trap in the old escaped literal. `"#` is the only forbidden
// sequence. Keep the `  pcbr <cmd>` synopsis indent: it is the greppable
// table of contents and three tests slice on it.
// ===========================================================================

/// The one-line banner every help form starts with.
const BANNER: &str = "pcbr — PCB routing harness (render + metrics + routing)";

/// A command as the `--help` index lists it. (`Command` is `std::process::Command`
/// in this file, hence the suffix.) [R3-20]
///
/// `main`'s dispatch `match` and this table are kept in step by
/// `tests/section_35_help.rs::help_index_covers_every_dispatched_command`,
/// which parses the match arms out of this very file — so a new subcommand
/// that is not indexed here fails the suite rather than going undocumented.
struct CommandHelp {
    /// The name `main` dispatches on.
    name: &'static str,
    /// Other names `main` routes to the same handler.
    aliases: &'static [&'static str],
    /// One line for the index. Keep it inside ~60 columns.
    summary: &'static str,
    /// Guide topics worth reading next (`pcbr help <topic>`).
    see_also: &'static [&'static str],
    /// Index grouping; a label only, it carries no behaviour.
    group: &'static str,
}

/// A section of the manual, in the order `--help --all` prints it.
///
/// `topics` are the names that select it: command names, or a guide topic.
/// A section may answer for several commands (`tags`/`history`), and a command
/// may own several sections (`zone`, `via`) — both are printed in file order.
struct Section {
    topics: &'static [&'static str],
    body: &'static str,
}

/// Guide topics: reachable with `pcbr help <topic>`, not dispatchable.
const GUIDES: &[(&str, &str)] = &[
    ("placement", "The place -> check -> look -> route loop; read it before routing"),
    ("write-safety", "How a stale write is refused, and how writers serialise"),
];

const COMMANDS: &[CommandHelp] = &[
    CommandHelp { name: "init", aliases: &[], summary: "Build a routable board from a netlist (.net or .kicad_sch)", see_also: &["placement"], group: "board setup" },
    CommandHelp { name: "relayer", aliases: &[], summary: "Change the copper layer count (2 -> 4), copper left intact", see_also: &[], group: "board setup" },
    CommandHelp { name: "netcheck", aliases: &[], summary: "Compare the board to the netlist, pad for pad", see_also: &[], group: "board setup" },
    CommandHelp { name: "outline", aliases: &[], summary: "Redraw the Edge.Cuts outline after init", see_also: &["placement"], group: "board setup" },
    CommandHelp { name: "render", aliases: &[], summary: "Draw the board to SVG/PNG (copper, ratsnest, refs, silk)", see_also: &[], group: "inspect" },
    CommandHelp { name: "status", aliases: &[], summary: "Completion %, per-net breakdown, DRC rollup", see_also: &[], group: "inspect" },
    CommandHelp { name: "ratsnest", aliases: &[], summary: "The still-needed connections, one MST edge each", see_also: &[], group: "inspect" },
    CommandHelp { name: "locate", aliases: &[], summary: "What is at a pad/point/region, and where a via fits", see_also: &[], group: "inspect" },
    CommandHelp { name: "drc", aliases: &[], summary: "Run DRC and list every violation, errors first", see_also: &[], group: "inspect" },
    CommandHelp { name: "list", aliases: &[], summary: "Every ref and net on the board, with pad counts", see_also: &[], group: "inspect" },
    CommandHelp { name: "footprint", aliases: &[], summary: "A library footprint's pad geometry before it is placed", see_also: &[], group: "inspect" },
    CommandHelp { name: "dump", aliases: &[], summary: "Every track/arc/via laid on one net, with coordinates", see_also: &[], group: "inspect" },
    CommandHelp { name: "conflicts", aliases: &[], summary: "Count inter-net copper collisions (the merge gate)", see_also: &[], group: "inspect" },
    CommandHelp { name: "score", aliases: &[], summary: "One rollup: completion, DRC, length, vias, quality", see_also: &[], group: "inspect" },
    CommandHelp { name: "route", aliases: &[], summary: "Route one pad-to-pad connection with PNS shove", see_also: &["placement"], group: "route" },
    CommandHelp { name: "autoroute", aliases: &[], summary: "Route the whole ratsnest greedily, no agent in the loop", see_also: &["placement", "write-safety"], group: "route" },
    CommandHelp { name: "route-net", aliases: &[], summary: "Route just one net, shortest edge first", see_also: &[], group: "route" },
    CommandHelp { name: "via", aliases: &[], summary: "Drop one through via (a stitch); --remove deletes one", see_also: &[], group: "route" },
    CommandHelp { name: "rip", aliases: &[], summary: "Remove a net's tracks (and optionally its vias)", see_also: &[], group: "remove copper" },
    CommandHelp { name: "remove-track", aliases: &["untrack"], summary: "Delete the single track segment under a point", see_also: &[], group: "remove copper" },
    CommandHelp { name: "remove-via", aliases: &["unvia"], summary: "Delete the single via nearest a point", see_also: &[], group: "remove copper" },
    CommandHelp { name: "edit-vias", aliases: &[], summary: "Batch-resize vias to net-class or a given size", see_also: &[], group: "remove copper" },
    CommandHelp { name: "clean", aliases: &[], summary: "Sweep dangling copper status and conflicts cannot see", see_also: &[], group: "remove copper" },
    CommandHelp { name: "undo", aliases: &[], summary: "Restore the previous write's result", see_also: &["write-safety"], group: "history" },
    CommandHelp { name: "restore", aliases: &[], summary: "Restore a tag or checkpoint by name, byte for byte", see_also: &[], group: "history" },
    CommandHelp { name: "tags", aliases: &[], summary: "The tag history newest-first, with each state metrics", see_also: &[], group: "history" },
    CommandHelp { name: "history", aliases: &[], summary: "Same listing as tags; --prune GCs unreachable tags", see_also: &[], group: "history" },
    CommandHelp { name: "checkpoint", aliases: &[], summary: "Pin the current tag as a named milestone", see_also: &[], group: "history" },
    CommandHelp { name: "fill", aliases: &[], summary: "Refill the copper pours (run after laying copper)", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "unfill", aliases: &[], summary: "Drop the pour copper, keep the zone outlines", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "islands", aliases: &[], summary: "Report a pour's electrically separate regions", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "zones", aliases: &[], summary: "Enumerate every zone and rule area, with fill state", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "zone", aliases: &[], summary: "Add a pour or keepout; edit or remove an existing zone", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "set-zone-connect", aliases: &[], summary: "Set a pad's local zone-connection override", see_also: &[], group: "zones and fills" },
    CommandHelp { name: "text", aliases: &[], summary: "Move/rotate/hide a footprint's reference or value text", see_also: &[], group: "silkscreen" },
    CommandHelp { name: "silk", aliases: &[], summary: "List or edit a footprint's own silkscreen graphics", see_also: &[], group: "silkscreen" },
    CommandHelp { name: "gerbers", aliases: &[], summary: "Plot gerbers (and drill files) into a directory", see_also: &[], group: "fabrication" },
    CommandHelp { name: "render-gerber", aliases: &[], summary: "Rasterise plotted gerbers, one PNG per layer", see_also: &[], group: "fabrication" },
    CommandHelp { name: "place", aliases: &[], summary: "Move or rotate one footprint, or apply a plan file", see_also: &["placement"], group: "placement" },
    CommandHelp { name: "autoplace", aliases: &[], summary: "Naive seed placement onto a grid", see_also: &["placement"], group: "placement" },
    CommandHelp { name: "place-check", aliases: &[], summary: "Pre-route routability: overlaps, offboard, crossings", see_also: &["placement"], group: "placement" },
    CommandHelp { name: "partition", aliases: &[], summary: "Split the ratsnest into tiles for parallel routing", see_also: &["write-safety"], group: "board structure" },
    CommandHelp { name: "merge", aliases: &[], summary: "Fold a routed cluster copy back into the base board", see_also: &["write-safety"], group: "board structure" },
    CommandHelp { name: "freeze", aliases: &[], summary: "Lock tracks so the router routes around them", see_also: &[], group: "board structure" },
    CommandHelp { name: "netclass", aliases: &[], summary: "Create/edit a net class and assign nets (.kicad_pro)", see_also: &[], group: "design rules" },
    CommandHelp { name: "rules", aliases: &[], summary: "Read or write the board's DRC minimums (.kicad_pro)", see_also: &[], group: "design rules" },
];

/// The manual. Bodies are verbatim; do not reflow them. To document a NEW
/// command, add a `Section` here AND a `CommandHelp` row above.
const SECTIONS: &[Section] = &[
    Section { topics: &["init"], body: r#"  pcbr init     (--net FILE.net | --sch FILE.kicad_sch) [--fp-dir DIR]
                [--outline WxH] [--fab PROFILE] [--layers N] --out B.kicad_pcb
                [--json]
                  Build a routable board from a kicadsexpr netlist: resolve each
                  component's footprint from <fp-dir>/<LIB>.pretty/<NAME>.kicad_mod
                  (default /usr/share/kicad/footprints), seed-place the parts
                  INSIDE the outline (row-major shelf packing of each part's
                  bbox, tallest first; a seed only — refine with place/autoplace),
                  assign nets pad-by-pad, and draw a default Edge.Cuts rectangle
                  (--outline WxH mm, default 100x80). If the parts cannot fit
                  the outline, the overflow refs are listed in a stderr WARNING
                  and in seed_offboard (exit status unchanged). --sch shells to kicad-cli-rs
                  to produce the .net first. --fab PROFILE (jlcpcb|standard)
                  writes that fab's min track/clearance/annular/drill/via into the
                  sibling .kicad_pro (board.design_settings.rules — where KiCad
                  keeps DRC minimums; the .kicad_pcb carries none) and seeds the
                  Default net-class via there (e.g. 0.6/0.3), so plain `drc` and
                  `drc --fab PROFILE` gate at the same minimums from the start.
                  (The seeded default track width is in-memory only.) Existing
                  board: `pcbr rules --board B --fab PROFILE`.
                  --layers N (default 2, even) sets the copper layer count: N=4
                  enables In1.Cu/In2.Cu and emits a 4-layer stackup so the board
                  is routable on inner layers. Reports {layers,components,
                  resolved,unresolved,nets,pads,nodes_unmatched,outline_mm,
                  seed_offboard}; exits non-zero
                  on any unresolved footprint or unmatched node.
"# },
    Section { topics: &["relayer"], body: r#"  pcbr relayer  --board B --layers N [--out FILE] [--json]
                  Escalate (or guardedly reduce) a board's copper layer count to
                  N (even). Increasing (e.g. 2 -> 4) enables the inner copper
                  layers and rebuilds the stackup while leaving ALL existing
                  copper untouched (tracks/zones reference layers by id), so a
                  routed 2-layer board escalates to 4 without disturbing its
                  copper. A DECREASE is refused if any copper lives on a layer
                  that would be removed (reports the offending layers, exits
                  non-zero). Reports {ok,from,to}. Snapshots before an in-place
                  write. (Manual 2->4 escalation valve: relayer 4, then re-route
                  the residual on In1.Cu, then fill + drc.)
"# },
    Section { topics: &["netcheck"], body: r#"  pcbr netcheck --board B (--net FILE.net | --sch FILE.kicad_sch) [--json]
                  The correctness guard: compare the board's net membership to
                  the netlist's PAD-FOR-PAD (per net NAME, the set of ref.pin
                  pads — not just counts). Reports {ok,nets,pads,mismatches};
                  exits non-zero (ok:false) on any disagreement.
"# },
    Section { topics: &["render"], body: r#"  pcbr render   --board B --out FILE [--layers F.Cu,B.Cu] [--ratsnest] [--grid]
                [--refs] [--silk] [--net NAME|CODE] [--connection R1.1-C2.2]
                [--area x0,y0,x1,y1] [--no-sidecar]
                  Render to FILE.svg or FILE.png. A .png is rasterised via an
                  intermediate sibling .svg; --no-sidecar deletes that .svg after
                  the PNG is written, leaving only the requested image.
                  --layers defaults to EVERY ENABLED COPPER LAYER of the board
                  (so a 4-layer board shows In1.Cu/In2.Cu without being asked);
                  it also accepts F.SilkS / B.SilkS (or F.Silkscreen /
                  B.Silkscreen), and --silk is shorthand for adding both.
                  SILKSCREEN IS REAL: the silk layers and --refs draw each
                  footprint's stored reference/value fields, its fp_texts and
                  its silk graphics as the newstroke glyphs DRC collides — at
                  their stored position, size, rotation, layer and visibility.
                  So `text --ref R1 --at 32,27` MOVES in the next render, and
                  `text --hide` removes the text from a silk-layer render
                  (--refs keeps a hidden refdes, ghosted, so parts stay
                  identifiable). Each text is one <g class="silk-text"|
                  "refdes" data-ref data-field data-at data-text> in the SVG,
                  so the position can also be checked without a rasteriser.
                  The default view bounds the BOARD OUTLINE (Edge.Cuts) together
                  with the pads and tracks, so the whole board edge is always in
                  frame; --area x0,y0,x1,y1 overrides it for a deliberate crop.
                  Pads are drawn at their real ROTATION (a 90°/270° connector or
                  SOIC shows separate pads, not one bar) and vias at their
                  padstack DIAMETER with the drill hole knocked out — not at the
                  track width.
                  PNG output REQUIRES cairosvg (a `cairosvg` executable, or the
                  python3 module: apt-get install python3-cairosvg); without it
                  render exits 2 before writing anything. .svg needs nothing.
"# },
    Section { topics: &["status"], body: r#"  pcbr status   --board B [--region x0,y0,x1,y1] [--fab PROFILE] [--json]
                  Completion + per-net breakdown. --region (mm) scopes the
                  completion metric to a fan-out tile: only ratsnest edges with
                  BOTH endpoints in-rect count as unconnected, and only in-rect
                  pads feed the connection denominator + by_net (the cheap
                  "is my tile done?" self-check). Track length / vias / DRC
                  totals stay board-wide. --fab PROFILE counts DRC errors against
                  that fabrication profile's minimums (see `drc --fab`).
                  FILLED POURS COUNT AS CONNECTIONS: a pad touched by its net's
                  FILLED pour is connected through the pour, exactly as KiCad's
                  ratsnest treats it, so `routed`/`unconnected` (and `ratsnest`)
                  are a claim about the board AS CURRENTLY FILLED. An unfilled or
                  stale pour connects nothing: `zone` alone changes no count,
                  `fill` can drop a net's unconnected edges to 0 with no tracks,
                  and `unfill` puts them back. Run `fill` before trusting 100%.
                  IS THE BOARD CLEAN? Gate on `clean`, not on a count.
                  drc_errors is every Error-severity DRC finding INCLUDING the
                  connectivity ones (unconnected_items), so it equals `drc`'s own
                  errors number — it used to count only the geometry providers
                  and read 0 on a board `drc` called 7 errors. drc_warnings is
                  the Warning total. `clean` is true only when there are 0 DRC
                  errors, 0 still-open connections, AND no warning that leaves
                  real copper on the finished board (a via_dangling is a WARNING
                  and is a drill the fab will really make); silkscreen and fab-
                  text warnings do not block it, and an unrecognised warning type
                  does, so a new check can never silently widen "clean".
                  clean_blockers names each fact that is in the way, with counts
                  and the DRC types involved; drc_by_type is the full per-type
                  breakdown. Under --region the connection part of `clean` is
                  tile-scoped while the DRC part stays board-wide, exactly as
                  drc_errors already was.
"# },
    Section { topics: &["ratsnest"], body: r#"  pcbr ratsnest --board B [--net NAME|CODE] [--json]
                  The still-needed connections (one per-net MST edge each). JSON is
                  a bare list of {net,name,a:{ref,pad,x,y},b:{ref,pad,x,y},len_mm}.
                  DETERMINISTIC: the same board always yields the same edges in
                  the same order (by net code, then MST order from the net's
                  smallest ref.pin) and the same orientation — `a` is the
                  lexicographically smaller (ref, pad), which is also `route`'s
                  canonical direction. Equal-length ties break on ref.pin, never
                  on hash or file order. A pad whose NUMBER is shared with
                  another pad of the same footprint (four USB-C shields all
                  numbered S1, a tact switch's two `1`s) is named `S1#2` — the
                  form `route --from/--to` addresses exactly that pad with.
"# },
    Section { topics: &["locate"], body: r#"  pcbr locate   --board B (--ref R.N | --ref R | --at x,y) [--json]
  pcbr locate   --board B --region x0,y0,x1,y1 [--limit N] [--json]
  pcbr locate   --board B --region x0,y0,x1,y1 --grid P [--net N]
                [--width W [--layer L]] [--json]
                  --region lists EVERY copper item touching the rectangle (mm):
                  pads, vias, track segments/arcs, zone fills (per zone+layer,
                  with the fill's bbox and % coverage INSIDE the region) and
                  keepouts — each with net, layer(s), kind and geometry. Capped
                  at --limit N rows (default 100; total/by_kind always count all).
                  A `keepout` row reports the rule area's `forbids` list, its
                  `outline_bbox_mm` and, when it ships inside a footprint (an RF
                  module's antenna keep-out), `owner: REF`. Footprint-owned ones
                  were missing before — the biggest obstacle on a real 4-layer
                  board did not appear here at all.
                  --grid P answers "where in this region may a via / a track of
                  width W legally go?": a P mm occupancy grid whose cell is '.'
                  when the probe CENTRED there breaks no rule. The probe is a
                  through via of --net's class size (default), or a track of
                  --width W mm on --layer L (default F.Cu). Rules are the DRC
                  engine's own (clearance, hole_clearance, hole_to_hole,
                  edge_clearance, keepouts), resolved per pair from the net
                  classes. Legend: . free, o free and touching own-net copper,
                  # other-net clearance, h hole, E edge/outside, K keepout.
                  Zone POURS are not obstacles (a refill knocks out around new
                  copper). Without --net EVERY copper item is an obstacle. At
                  most 80x60 cells per call (a bigger request is refused with
                  the pitch that fits); also lists the free points nearest the
                  region centre.
                  This is the fastest way out of a `route` no_copper / no_path
                  or a refused `via`: ask where the probe fits instead of
                  nudging a coordinate and re-running `drc`. JSON carries the
                  grid twice — `grid` (bare row strings) and `grid_rows`
                  [{row, y_mm, cells}] with `col_x_mm`, so a cell maps back to
                  mm without re-deriving it from the pitch — plus
                  `keepouts_tested` (the rule areas that forbid this probe, so
                  `K`'s presence or absence is checkable).
                  --ref R.N locates a single pad and reports its position, NET
                  and LAYER; --ref R (no .pin) reports the footprint's PLACEMENT
                  — {footprint (lib id), at:[x,y] (its origin), rotation (deg),
                  side (front|back), courtyard_mm:[x0,y0,x1,y1] (null when the
                  part draws none), bbox_mm (pads+graphics)} — and then every
                  pad. Each pad row carries {pin, x, y, net, layer (COPPER
                  layers), layers (EVERY layer it occupies), copper (bool), type
                  (smd|thru_hole|np_thru_hole|connect), rotation, ref}, so a
                  paste-only thermal pad or an NPTH mounting hole reads as what
                  it is instead of a row with empty fields. `ref` is the UNIQUE
                  reference for that pad — `J1.S1#3` when the footprint has
                  several pads sharing a number — and is what `route --from/--to`
                  (and `rip --connection`) must be given to address it. --ref
                  also accepts those forms: `J1.S1#3`, or `J1.S1@x,y` for the
                  pad numbered S1 nearest that mm point. --at x,y reports the
                  copper OCCUPANT at the point (the via or trace segment covering
                  it, with net + layer — `items`), plus the nearest pad as
                  context.
"# },
    Section { topics: &["drc"], body: r#"  pcbr drc      --board B [--region x0,y0,x1,y1] [--fab PROFILE] [--quick]
                [--limit N] [--floor [--floor-width W_mm]] [--json]
                  Run DRC and report the violations: every rule type (errors AND
                  warnings) plus one unconnected_items error per missing
                  connection. Rows are listed ERRORS FIRST (stable within a
                  severity) and capped at --limit N (default 50); the cap applies
                  after that ordering, so a warning never displaces an error.
                  JSON: {count, errors, warnings (totals, never capped), by_type
                  {type: n}, shown (rows in violations), truncated (bool), limit,
                  by_rule {"type: rule": n}, rules {project, rule_file},
                  unrouted, unconnected, complete, scope, violations:[{severity,
                  comment,type,message,rule,at:[{what,x,y,uuid}]}]}; text prints a
                  "… N more not shown" line when truncated. Every row carries
                  `at` — an unconnected_items row is anchored at the two ratsnest
                  endpoints of its missing connection. `scope` states what
                  `count` covers ({counts:"all_violations", types:null (= every
                  type), includes_unconnected:true, quick, region}); `conflicts`
                  emits the same shape for its narrower count, so on one board
                  conflicts.count = sum of drc.by_type over conflicts.scope.types.
                  --region (mm)
                  reports only violations whose marker position falls inside the
                  tile (position-filtered via each violation's affected items).
                  --fab PROFILE (jlcpcb|standard) gates DRC against that fab's
                  min clearance/track/annular/drill/via INSTEAD OF the board's
                  own (including any the .kicad_pro sets) — run on a clone, so
                  nothing on disk is modified. A profile can be LOOSER than the
                  board: each minimum it relaxes is listed (text NOTE line;
                  --json `fab_relaxes: [{constraint, board_mm, profile_mm}]`),
                  and passing `--fab` then does not imply a plain `drc` pass. To
                  adopt the profile as the board's own rules: `pcbr rules --fab`.
                  Vias with no annular ring (size 0 / diameter <= drill) collide
                  with nothing, so they can HIDE clearance violations; any are
                  listed as a WARNING (--json `degenerate_vias`), also under
                  --quick and in `conflicts`.
                  --quick runs only the clearance/connectivity subset (skips the
                  track-width/annular/hole/via/text dimensional checks) so a
                  dense routing loop can self-check fast; full set is the default.
                  CUSTOM RULES: a sibling <board>.kicad_dru (same stem, KiCad's
                  custom-rules file) is loaded with the .kicad_pro and binds
                  everywhere the project does — drc/status/conflicts, fill (pours
                  pull back to rule clearances), and route/autoroute (the router
                  shoves to rule clearances, not just netclass ones). `rules.
                  rule_file` names it; each row's `rule` names the rule that set
                  the violated constraint. A rule file that fails to parse or
                  compile stops every command with the engine's messages; it is
                  never silently ignored. Creepage clauses parse but the creepage
                  check itself is not implemented (pair them with clearance).
                  CLEARANCE OVERRIDES: a pad's own (clearance …), else its
                  footprint's, wins over every custom rule (KiCad semantics;
                  only the board minimum clamps it). drc prints one WARNING per
                  footprint (or pad) whose override is smaller than a rule it
                  replaces, e.g. "U103: footprint clearance 0.200 mm overrides
                  rule 'HV-GND outer' (2.500 mm, e.g. against GND) for 7
                  pad(s)" (--json `clearance_overrides`). The violation counts
                  still use the override; remove it from the footprint to get
                  the rule.
                  --floor lists PACKAGE-FLOOR pads: pads whose net must leave
                  the part but where every point of the pad is closer to an
                  other-net pad of the SAME footprint than the rule allows for
                  the track/via that connects it (the footprint's own pads are
                  exempt from each other; the connecting copper is not). No
                  routing can connect such a pad; `route` names them in its
                  refusal. Judged for a track of the board's minimum width
                  (--floor-width W to change), on every copper layer the pad is
                  flashed on, from the rules and footprints alone (no other
                  copper). --json `floor: {width_mm, pads, rows:[{pad, net,
                  value, width_mm, layers:[{layer, blocked_by:[{pad, net, rule,
                  required_mm, farthest_mm}]}]}]}`.
"# },
    Section { topics: &["route"], body: r#"  pcbr route    --board B --from R.1 --to C.2 [--layer F.Cu] [--width W_mm]
                [--waypoints "x,y;x,y"] [--waypoint-leg from|middle|to]
                [--via-at "x,y"] [--via2-at "x,y"]
                [--via-size D_mm] [--via-drill d_mm] [--allow-conflicts]
                [--max-detour R|off] [--parallel] [--no-retry]
                [--progress] [--progress-file FILE] [--timeout SECONDS]
                [--suggest] [--dry-run] [--out FILE] [--json]
                  Route from-pad to to-pad with PNS shove. On a completing
                  route, commits copper + writes the board (snapshots first);
                  reports {completed,length_mm,segments,vias,shoved}. A
                  non-completing route writes nothing and exits non-zero.
                  --dry-run computes the route without writing: a completing dry
                  run reports the computed length_mm/segments/vias (what a real
                  run would commit) with copper_added:false.
                  PATH QUALITY: JSON adds straight_mm (pad-centre distance),
                  detour_ratio (length_mm / straight_mm; null if nothing laid)
                  and detour_excessive (an egregious wrap-around, also a text
                  WARNING). TWO ways in, because the ratio alone is blind to
                  LONG connections: ratio >= 2.0 AND >= 3 mm longer, OR
                  >= +20 mm of wasted copper at >= 1.35x whatever the ratio.
                  R6-01: trailcam's worst camera wrap was 103.0 mm laid for pads
                  51.6 mm apart -- +51 mm of copper -- and reported
                  detour_excessive false at 1.996x, so an agent gating on
                  excessive_detours passed a board full of wraps. The 20 mm is
                  measured: a GOOD route of that same bus wasted at most 13.6 mm
                  on any one connection. This is the REPORTING flag only; what
                  is REFUSED is --max-detour (below), still 3.0. With --waypoints
                  or --suggest it adds waypoints:[{x,y,leg,layer,visited,
                  distance_mm,tolerance_mm}] + waypoints_dropped: a waypoint is
                  visited when the copper this route laid ON THAT LEG'S LAYER
                  passes within one track width (tolerance_mm) of it — a trace
                  that runs under the point on the OTHER side of the board is
                  not a visit. The router may abandon a hint it cannot honour and
                  still connect — waypoints_dropped > 0 (text: NOT VISITED) says
                  so.
                  WAYPOINT LEGS: a route is 1, 2 or 3 fixed legs and a waypoint
                  steers exactly ONE of them:
                    same-layer (both pads on the routed layer, no via)
                      -> one leg; every waypoint steers it.
                    cross-layer (pads on different layers, ONE via)
                      -> leg 'from' (pad -> via, source layer) and leg 'to'
                         (via -> pad, target layer). DEFAULT: from.
                    dip (--layer names a layer neither pad exposes, TWO vias)
                      -> legs 'from' (pad -> via1, outer), 'middle' (via1 ->
                         via2, on --layer) and 'to' (via2 -> pad, outer).
                         DEFAULT: middle.
                  --waypoint-leg from|middle|to picks the leg explicitly; a leg
                  this route does not have is REFUSED (exit 2) with the legs it
                  does have. Each reported waypoint carries the leg and the layer
                  its visit was measured on.
                  CONFLICT GUARD: a route that connects but RAISES the
                  inter-net conflict count (short/clearance against another
                  net's copper, incl. no-net pads) is NOT committed: status
                  refused_conflict, nothing written, no tag, exit 1. Measured
                  before vs after over the edit's neighbourhood with the same
                  DRC rules; pours are ignored (a refill knocks them back), and
                  conflicts already on the board never block a route.
                  --allow-conflicts commits it anyway (with a warning). JSON
                  carries conflicts_added, shorts_added and new_conflicts
                  ([{type,message,at:[{what,x,y}]}]).
                  BOARD EDGE: the router treats Edge.Cuts as an obstacle at the
                  copper_edge_clearance rule `drc` uses, and a route whose copper
                  (or copper it shoved) would still sit outside the outline or
                  inside that band is NOT committed: status refused_edge, nothing
                  written, exit 1, JSON edge_violations [{net,layer,kind,x,y,
                  clearance_mm,actual_mm}]. There is no override: move the part,
                  enlarge the outline, or steer with --waypoints. (Castellated
                  pads are exempt, as in `drc`.)
                  BLOCKERS: a no_copper / no_path miss names what is in the way
                  of each pad — reason text plus JSON blockers [{pad,net,layer,
                  kind,ref,x,y,gap_mm,side,via_landing,required_mm,rule,
                  binding}], side = compass direction from the pad (north =
                  smaller y = up in `render`). Only copper on the layer the
                  attempt used at that pad counts (a dip adds its inner layer
                  beside the pad, via_landing:true). required_mm/rule = the
                  clearance a track of this net needs from it; binding = a
                  track of the routed width cannot pass between it and the pad.
                  Binding blockers come first, then by room left under the rule.
                  Also on a miss: attempted {shape, from:{pad,layer}, to:{pad,
                  layer}, via_layer}; escape [{pad, layer, samples, free,
                  blocked_by, reach_mm, escapes, walls}] — whether a track can
                  start on each pad (free of samples) and get reach_mm away
                  (escapes); walls = the copper boxing it in. The reason says
                  whether the failure is AT a pad or BETWEEN them — an
                  estimate: a grid at half the track width (a corridor
                  narrower than that can be missed) and nothing beyond
                  reach_mm is seen. Copper POURS are not obstacles to the
                  router (as in KiCad, it lays copper over them and `fill`
                  knocks the pour back), so they are never named as blockers
                  or walls — `locate --grid` agrees. floor
                  [{pad, net, kind, max_width_mm, width_mm, layers}] names an
                  endpoint no track can leave under the rules: kind "package"
                  (no width can; see `drc --floor`) or "width" (this width
                  cannot; max_width_mm can).
                  AFTER A no_copper / no_path, ASK WHERE COPPER FITS instead of
                  nudging: `pcbr locate --board B --region x0,y0,x1,y1 --grid
                  0.25 --net NAME [--width W --layer L]` prints a legality map
                  of the region around the boxed-in pad — `.` = the probe (a
                  via of this net's class, or a track of --width W) may be
                  centred there, `#`/`h`/`E`/`K` = the rule that stops it —
                  judged by the same DRC engine, plus the free points nearest
                  the centre. Feed one straight into `--via-at x,y` or
                  `--waypoints`. It replaces the place / run-drc / nudge loop.
                  --from and --to must be two different pads (same pad = error).
                  PAD REFERENCES: real footprints carry several pads sharing one
                  number (a SOT-223 tab and pin 2 are both `2`; a USB-C's four
                  shields are all `S1`; a tact switch has two `1`s). A bare
                  R.PIN takes the FIRST such pad and WARNS, naming every
                  candidate. Address one exactly with `J1.S1#2` (the 2nd pad
                  numbered S1, 1-based, board order) or `J1.S1@3.25,20.68` (the
                  one nearest that mm point). `locate --ref J1` and `ratsnest`
                  print pads in this same form, so a name can be pasted
                  straight back in. Two pads that merely SHARE a number are two
                  different pads: `route --from SW2.1#1 --to SW2.1#2` routes the
                  link the ratsnest asks for. Same suffix works for
                  `locate --ref` and `rip --connection`.
                  When the two pads are on opposite outer copper layers
                  (F.Cu/B.Cu) the route bridges them with a through via:
                  routes the source side, drops a via, routes the target side.
                  --via-at x,y (mm) pins the via; default is a short hop off
                  the target pad. For a SAME-layer dip onto --layer (e.g. two
                  F.Cu pads routed on B.Cu), --via-at pins the FROM-side dip via
                  and --via2-at pins the TO-side dip via — pin BOTH to escape a
                  congested fan-out where the source FFC row AND the destination
                  pad row are each fine-pitch. A via flag that CANNOT apply to
                  this route's shape is REFUSED (exit 2) with the reason —
                  --via-at on a same-layer route (which plants no via), or
                  --via2-at on a cross-layer route (which plants exactly one) —
                  never silently ignored.
                  DUPLICATE VIAS: a via the route would plant on an existing
                  same-net via at the same point REUSES that via instead of
                  stacking a second drill; the count is reported as vias_reused
                  (text: "reused N existing same-net via(s)"). `via --at` on an
                  occupied point is refused. --suggest runs a cheap grid A* first to
                  propose waypoints that steer the route around obstacles (a
                  HINT); reports suggested_waypoints PLUS suggest_status, which
                  says which kind of empty list you got: corridor (waypoints
                  proposed), direct (the straight line is clear — no hint
                  needed), no_corridor (NO free path exists on that layer; the
                  copper in the way is in suggest_blockers), same_cell, or
                  not_computed (the hint grid covers F.Cu/B.Cu only).
                  suggest_reason spells it out. With --out FILE.png|svg it also
                  writes an overlay image of the proposed corridor (.png needs
                  cairosvg, checked before routing; see `render`). Explicit
                  --waypoints win, but suggest still prints its proposal.
                  PINNING: --via-at pins the VIA, not the track. The copper
                  reaching that via is whatever PNS routes — `dump` will show a
                  track on a different x/y than the pin. The only way to steer
                  the TRACK is --waypoints, and those are hints the router may
                  abandon (waypoints_dropped says when it did).
                  ALREADY CONNECTED: if the two pads are already in one cluster,
                  nothing is laid and the result is status already_connected
                  (exit 0) — not a silent `connected` with length_mm 0.
                  --parallel (alias --force-new) routes an ADDITIONAL conductor
                  anyway, alongside the existing copper: the deliberate
                  redundant path for current capacity (e.g. a connector's second
                  VBUS contact). The net's existing copper is hidden for the
                  routing pass, so `connected` means the NEW conductor joins the
                  pads by itself; it is put back before the board is written.
                  DETOUR BUDGET: --max-detour R refuses to commit a route longer
                  than R x the straight-line pad distance (and >= 3 mm longer):
                  status skipped_detour, nothing written, exit 1 — the same flag
                  name and semantics as `autoroute --max-detour`. An UNSTEERED
                  route (no --waypoints/--suggest/--via-at) is held to a DEFAULT
                  budget of 3.0; --max-detour off lifts it, a number sets it. A
                  steered route has no default (the hint IS the detour).
                  BOXED-IN PADS: when the route misses, `route` retries a small,
                  bounded set of alternative escapes — a via dip off a clear side
                  of the boxed pad, or a same-layer escape past it — each held to
                  the same conflict, board-edge and detour guards as a normal
                  route. escape_retry says which one connected (kind, pad, side,
                  at, layer) and escape_attempts lists everything tried.
                  --no-retry turns it off; a route with --via-at/--waypoints is
                  never retried (you pinned the geometry).
                  OBSERVABILITY (R6-02): --progress prints one flushed line per
                  routing ATTEMPT -- the forward pass, the reverse retry, each
                  escape candidate, then `done: STATUS` -- so a slow route can
                  be told from a hung one. A single route CAN be slow for a good
                  reason: the escape retry above costs up to 6 extra PNS passes
                  on a miss. --timeout SECONDS gives up instead of hanging:
                  nothing is written (the board is committed only when the route
                  completes), the message says which pads it was on, and the
                  exit code is 124 -- the code `timeout(1)` uses, so wrapping
                  this command in an external timeout is no longer necessary.
                  --progress-file FILE sends the progress lines to their own
                  file (and implies --progress) instead of stderr. Prefer it
                  over `2>&1`: the lines ARE flushed one at a time, but merging
                  stderr into a pipe whose consumer reads to EOF (e.g.
                  `2>&1 | python3 -c "json.load(sys.stdin)"`) hides them until
                  the command ends. `tail -f FILE` shows them live.
                  PATH TRUTH: length_mm / segments / vias count the copper THIS
                  connection committed ON ITS OWN NET — the same items
                  `dump --net` lists (copper the router SHOVED aside is counted
                  as `shoved`, never as this route's length). Copper that ends up
                  off the pad-to-pad path (a spur out to a waypoint the router
                  abandoned, one side of a copper ring) is trimmed before the
                  write and reported as trimmed_mm / trimmed_items, so a
                  connection never commits a closed loop. A route that did NOT
                  connect reports length_mm 0 (nothing is on the board) and puts
                  what the attempt reached in attempt_length_mm.
                  Via size is declarative: the routed net's class via (the fab
                  seed) else the board-current via; --via-size/--via-drill (mm)
                  override for this route.
"# },
    Section { topics: &["autoroute"], body: r#"  pcbr autoroute --board B [--max-len MM] [--nets N1,N2] [--except N1,N2]
                [--clean] [--layer F.Cu] [--width W_mm] [--region x0,y0,x1,y1]
                [--dip-layers K] [--rip-up K] [--max-detour R|off] [--no-lock]
                [--order short|long]
                [--first N1,N2] [--last N1,N2] [--no-power-last] [--alt-pairs K]
                [--progress] [--progress-file FILE] [--summary] [--out FILE]
                [--timeout SECONDS] [--budget-per-connection SECONDS]
                [--rip-up-any] [--json]
                  Greedily route the board's still-needed connections with no
                  agent in the loop: take the ratsnest, keep the ones passing
                  --nets (comma-separated net NAMES) and --max-len (mm), route
                  the SHORTEST first (each committed track seeds an obstacle for
                  the rest), and skip any that PNS won't close (a miss writes no
                  copper). --region (mm) restricts the pass to one fan-out tile:
                  only connections with BOTH endpoints in-rect are routed, so a
                  cluster agent stays in its lane. --progress announces the pass
                  has started on stderr (which the harness flushes live) so a
                  backgrounded run is observable before the end-of-run summary.
                  --except skips the named nets (e.g. a poured GND); --clean keeps
                  a route only if it adds no inter-net SHORT (default: no new
                  conflict of any kind).
                  USES EVERY COPPER LAYER THE BOARD HAS. A connection its home
                  layer will not take -- OR takes only by going a long way round
                  (R4-02: >= 1.35x the straight pad distance AND >= 3 mm of
                  wasted copper) -- is retried as a DIP -- pad -> via -> other
                  layer -> via -> pad -- onto the --dip-layers K EMPTIEST other
                  copper layers (default 2; 0 disables, leaving the old
                  single-layer pass). On a 4-layer board that is In1.Cu/In2.Cu,
                  the inner copper the board was paid for; on a 2-layer board it
                  is B.Cu. The CHEAPEST candidate wins, counting each via as
                  2 mm of track, so a dip is taken only when it really pays for
                  itself. The dip vias are placed at the
                  nearest point beside the pad that does not short anything, so a
                  fine-pitch part (USB-C, QFN, FFC) no longer forces the whole
                  route to be thrown away.
                  WHY 1.35x AND NOT THE 2.0x REPORT THRESHOLD: measured on the
                  stripped round-4 trailcam board, its 20 camera connections were
                  laid ENTIRELY on F.Cu with vias_total 0 at 1.00x-1.996x -- every
                  one under the 2.0x reporting threshold, so In1.Cu and In2.Cu
                  stayed completely empty while the F.Cu corridor they ate failed
                  the last three connections. The worst was 103.0 mm laid for pads
                  51.6 mm apart with excessive_detours still reporting 0. The dip
                  threshold is what makes a 4-layer board use its inner layers;
                  --max-detour is only what it refuses to KEEP.
                  RIP-UP AND RETRY (--rip-up K, default 3; 0 disables): after
                  the greedy pass, each still-stuck connection may RIP up to K
                  already-committed connections of OTHER nets that are in its
                  way, route itself, and put the ripped ones back. The
                  transaction is KEPT only if it strictly gained -- the stuck
                  connection is joined AND every ripped connection came back --
                  and added no inter-net conflict; otherwise the board is
                  restored exactly. It can only raise the connected count.
                  R3-03 -- field agents measured the old pass recovering
                  ~nothing (0 of 9, 0 of 4) for a LOT of time. Two things were
                  wrong and are fixed: it ripped whatever CROSSED the straight
                  pad-to-pad line (rarely the copper actually boxing the pad
                  in) -- victims now come from the miss's own evidence, the
                  `blockers` / `new_conflicts` it reported -- and it ripped the
                  whole budget at once although every victim then has to come
                  BACK; it now escalates 1 victim, then 2, then K. Measured on
                  the stripped round-3 boards (--except GND, 2 shared cores):
                  rp2040 recovered 2 of 7 stuck, trailcam 4 of 9 -- three of
                  those four by ripping a SINGLE connection.
                  COST: it is still the most expensive part of the pass
                  (rp2040 644 s with everything off, 1850 s with --rip-up 3).
                  The report's rip_up block says what happened to every stuck
                  connection (still_blocked / victim_lost / conflict / no_gain /
                  recovered), so you can see whether it earns its time on YOUR
                  board and pass --rip-up 0 when it does not.
                  SCOPE LIMIT (R4-10): the victim pool is ONLY the connections
                  THIS invocation committed. So `autoroute --nets A,B --rip-up 3`
                  can rip nothing but A's and B's own new copper, even when the
                  same report's failure rows name `blocked by F.Cu track [D2]`;
                  the same is true of a second pass over a part-routed board.
                  That is reported, not guessed at: no_victims splits into
                  no_victims_in_scope (rippable copper IS in the way, this pass
                  just may not touch it) with an out_of_scope row per connection
                  naming the blocking nets and the exact `pcbr rip --net N`
                  commands. The fix is to widen the pass (drop --nets, or name
                  the blocking nets in it) or free that copper first.
                  --rip-up-any lifts that limit: when the copper in a stuck
                  connection's way belongs to nets OUTSIDE the pass, rip-up may
                  rip those pieces (up to K nets, escalating 1, 2, ...), route
                  the stuck connection, and re-route each ripped net at the
                  widest width it had. Kept only if every ripped net ends at
                  least as connected as it was, the pass strictly gained, and no
                  conflict was added. Locked copper is never ripped, and NOTE
                  that autoroute locks what it commits by default, so on a
                  board built in earlier autoroute batches most nets are locked:
                  the report names them and the `pcbr freeze --thaw --nets N`
                  that releases them (or run those batches with --no-lock).
                  Nets that own a pour (GND, a plane) or have over 40 pieces of
                  copper are not ripped either (`too_big_nets`): ripping them
                  whole strands pour islands or re-routes a whole rail. The
                  re-route of ripped nets honours --timeout and
                  --budget-per-connection (running out restores the board).
                  Re-routed copper of a foreign net is left unlocked. Each
                  recovery is a `rip_up.recovered_outside` row naming the
                  ripped nets.
                  --timeout SECONDS bounds the whole pass. At the deadline it
                  stops before its next router call (a call already running
                  finishes, so it can overrun by one call: seconds, up to about
                  a minute on a large board), keeps and WRITES every connection
                  already committed, and reports `timed_out: true` with the
                  `not_attempted_connections` it never started; re-running the
                  same command continues from there. The exit status stays 0
                  (the board was written); check `timed_out`. Prefer it to an
                  external `timeout(1)`: killing the process loses the whole
                  pass, since the board is written once, at the end.
                  --budget-per-connection SECONDS stops one pathological pair
                  from eating the pass: once a connection has spent that long,
                  no further dip layer, alternative pad pair or rip-up step is
                  started for it (its row says so). Also checked between router
                  calls, not during one.
                  --max-detour R refuses to KEEP a connection routed longer than
                  R x its straight-line pad distance (and >= 3 mm longer) on every
                  layer tried: status skipped_detour, no copper, so a gross
                  wrap-around is left for the agent instead of eating the corridor
                  the rest of the board needs.
                  R4-01 -- IT IS ON BY DEFAULT AT 3.0, the same budget an
                  UNSTEERED `route` applies, so the two commands no longer
                  disagree about the same geometry. Before this, autoroute
                  MEASURED the wrap-around, printed a WARNING, counted it in
                  excessive_detours and committed it anyway: three round-4 field
                  agents each lost a pass to it (pdtrigger VBUS ~40 mm for a
                  9.9 mm straight line, then CC1 and DM the same, which together
                  took the only free corridor; rp2040 RUN 32 mm for 11.2 mm,
                  after which SWCLK/XOUT/+1V1 all failed in the corridor it ate).
                  --max-detour off (also 'none') restores the old keep-everything
                  behaviour; a number sets your own. The report's `detour` block
                  states the budget actually in force and how many rows it
                  refused.
                  --no-lock (R4-08): by DEFAULT autoroute LOCKS every piece of
                  copper it commits, so a later connection in the same pass walks
                  around it instead of shoving it apart -- that is a large part of
                  why a dense 2-layer pass ends at 0 inter-net conflicts. The
                  locks PERSIST on the written board, which has two consequences
                  worth knowing: `clean --dangling` refuses to remove locked
                  scrap, and your own later `route` calls route AROUND the draft
                  rather than shoving it (a field agent measured the same pad
                  pair at 11.57 mm / 2 vias locked vs 6.33 mm / 0 vias after a
                  thaw). The report says how many pieces it locked. Release them
                  with `pcbr freeze --thaw --board B`, or pass --no-lock to
                  commit unlocked copper in the first place (expect more shoving
                  and more conflicts).
                  --order short|long picks the commit order WITHIN a stage
                  (default short, shortest-first). MEASURED on the round-3
                  trailcam board (same placement and flags): short 46/50
                  connected in 4m05s, long 41/50 in 7m36s -- keep the default
                  unless you have a reason; long is not a cheap second opinion.
                  STAGING (R3-02): connections are committed in stages -- the
                  --first nets, then signal nets, then POWER nets, then the
                  --last nets -- because a long, flexible power star routed
                  early walls off the fine-pitch escapes that have only one
                  corridor. A net is POWER when its net class lays a wider
                  track than Default, its name reads as a rail (+3V3, 5V, VCC*,
                  VDD*, VBUS, VIN, GND, ...), or it has >= 8 pads; the report's
                  staging.power_nets lists each with its reason.
                  --no-power-last routes power nets with the signals (pure
                  --order). --first/--last take net names (a name that is not
                  a net on the board is refused).
                  ALTERNATIVE PAD PAIRS (R3-13): when the planned (ratsnest)
                  pad pair will not route on any layer, up to --alt-pairs K
                  (default 3; 0 disables) other pad pairs joining the SAME two
                  clusters of the net are tried, nearest first; the first that
                  connects is kept. Only failing connections pay for this: at
                  worst (1 + K) x (1 + dip layers) router passes each. Rows say
                  which pair was used: connection = the pair routed,
                  planned_connection = the ratsnest pair, alt_pair = 0 for the
                  planned pair else the alternative's rank; alt_pairs_tried
                  lists the alternatives that also failed.
                  --progress prints one flushed stderr line per connection as
                  it is committed or given up -- `progress k/N net NAME pair
                  A-B STATUS` -- plus one per stage, rip-up and sweep decision,
                  so a slow pass can be told from a hung one. stdout (--json)
                  stays clean. R6-03: --progress-file FILE puts those lines in
                  their own file (and implies --progress). The lines ARE flushed
                  one at a time, so if a run looks silent the buffering is in
                  YOUR pipe -- `2>&1 | python3 -c "json.load(sys.stdin)"` reads
                  to EOF before printing anything, which is how a round-4 agent
                  watched a 13-minute pass in silence. `tail -f FILE` shows them
                  live.
                  --summary: the totals and buckets, plus `failed` (only the
                  rows that did not connect, each detail list capped at 3)
                  instead of `results` (every row).
                  A FAILED row carries what it hit, in route's shapes:
                  new_conflicts (refused_conflict), blockers (no_copper /
                  no_path), edge_violations (refused_edge) -- and
                  reason_as_of/reason_note: a main-pass reason describes the
                  board AT THAT ATTEMPT (row `attempt` k of N), so copper
                  committed later in the pass is not reflected in it.
                  Reports {attempted, connected, unconnected, no_path, no_copper,
                  laid_not_connected, refused_conflict, refused_edge, unroutable,
                  skipped_detour, length_mm_total, vias_total,
                  excessive_detours,
                  detour:{max,default,dip_try_ratio,dip_try_excess_mm,skipped,
                  excessive_kept},
                  locked,
                  alt_pairs:{k,used,tried_rows},
                  rip_up:{k,enabled,stuck,not_eligible,no_victims,
                  no_victims_in_scope,out_of_scope,
                  still_blocked,victim_lost,conflict,no_gain,recovered},
                  staging:{power_last,order,stages,power_nets},
                  results:[{connection, planned_connection, alt_pair, net,
                  net_name, stage, attempt, status, reason, length_mm, vias,
                  shoved, layer, straight_mm, detour_ratio,
                  detour_excessive}]}.
                  With --summary the same document carries `failed` (only the
                  rows that did not connect) instead of `results`.
                  rip_up's outcome counts SUM to stuck, so the retry's cost is
                  visible against what it recovered. A row that did NOT connect
                  carries extra keys: reason_as_of + reason_note (which board
                  state the reason describes) and whichever of new_conflicts,
                  blockers and edge_violations its status has, each with a
                  _count sibling (--summary keeps the first 3 of each list,
                  the count is the full length); a row that tried other pad
                  pairs also carries alt_pairs_tried. connected = attempted pad
                  pairs actually joined after the pass; unconnected = attempted -
                  connected, and the seven buckets SUM to it (no row falls through;
                  refused_edge = the route would have put copper off the board).
                  detour_ratio = length_mm / straight_mm (null
                  for a connection that kept no copper); detour_excessive
                  (>= 2.0x AND >= 3 mm longer, OR >= +20 mm of wasted copper at
                  >= 1.35x -- see `route --help`; R6-01 added the second rule
                  because the ratio alone could not see a long, low-ratio wrap)
                  is counted in excessive_detours and printed
                  as a text WARNING — routing order can wall off a corridor, so a
                  late connection may wrap the board. A row that kept no copper
                  reports length_mm 0 / vias 0 and a reason that MATCHES its
                  status. Snapshots before an in-place
                  write.
"# },
    Section { topics: &["route-net"], body: r#"  pcbr route-net --board B --net NAME [--order mst] [--width W_mm]
                [--region x0,y0,x1,y1] [--no-lock] [--progress]
                [--progress-file FILE] [--summary] [--out FILE] [--json]
                  Greedily route just one net (the same loop pre-filtered to
                  --net, shortest-first). --order mst (route the ratsnest's MST
                  edges) is the default and only order. --region (mm) further
                  restricts it to connections wholly inside the tile. Same report
                  shape as autoroute, and the same defaults: a blocked connection
                  is retried as a via dip onto the 2 emptiest other copper layers,
                  and a connection whose pad pair will not route is retried on up
                  to 3 alternative pad pairs of the same two clusters (see
                  autoroute), and up to 3 blocking connections may be ripped up
                  and re-routed to free it (all of these only ever raise the
                  connected count). It also shares autoroute's 3.0 detour budget
                  and its lock-as-you-go (see `autoroute --help`: the report's
                  `detour` and `locked` blocks, `pcbr freeze --thaw` to release).
                  --no-lock (R6-04) turns the lock-as-you-go off here too, the
                  same flag and meaning as `autoroute --no-lock`; before R6 it
                  was documented by cross-reference but not actually accepted.
                  --progress / --progress-file / --summary as for autoroute.
                  Snapshots before an in-place write.
"# },
    Section { topics: &["via"], body: r#"  pcbr via      --board B --at X,Y --net NAME|CODE [--via-size D_mm]
                [--via-drill d_mm] [--fab PROFILE] [--allow-conflicts] [--json]
                  Drop ONE through via at (X,Y) mm carrying net NAME. A
                  deterministic STITCH primitive: `route` lays nothing between two
                  pads already on the same net (e.g. two GND pads under a filled
                  pour), so it can't tie an ISLANDED GND pad down to the B.Cu plane
                  — this commits the via (unless the conflict guard below refuses
                  it). Place it ON the islanded pad (or
                  over two pours) and run `fill`: the through via bridges
                  F.Cu<->B.Cu, joining the island to the plane. Via size is
                  declarative (same authority as `route`): the net's class via (the
                  fab seed) else the board-current via; --via-size/--via-drill (mm)
                  override. Snapshots before the in-place write.
                  CONFLICT GUARD: a via that RAISES the board's inter-net conflict
                  count (dropped on/near another net's track, pad or via) is NOT
                  placed: status refused_conflict, nothing written, no tag, exit 1.
                  A stranded pad's coordinate is only safe if no other net runs
                  under it — the guard checks that for you. --allow-conflicts
                  places it anyway (with a warning). JSON: placed, status,
                  conflicts_added, shorts_added, new_conflicts.
                  WHERE DOES ONE FIT? Before guessing a coordinate, ask:
                  `pcbr locate --board B --region x0,y0,x1,y1 --grid 0.25
                  --net NAME` prints a legality MAP of the region — one
                  character per cell, `.` = a via of this net's class may be
                  centred here, `#`/`h`/`E`/`K` = why not — evaluated by the
                  same DRC engine the guards below use, plus the free points
                  nearest the centre to paste straight into --at. It replaces
                  the place-via / run-drc / nudge loop.
                  RULE GUARD: a via that breaks its OWN design rules — inside a
                  keepout / rule area (a footprint's antenna keepout too), or an
                  annular ring / diameter / drill below the board+project rules
                  (or the --fab PROFILE's, as `drc --fab` would judge) — is NOT
                  placed: status refused_rules, `violations` [{type,message}],
                  exit 1. It is the real DRC's verdict on that via, so `drc`
                  agrees. --allow-conflicts places it anyway (with a warning).
                  POURS: a via inside ANOTHER net's copper pour is placed (every
                  signal via cuts a plane) but warns on stderr `WARNING
                  pour-cut` with the pour's net, layers and the hole the refill
                  will clear — check it is a plane, not a narrow power trunk. A
                  via in a SAME-net pour is stitching: no warning.
                  DUPLICATE DRILLS: a free-standing via at a point that ALREADY
                  carries one is refused (exit 2) — two holes at the same
                  coordinate cannot be manufactured. Use `via --at X,Y --remove`
                  first. (A via ON a pad is a deliberate pad stitch and is
                  allowed; `drc` flags any co-located holes as
                  holes_co_located.) `route` never stacks either: a via it would
                  plant on an existing SAME-NET via reuses it (vias_reused).
"# },
    Section { topics: &["rip"], body: r#"  pcbr rip      --board B (--net NAME|CODE [--include-vias] | --connection R.1-C.2
                [--keep-orphans]) [--dry-run] [--out FILE] [--json]
                  --net removes the net's track segments and arcs but KEEPS its
                  vias (often hand-placed GND stitches); --include-vias removes
                  the vias too. Reports tracks_removed / vias_removed / vias_kept
                  separately (plus the `removed` total). --connection removes only
                  the copper (tracks AND vias) on that A-B leg's path, then SWEEPS
                  UP the fragments it orphaned (a stub whose only neighbour was on
                  the path, and whose free end is not on a pad) and reports
                  orphans_removed — a leftover stub is a DRC unconnected_items
                  error that `status` counts as 0 unconnected. The sweep only
                  touches ends this rip freed, so copper that was already dangling
                  (e.g. a track ending inside a pour) is left alone;
                  --keep-orphans disables it.
                  WHAT WENT: every removed item is listed (items, and orphans for
                  the sweep) as {kind,net,layer,start,end,length_mm}, with the
                  total length_mm — `orphans_removed: 2` used to be the only
                  clue. The REACH of the rip is reported too: stranded_pads
                  (pads of the net that lost an electrical partner — a trunk
                  segment on the A-B path can be the only link a third pad had)
                  and floating_vias (vias left DANGLING; they are NOT removed,
                  a stitch into a pour is legitimately alone).
                  R4-11 -- `--connection A-B` takes the SHORTEST pad-to-pad path
                  through the net's copper (the same measurement `route` reports
                  for the copper it lays), so a rip can no longer take a branch
                  that serves a third pad: on smoke555 `rip --connection
                  J1.1-U1.4` used to remove 8 tracks / 24.917 mm for an
                  18.723 mm connection, taking the separate U1.4-U1.8 dip with
                  it. (When the two pads are joined only through something the
                  copper graph does not model -- a pour -- it falls back to
                  KiCad's from/to path primitive.)
                  R4-11 -- floating_vias uses the SAME test `drc` uses
                  (TestTrackEndpointDangling: no connection at all, OR every
                  connection on a single layer), so rip and `drc --quick` can no
                  longer disagree about the same via. Each row carries
                  drc:via_dangling and pre_existing (true when the via was
                  already dangling before this rip).
                  --dry-run reports exactly that WITHOUT writing anything, and
                  `removed` is the TRUE total either way (it used to be pinned to
                  0 under --dry-run, so a gate written `if removed == 0: nothing
                  to do` skipped a real rip); `would_remove` is the same number
                  under its explicit name, and dry_run:true says nothing was
                  written.
"# },
    Section { topics: &["remove-track"], body: r#"  pcbr remove-track --board B --at X,Y [--layer L] [--net NAME|CODE]
                [--dry-run] [--force] [--json]
                  Delete the SINGLE track/arc segment under (X,Y) mm — also
                  `untrack`, and the segment-level twin of `via --remove`. The
                  point must lie ON the copper (within the segment's half-width,
                  min 0.1 mm); --layer picks between stacked segments and --net
                  restricts the candidates, so a click can never take a
                  neighbouring net's trace. The nearest match wins (ties: the
                  lowest track index, so repeats are deterministic). Use it to
                  clear an orphan stub `rip` could not (a DRC unconnected_items
                  error `status` reports as 0 unconnected) instead of hand-editing
                  the .kicad_pcb.
                  LOOK BEFORE YOU CUT: --dry-run reports exactly what WOULD be
                  removed ({kind,net,layer,start,end,length_mm,dist_mm}) plus
                  every other candidate under the point, and writes nothing. A
                  candidate longer than 1.0 mm is NOT a stub, so it is REFUSED
                  by default (status refused_not_a_stub, exit 2, file untouched)
                  — pass --force to delete it anyway. When several candidates lie
                  under one point, the SHORTEST wins the tie (that is the stub),
                  and `ambiguous: true` + `candidates` name the rest; if the two
                  nearest are equally close AND of comparable length the point
                  does not identify one piece of copper, so that is refused too
                  (status refused_ambiguous) — narrow it with --net/--layer.
                  `pcbr dump --net N` lists every segment's
                  endpoints to pick a point from. Reports {removed, kind, at, net,
                  layer, width_mm, length_mm, start, end}. Snapshots; run `fill`
                  after to re-pour.
"# },
    Section { topics: &["via", "remove-via"], body: r#"  pcbr via      --board B --at X,Y --remove [--net NAME|CODE] [--json]
                  Remove the SINGLE via nearest (X,Y) — the inverse of `via`
                  placement (also `remove-via`/`unvia`). With --net only that
                  net's vias are candidates (so a coincident other-net via is
                  never deleted). Dedup a co-located via or delete a stray one
                  WITHOUT `rip --net`'s whole-net wipe. Snapshots; run `fill`
                  after to re-pour.
"# },
    Section { topics: &["edit-vias"], body: r#"  pcbr edit-vias --board B (--to-netclass | --via-size D_mm [--via-drill d_mm])
                [--net NAME|CODE] [--layer L] [--undersized] [--fab PROFILE]
                [--out FILE] [--json]
                  Batch-resize vias — the Global-Edit-Tracks-&-Vias port (via
                  half). --to-netclass sets each via to its net-class via (the fab
                  seed); --via-size sets a specified size (an omitted --via-drill
                  keeps each via's drill). Filter by --net, --layer (the via's top
                  layer), and --undersized (only vias whose annular ring is below
                  the --fab profile's min, else the board's): the safe, targeted
                  fix for sub-fab vias (no blind sed). Reports {changed, by_size};
                  snapshots before the in-place write.
                  VIA WRITE GUARD: no pcbr command writes a board that holds a via
                  with no annular ring (diameter <= 0, undefined drill, or
                  diameter <= drill — e.g. `(size 0)`): it exits 2, names the
                  vias, and writes nothing. Repair a board that already has them
                  with `edit-vias --to-netclass --undersized` (or `via --remove`),
                  then `fill` + `drc` (such vias hid any clearance errors).
"# },
    Section { topics: &["clean"], body: r#"  pcbr clean    --board B --dangling [--pad-stubs] [--net NAME|CODE] [--dry-run]
                [--out FILE] [--json]
                  Sweep orphaned copper that `status`/`conflicts` cannot see:
                  every via/track the DRC reports as via_dangling /
                  track_dangling (the SAME test), repeated until nothing dangles
                  (a dead-end chain goes segment by segment; `pass` says which
                  round found each). Copper on a live connection never dangles,
                  so it is never touched. KEPT (listed with the reason): a via or
                  track end inside a SAME-net pour (a stitch that only looks
                  dangling because the pour is unfilled — run `fill`), and
                  frozen copper. --pad-stubs also removes a track lying wholly
                  inside one pad and touching nothing else (drc does not flag it,
                  but it makes `place` refuse the part). --dry-run lists exactly
                  what would go and writes nothing. JSON: removed, by_kind,
                  items[{kind,net,layer,start,end,length_mm,pass}], kept[...,
                  reason], pad_stubs_not_removed, tag. Snapshots; `fill` after.
"# },
    Section { topics: &["write-safety"], body: r#"  WRITE SAFETY: every board write checks that the file on disk is still exactly
                  what the command loaded. If another pcbr command (e.g. a
                  background `autoroute`) wrote it meanwhile, the write is REFUSED
                  (exit 2, `STALE WRITE REFUSED`, nothing written, no tag) and the
                  message names the tag it loaded from, HEAD now and the writes
                  it would have discarded — re-run the command on the current
                  board. Writers also serialise on `<board>.pcbr-lock` for the
                  moment of writing; read-only commands never wait on it.
"# },
    Section { topics: &["undo"], body: r#"  pcbr undo     --board B [--count N] [--json]
                  Restore the PARENT of the current tag (the previous write's
                  result) — convenience for `restore <parent-of-current>`.
                  --count N walks back N steps along the parent chain in one call
                  (default 1); stops at the oldest reachable tag. Prefer
                  `restore <tag>` to jump to a known-good state by name.
"# },
    Section { topics: &["restore"], body: r#"  pcbr restore  --board B <tag|checkpoint> [--json]
                  Restore that tagged state's EXACT bytes (deterministic — no
                  re-fill needed; the snapshot already carries its fill state) and
                  make it the current tag. New writes continue from there. Names
                  come from `pcbr tags`; a checkpoint alias also resolves.
                  A name that does not resolve is refused ATOMICALLY (the board is
                  untouched) and the message distinguishes the two cases: a tag
                  the cap EVICTED (the history remembers the name; the remedy is
                  `checkpoint` on states you mean to return to) from one that was
                  never in this history at all.
"# },
    Section { topics: &["tags", "history"], body: r#"  pcbr tags     --board B [--json]
  pcbr history  --board B [--prune] [--json]
                  List the tag history newest-first: tag, op, parent, the measured
                  routed/conflicts/drc metrics, pinned?/checkpoint, and timestamp.
                  Every mutating command mints exactly ONE result tag (a random
                  <adjective>-<noun>-<NN> name) capturing the exact board bytes
                  AFTER the write; read-only checks (drc/conflicts/status/netcheck)
                  mint no tag but annotate the CURRENT tag's metrics. --prune GCs
                  unpinned tags that are neither HEAD nor a HEAD ancestor.
                  `pin_reason` says WHY a tag survives the ~60-tag cap:
                  checkpoint | root | verified-clean. `root` is the OLDEST two
                  tags — the board as pcbr first found it and the first write
                  after it. They are pinned because the cap evicts the oldest
                  unpinned tag and the oldest tag is by construction the bare-
                  placement state a placement loop keeps returning to; losing it
                  cost a whole rebuild-from-scratch side-quest.
"# },
    Section { topics: &["checkpoint"], body: r#"  pcbr checkpoint --board B <name> [--json]
                  Pin the current tag as a named milestone (like the old
                  `_allsignals.bak`): `restore <name>` returns to it and the cap
                  never evicts it. Checkpointed + the last few verified-clean
                  (conflicts==0) tags are always kept; auto tags cap at ~60.
"# },
    Section { topics: &["fill"], body: r#"  pcbr fill     --board B [--region x0,y0,x1,y1] [--out FILE] [--json]
                  Refill copper zones (the zone-filler). Routing lays copper
                  only; run this afterwards so the pours knock copper out around
                  new tracks/vias. --region (mm) re-pours ONLY the zones whose
                  outline overlaps the tile (incremental fill after a local
                  edit), instead of the whole-board re-pour. Snapshots before an
                  in-place write; --out redirects. Appends an `islands:` tail per
                  fragmented pour net (regions + pads stranded from the plane,
                  and how many stitch groups they form).
                  A FILLED POUR SATISFIES ITS NET'S RATSNEST: every pad the fill
                  reaches is connected through the copper, so pouring + filling
                  a GND (or power) plane is usually the single biggest drop in
                  `status`'s unconnected count — no tracks needed for those pads.
                  The flip side: connectivity numbers depend on the fill being
                  current (`status` is a claim about the FILLED board).
                  Also reports any `starved_thermal` the new fill creates (a pad
                  that got fewer thermal spokes than required), with the sides
                  that did get a spoke, the other-net copper / edge crowding the
                  rest, any pads at the SAME location (each needs its own
                  override), and the `set-zone-connect ... --mode solid` fix.
                  JSON: {zones_filled, islands, starved_thermal:[{pad, net,
                  spoke_sides, starved_sides, nearby, colocated_pads, fix}]}.
"# },
    Section { topics: &["unfill"], body: r#"  pcbr unfill   --board B [--net NAME|CODE] [--layer L] [--out FILE] [--json]
                  The first-class INVERSE of `fill`: drop the zones'
                  filled_polygon copper (mirrors KiCad's ZONE::UnFill) while
                  KEEPING the zone outlines, so a later `fill` restores the pour
                  — no more hand-stripping filled_polygon blocks out of the board
                  file. A filled pour is a static router obstacle (it boxes a
                  surrounded pad in and blocks any different-net track crossing
                  it), so the reliable order is ROUTE-ALL then FILL-LAST: route
                  every signal first, then `zone`+`fill` last. If you filled
                  early and a later net is now boxed in, `unfill` (optionally
                  `--net GND --layer B.Cu` to scope it to one pour/layer), route
                  the blocked net, then `fill` again. --net/--layer scope which
                  pours are cleared; un-scoped clears every copper pour. Reports
                  {zones_unfilled, islands_dropped}. Snapshots before an in-place
                  write; --out redirects.
"# },
    Section { topics: &["islands"], body: r#"  pcbr islands  --board B [--net NAME|CODE] [--layer L] [--json]
                  Read-only (no write, no refill): report a copper POUR net's
                  filled-copper REGIONS against the board's CURRENT fill state, so
                  a routing agent can SEE a fragmented GND plane and STITCH it.
                  Clusters the net's filled-zone sub-polygons with its
                  pads/tracks/vias (the same kicad-connectivity clustering KiCad's
                  island detection runs) and reports, per net: each region's
                  layer/area_mm2/centroid/bbox/pad-count, classified MAIN pour vs
                  island (island = `orphaned` floating copper, or `single-
                  connection` carrying severed pads); and the STRANDED pads — net
                  pads NOT in the main pour's cluster — each {ref,pad,x,y,layer},
                  the actionable GND-stitch list. Default reports every pour net;
                  --net scopes to one (GND is the case that matters); --layer L
                  restricts the regions to one copper layer. GND-stitch loop: drop
                  a `via` on each stranded pad, `fill`, re-run `islands` until
                  0 stranded. JSON-first (`--json` = full {nets:[...]} structure).
                  STITCH GROUPS: stranded pads already joined to each other (one
                  island) form a group; stitching ANY ONE pad of a group fixes
                  the whole group, so you need one via per group, not per pad.
                  Text lists pads under their group with a suggested `via`;
                  JSON adds stitch_groups:[{group, region, pads, pad_count,
                  representative, at:[x,y], layer, via_fixable, fix, why,
                  command, alternatives, if_refused}] and a `group` on each
                  stranded pad (the per-pad list is unchanged).
                  NOT EVERY ISLAND IS VIA-FIXABLE. A via is a vertical barrel: it
                  bonds an island to whatever copper sits at that (x,y) on the
                  OTHER layers. An island that already carries copper on every
                  layer the main pour is on — a region with both F.Cu and B.Cu
                  fill on a 2-layer board — has nothing new to reach, so the via
                  bridges it to ITSELF and the pour stays severed; it needs a
                  TRACK out. `via_fixable` (on each region, each stitch group and
                  each stranded pad) and `fix` (via|track|none) say which case
                  this is, `why` says it in words, and `command` is the runnable
                  fix — a `pcbr via` or a `pcbr route` to `main_pour_pad`, a net
                  pad that IS in the main pour. `main_pour_layers` is the layer
                  set the verdict is taken against (unchanged by --layer, which
                  narrows the VIEW, not the board).
                  `alternatives` lists the group's OTHER pads, each with its own
                  runnable via command, and `if_refused` says when to reach for
                  them: on a fine-pitch part the representative's via is often
                  un-placeable (on a 0.4 mm-pitch QFN even the smallest fab-legal
                  via comes within 0.075 mm of the neighbouring pad), and any one
                  pad of the group does the identical job.
                  All coordinates are JSON numbers: centroid {x,y} and bbox
                  {x0,y0,x1,y1} objects, plus centroid_mm [x,y] and bbox_mm
                  [x0,y0,x1,y1] arrays (the bbox_mm shape `list` uses).
"# },
    Section { topics: &["list"], body: r#"  pcbr list     --board B [--json]
                  Enumerate the board's refs (footprints, with pad counts) and
                  nets (with pad counts) — the discovery surface, so an agent can
                  find what to route/locate without grepping the file. The TEXT
                  form prints each entry as `NAME(pads)`; `--json` gives
                  {refs:[{ref, pads, footprint (lib-id), at, rotation, bbox_mm,
                  size_mm, courtyard_mm}], nets:[{net,pads}], ref_count,
                  net_count} — so one call sizes the whole floorplan instead of
                  one `locate --ref` process per part. For a part's PAD-level
                  geometry (sizes, pitch, escape gap), hand its `footprint`
                  lib-id to `pcbr footprint` below.
"# },
    Section { topics: &["footprint"], body: r#"  pcbr footprint (--lib-id LIB:NAME | --board B --ref R) [--rot DEG]
                [--at X,Y] [--side top|bottom] [--graphics LAYER|all]
                [--fp-dir DIR] [--json]
                  A LIBRARY footprint's geometry BEFORE it is placed — the one
                  thing `locate` cannot tell you, because `locate` needs the part
                  to be on the board already and never reported pad SIZE. Reports
                  {lib_id, path, rot, pad_count, pads:[{pin, at, size_mm (the
                  padstack size, as the .kicad_mod spells it), bbox_mm (the
                  axis-aligned copper extent WITH the rotation applied — it is
                  not size_mm at 90/270), shape, rotation, type, layers,
                  drill_mm}], pads_bbox_mm, bbox_mm (pads + graphics), size_mm,
                  courtyard_mm, courtyard_size_mm, min_pad_pitch_mm,
                  min_pad_gap_mm (the narrowest axis gap between two pads'
                  copper — what an escape track has to fit through)}.
                  --rot DEG is ABSOLUTE and is applied by the SAME rotation
                  `place --rot` applies, so the numbers are the ones the placed
                  part will have. All coordinates are RELATIVE to the footprint
                  ORIGIN, the point `place --ref R --at X,Y` positions: add
                  (X,Y) for board coordinates.
                  --at X,Y answers WHERE WILL PAD N BE if I place this part
                  at (X,Y) rot DEG — every coordinate above becomes ABSOLUTE
                  BOARD mm for that hypothetical placement, and `frame` says
                  which frame you are in (footprint without --at, board with
                  it). Nothing is written and no board is needed. The translate
                  is the SAME one `place` applies, so the numbers equal what
                  `locate --ref` reports after you run the `place_command` the
                  output hands you. Use it instead of adding the origin to
                  40 pads by hand. --side top|bottom runs the SAME flip
                  `place --side` runs: a --side bottom prediction is the
                  LEFT-RIGHT MIRROR about the --at x, its pad `layers` read
                  B.Cu/B.Mask/B.Paste and its `rot` is the post-flip orientation
                  (180 - the top-side one) unless --rot names one (`side_note`
                  spells this out).
                  COURTYARD SHAPE, not just its box: courtyard_points_mm is the
                  real outline (an RF module's is usually a T or an L, not the
                  48 x 41 rectangle courtyard_mm bounds), courtyard_is_bbox is
                  the one-bit answer, courtyard_fill_pct how much of the box the
                  shape actually occupies, courtyard_area_mm2 / _side /
                  _outlines the rest. It is the SAME polygon place-check and drc
                  test — including KiCad's deliberate 5 um shrink, so it sits
                  just inside courtyard_mm (courtyard_points_note explains).
                  graphics_by_layer gives one {shapes, bbox_mm, size_mm} row per
                  layer the part draws on (F.SilkS / F.Fab / F.CrtYd / ...): the
                  F.Fab BODY drawing is what says which way a connector's
                  opening faces, which a single merged bbox cannot.
                  --graphics F.Fab (or a comma list, or `all`) additionally
                  lists the individual segments with endpoints — opt-in, because
                  a large module has hundreds of them.
                  --fp-dir defaults to /usr/share/kicad/footprints (the same
                  default `init` uses); a lib-id `init` accepts is accepted here,
                  and a miss suggests the nearest names.
"# },
    Section { topics: &["dump"], body: r#"  pcbr dump     --board B --net NAME|CODE [--json]
                  Dump a net's LAID copper geometry: every segment/arc/via on it,
                  with mm endpoints, width and layer (the intended-vs-actual path
                  agents hand-parsed). Text: a count line, then one line per item
                  (`segment L w=W (x,y) -> (x,y) len=..`, `arc ..`, `via (x,y)
                  d=DIA drill=DRILL F.Cu-B.Cu`). A via's `diameter_mm` is its
                  PADSTACK copper diameter and `drill_mm` its hole (both as the
                  board file states them, e.g. 0.6/0.3) — NOT the track width it
                  connects. `drill=netclass` means the via stores no explicit
                  drill and inherits the net class's. JSON: {net, code, segments,
                  arcs, vias (COUNTS), length_mm (the net's TOTAL copper
                  length, the same number `route` reports as net_length_mm),
                  items:[{kind, start/mid/end|at, width_mm|diameter_mm,
                  drill_mm, layer|layers, length_mm (per item, on segments and
                  arcs — it used to be in the TEXT form only, which forced
                  hand-summing)}] (the geometry)}.
                  Distinct from `ratsnest --net`, which lists only the
                  UNCONNECTED edges.
"# },
    Section { topics: &["zones"], body: r#"  pcbr zones    --board B [--net NAME|CODE] [--json]
                  Enumerate the board's zones / filled pours (read-only): each
                  zone's index, net, layer set, priority, rule_area flag, fill
                  state and per-layer fill polygons. The `index` is the handle
                  `zone --index N --remove|--set-priority P` takes. Distinct from
                  `zone`, which ADDS/EDITS a pour.
                  --net keeps only that net's pours (an unknown net NAME is an
                  error, not an empty list). A rule area carries no net, so a
                  filtered listing never holds one, and each row's `index` stays
                  the BOARD-WIDE index `zone --index N` takes — it is NOT
                  renumbered per filter. JSON then also carries `net_filter` and
                  `total_zones` (the unfiltered population).
                  KEEPOUTS ARE LISTED TOO, including ones that ship INSIDE a
                  footprint (an RF module's antenna keep-out): those rows carry
                  `owner: REF` and come after the board's own zones. A keepout
                  row reports `forbids` (tracks/vias/pads/copperpour/footprints)
                  and `outline_bbox_mm` instead of a net and a fill, and the
                  top-level `keepouts` counts them. `zone --index` can only edit
                  the board's OWN zones (owner null); a footprint's travels with
                  the part. This used to walk board zones only, so a module
                  keep-out covering 21 % of the board reported `count: 0`.
                  INDICES MOVE: the index is a position in the RE-SORTED file,
                  so adding or removing a zone can renumber the others — re-run
                  `zones` before using a stored --index (the mutating commands
                  print `index_shifts` when they move one).
                  `filled_polygons` is a GEOMETRY count: KiCad stores a fill
                  FRACTURED, so one contiguous pour is normally split into
                  several simple polygons (a healthy GND plane routinely shows
                  3, 6 or 25 of them). It is NOT the electrical island count and
                  says nothing about the pour being shattered — for that run
                  `pcbr islands --net NAME`, which clusters the fill polygons
                  with the net's pads/tracks/vias and reports separate REGIONS
                  and STRANDED pads.
"# },
    Section { topics: &["zone"], body: r#"  pcbr zone     --board B --net NAME|CODE --layer F.Cu|In1.Cu|..|B.Cu
                (--full-board | --area x0,y0,x1,y1 | --points "x,y;x,y;...")
                [--priority N] [--out FILE] [--json]
                  Add a copper pour on the net+layer: the board Edge.Cuts bbox
                  (--full-board), the --area rect, or an arbitrary POLYGON
                  (--points, >=3 vertices in mm, in order around the outline;
                  closed automatically). A self-intersecting (bow-tie, a vertex
                  resting on another edge) or degenerate (collinear / zero-area /
                  folded-back spike) polygon is refused with the offending
                  edges named; nothing is written. Any
                  copper layer the board has is accepted, inner planes included
                  (In1.Cu on a 4-layer board); a layer the board lacks or a
                  non-copper layer is an error (exit 2). --priority N sets the
                  zone fill priority (higher fills first and owns its outline
                  over lower same-net zones). Without it the priority is 0,
                  unless the area touches/overlaps a same-net zone on that layer
                  at priority 0 — then it is auto-set to 1 + the highest same-net
                  priority on the layer, because same-net zones that touch at
                  EQUAL priority are a DRC zones_intersect error; so a pour tiled
                  from abutting --area rectangles passes DRC. Reports {priority,
                  priority_auto}. The pour starts unfilled; run `fill` to pour
                  copper — once filled, the pour itself connects every pad of
                  its net it reaches (they count as routed in `status`).
                  DIFFERENT-NET OVERLAP: where two different-net pours overlap
                  on a layer the HIGHER priority owns the copper; at EQUAL
                  priority the filler decides by comparing the zones' random
                  UUIDs (a coin flip DRC never reports — verified). So without
                  --priority, a new pour SMALLER than every different-net zone
                  it ties with (a VBUS island inside a GND plane) is raised above
                  them (priority_reason says so); any tie left (explicit
                  --priority, or a new pour larger than the zone it overlaps) is
                  a stderr WARNING naming today's winner and the `--set-priority`
                  fix, and is listed in JSON priority_ties. Reports {index,
                  outline: rect|polygon, priority, priority_auto,
                  priority_reason, priority_ties, points_mm (polygon)}.
                  INDICES MOVE: the reported `index` is the new pour's position
                  in the RE-SORTED file, and this write may have renumbered the
                  zones that were already there — any such move is a stderr NOTE
                  and the JSON `index_shifts` [{zone, was_index, now_index}]. An
                  --index you stored before an add/remove can name a DIFFERENT
                  zone; re-run `pcbr zones` first.
"# },
    Section { topics: &["zone"], body: r#"  pcbr zone     --board B --keepout --layer F.Cu|In1.Cu|..|B.Cu|L1,L2,..|all
                (--full-board | --area x0,y0,x1,y1 | --points "x,y;x,y;...")
                [--forbid tracks,vias,pads,copperpour,footprints|all] [--name S]
                [--out FILE] [--json]
                  Add a KEEPOUT / RULE AREA instead of a pour: no net, never
                  filled, and the DRC engine keeps the forbidden classes out of
                  it. This is the only way to protect an antenna keep-out, a
                  connector shadow or a mounting-hole exclusion — without one,
                  `autoroute` will happily route straight through the region.
                  --layer takes a COMMA LIST or `all` (every copper layer the
                  board has); a keep-out is normally wanted on the whole stack.
                  --forbid defaults to tracks,vias,pads,copperpour — everything
                  that would put COPPER there, leaving footprint PLACEMENT
                  allowed. (KiCad's own dialog default leaves copperpour ALLOWED;
                  pass --forbid tracks,vias,pads to reproduce it exactly. Every
                  stock KiCad footprint that ships an antenna keep-out forbids
                  all five.) Once created: `route`/`autoroute` route around it,
                  `via` refuses inside it (status refused_rules), `fill` pours
                  around it when copperpour is forbidden, `drc` reports
                  items_not_allowed for copper that gets in, `zones` lists it and
                  `pcbr locate --region x0,y0,x1,y1 --grid P` marks its cells
                  `K`. Reports {kind: keepout, index, layers, forbids,
                  area_mm, outline_area_mm2, index_shifts}. Snapshots.
"# },
    Section { topics: &["zone"], body: r#"  pcbr zone     --board B (--index N | --net NAME|CODE [--layer L])
                (--remove | --set-priority P) [--out FILE] [--json]
                  EDIT an existing zone instead of adding one: --remove deletes
                  it (an obsolete pour left in the file is dead data that still
                  fills, and there was no way to delete one), --set-priority P
                  changes its fill priority IN PLACE, no delete-and-recreate —
                  the fix when a pour loses its outline to a same-layer zone at a
                  higher priority. Select by --index N (the index `pcbr zones`
                  prints) or by --net/--layer when that matches exactly ONE zone;
                  an ambiguous selector is an error listing the candidates.
                  Either edit CLEARS the stored fill, so run `pcbr fill`
                  afterwards. Reports {action, index, zone, priority,
                  zones_total, refill_needed, index_shifts}. Snapshots.
                  A --remove RENUMBERS the zones after it (the index is a
                  position in the file); `index_shifts` names every move.
                  --index addresses the BOARD's own zones only — a keep-out
                  owned by a footprint (`zones` shows `owner: REF`) is part of
                  that part and is refused with that explanation.
"# },
    Section { topics: &["text"], body: r#"  pcbr text     --board B --ref R|R*|A,B [--field reference|value|both]
                (--at X,Y | --offset dx,dy) [--rot DEG] [--hide|--show]
                [--dry-run] [--out FILE] [--json]
                  Move / rotate / hide a footprint's REFERENCE (default) or
                  VALUE text — the fix for silk overlaps, which `drc` reports as
                  "Graphic on F.Silkscreen" warnings and which moving the PART
                  would otherwise be the only way to clear. --at X,Y is an
                  absolute board position (single footprint only); --offset
                  dx,dy places the text that far from the footprint ORIGIN in
                  board space (works for a batch); --rot DEG sets the absolute
                  text angle; --hide/--show toggle visibility — a hidden field
                  leaves the silkscreen entirely, so its silk violations go with
                  it (DRC skips invisible text, as KiCad does). --ref takes one
                  refdes, a comma list, or a `*` glob (`R*`, `*`), so a whole
                  board's refdes silk can be moved or hidden in one call.
                  Reports {changed, fields:[{ref,field,from,to}]}. Snapshots.
                  It moves FIELDS only; for a footprint's own silk GRAPHICS
                  (body outline, pin-1 marker, fp_text) use `pcbr silk`.
                  --dry-run COMPUTES the move and reports what it would do to the
                  silkscreen, WITHOUT writing the board or minting a tag: it runs
                  the same full DRC you would run afterwards, on the moved board,
                  and diffs the silk/text findings. Adds
                  silk:{before:{total,by_type}, after:{total,by_type}, delta,
                  introduced:[{type,severity,message,what,at}], resolved:[...]},
                  plus dry_run:true, written:false, out:null. `introduced` names
                  the parts the text would land on — which is what turns silk
                  fixing from guess-and-recheck (18 moves and 3 DRC passes, two of
                  them parking a refdes on one just moved) into one pass. A dry
                  run and the real move report the same `fields`, so the only
                  difference is that nothing was written. --dry-run and --out
                  contradict each other.
"# },
    Section { topics: &["silk"], body: r#"  pcbr silk     --board B --ref J1|J*|A,B [--index N,M|UUID,..]
                [--offset dx,dy | --to-layer NAME | --delete | --hide|--show]
                [--dry-run] [--out FILE] [--json]
                  List or edit a footprint's own SILKSCREEN GRAPHICS — the body
                  outline, the pin-1 marker, a polarity bar, an fp_text — which
                  `text` cannot touch. With no action it LISTS them:
                  {ref, refs:[..], count, items:[{ref,index,uuid,kind,layer,start,
                  end,width_mm,bbox_mm}], footprints:[{ref,items:[..]}]}.
                  `items` is ALWAYS the flat ROW LIST and every row carries its
                  own `ref`; `count` is the number of rows. (It used to publish
                  `items` twice with two different types — a count at the top
                  level, a list inside each `footprints` entry — and a reader
                  written against the shape documented here died on the missing
                  top-level `ref`.) `ref` is the matched part when exactly one
                  matched and null under a multi-part glob, where `refs` lists
                  them; `footprints` keeps the per-part grouping.
                  --index picks specific items: a listing index, or an item
                  uuid (or a >=8-char uuid prefix). PREFER THE UUID across
                  several edits: every write re-sorts the footprint's graphics,
                  so an index from an older listing can name a different item.
                  This is the fix for `W silk_edge_clearance | Graphic on
                  Edge.Cuts / Graphic on F.Silkscreen [J1 graphic]` on an edge
                  connector, which previously had no remedy but moving the
                  connector inboard: --to-layer F.Fab takes the drawing off the
                  silkscreen while KEEPING it as fabrication documentation
                  (the usual fix), --offset dx,dy nudges it inboard, --delete
                  removes it. --hide/--show apply to fp_TEXT only: a graphic
                  has no visibility flag in the file format, and silk says so
                  rather than doing nothing.
                  SCOPE: this edits the footprint INSTANCE in THIS board (what
                  is plotted and what DRC reads), not the footprint LIBRARY —
                  re-importing the footprint from its library would undo it.
                  Snapshots. Verify with
                  `render --board B --silk --area <around the edge>`.
                  --dry-run works exactly as it does on `text`: the edit is
                  computed and the silk/text DRC findings it would introduce or
                  resolve are reported (dry_run, written:false, silk:{before,
                  after, delta, introduced, resolved}), and NOTHING is written
                  and no tag minted. --dry-run and --out contradict each other.
"# },
    Section { topics: &["set-zone-connect"], body: r#"  pcbr set-zone-connect --board B --ref <FP.pad[,FP.pad..]>
                --mode inherited|none|thermal|solid|tht-thermal
                [--net NAME|CODE] [--dry-run] [--out FILE] [--json]
                  Set a pad's LOCAL zone-connection override (the Pad Properties
                  "Connection to copper zones" field), serialized as
                  (zone_connect N): inherited=-1 (REMOVES the override, falls back
                  to the footprint/zone default), none=0 (isolate), thermal=1
                  (relief spokes), solid=2 (FULL — pad flooded by copper), tht-
                  thermal=3. The targeted remedy for a `drc` starved_thermal a pad
                  can't spoke: `--mode solid` floods it. CAVEAT: solid removes
                  thermal relief (electrically fine for a GND pour, but harder to
                  hand-solder/rework); `none` only if the pad truly shouldn't
                  connect; widening a spoke won't fix a spoke-COUNT shortage. --ref
                  is one pad (U4.2) or a `*` glob (U4.*, U4, *.1) for the batch
                  "Push Pad Properties" form; --net scopes the batch to one net.
                  It also takes the SAME `#N` / `@x,y` disambiguators `route`,
                  `locate`, `ratsnest` and `islands` print and accept for a
                  footprint with several pads sharing a number: J1.S1#1 is the
                  first S1 pad in board order, J1.S1@3.150,21.820 the one nearest
                  that mm coordinate (its comma belongs to the coordinate, not to
                  the comma list), and bare J1.S1 still means all four. An
                  out-of-range #N says how many such pads exist and which indices
                  are valid, and writes nothing.
                  --ref also takes a COMMA LIST of those (J1.A12,J1.B1 — e.g. two
                  pads at the same spot, which each carry their own setting); a
                  term matching nothing is an error naming that term and what
                  the board has instead, and nothing is written. Reports every
                  matched pad old -> new and the count that actually CHANGED
                  (JSON {count, changed, unchanged, pads:[{ref,old,new,changed}]});
                  the text form lists only changed pads and names any deliberate
                  non-inherited override it replaced. --dry-run reports the same
                  without writing — check it before a batch `--ref "*" --mode
                  inherited`, which also reverts pads set on purpose.
                  Snapshots; run `pcbr fill` afterwards to realise the change.
"# },
    Section { topics: &["gerbers"], body: r#"  pcbr gerbers  --board B --out DIR [--drill] [--json]
                  Plot gerbers (and, with --drill, drill files) into DIR via
                  kicad-cli-rs, then list the files produced.
"# },
    Section { topics: &["render-gerber"], body: r#"  pcbr render-gerber --dir DIR --out FILE.png [--layers L1,L2] [--all] [--json]
                  Rasterise the plotted gerbers in DIR (a visual check of the
                  gerbers) into ONE PNG PER LAYER, named from the --out stem:
                  FILE.F_Cu.png, FILE.In1_Cu.png, …, FILE.F_Silkscreen.png.
                  FILE.png itself is NOT written.
                  The layers are DISCOVERED from the directory: by default every
                  COPPER layer plotted (so a 4-layer board's In1/In2 are
                  rasterised, not silently dropped), both silkscreens and
                  Edge.Cuts. --layers names an explicit set (F.Cu, In1.Cu,
                  In1_Cu and F.Silkscreen all resolve); --all takes every gerber
                  in the directory (mask, paste, courtyard, fab, user).
                  --json reports {pngs, empty_layers (gerber present, no draw
                  items), missing_layers (asked for, not plotted),
                  gerber_layers (every layer DIR holds a gerber for), warnings}
                  and passes on any rasteriser warnings.
"# },
    Section { topics: &["score"], body: r#"  pcbr score    --board B [--fab PROFILE] [--json]
                  A rollup for comparing candidates: completion %, unconnected,
                  DRC errors, track length, vias, and a composite quality. --fab
                  PROFILE scores DRC errors against that fabrication profile.
"# },
    Section { topics: &["place"], body: r#"  pcbr place    --board B (--ref R --at X,Y [--rot DEG] [--side top|bottom]
                [--lock] | --from FILE.json) [--rip-copper | --keep-copper]
                [--out FILE] [--json]
                  Move footprint R so its ORIGIN lands at (X,Y) mm (optional
                  absolute --rot). Translates every child (pads + silk + fields
                  + the footprint's own keepout/rule-area zones) so the
                  footprint stays intact; --rot rotates them about the origin.
                  --from applies a JSON batch
                  [{"ref":"U1","x":..,"y":..,"rot":..}]. Snapshots first.
                  A --from batch is ATOMIC: if ANY part in it is refused (see the
                  copper contract below) nothing is written and no part moves.
                  The refusal names refused_refs and movable_refs so you can
                  either drop the blockers or re-run the whole batch with
                  --rip-copper (--from and --rip-copper DO combine).
                  SIDE (--side top|bottom): a REAL flip, KiCad's
                  FOOTPRINT::SetLayerAndFlip — the part is MIRRORED LEFT-RIGHT
                  about the --at origin, its pads move to B.Cu/B.Mask/B.Paste,
                  its silk/fab/courtyard move to the B.* layers, its texts get
                  the mirrored flag, and its orientation becomes 180 - the old
                  one (pass --rot to name an absolute angle instead; --rot is
                  applied AFTER the flip). Flipping a part that is already on
                  that side is a no-op (`flipped: false` in the report). A
                  footprint carrying a child pcbr cannot mirror (a dimension,
                  table, reference image, barcode or ellipse) is REFUSED —
                  status refused_cannot_flip, nothing written, exit 2 — rather
                  than half-mirrored. `footprint --lib-id .. --at X,Y --side
                  bottom` shows the exact result before you commit.
                  ROTATION CONVENTION (--rot): degrees, ABSOLUTE (not a delta),
                  KiCad's own sense — positive angles turn the part
                  COUNTER-CLOCKWISE as it appears in `render`. Board coordinates
                  have +X right and +Y DOWN, so a footprint-local point (lx,ly)
                  lands at (lx·cos+ly·sin, -lx·sin+ly·cos) from the origin.
                  Concretely, for a part whose pins run +Y at rot 0 (the usual
                  vertical pin header): rot 90 -> pins run +X, rot 180 -> -Y,
                  rot 270 -> -X. Pin 1 stays on the footprint origin if that is
                  where the library put it; --rot rotates about the ORIGIN, not
                  about the part's centre, so a part whose origin is off-centre
                  also moves. `pcbr footprint --lib-id .. --rot 90` shows the
                  exact pad coordinates a rotation produces before you commit
                  to it, and `locate --ref R` confirms them after.
                  COPPER CONTRACT: copper does NOT move with the part. If any
                  moved part carries copper (a track/arc END or a via CENTRE on
                  one of its pads), place REFUSES by default — status
                  refused_carries_copper, nothing written, exit 2 — because the
                  tracks would stay behind, possibly crossing another net's pad
                  and SHORTING the board while `status` still read routed.
                  --rip-copper rips those nets' track/arc copper first and then
                  moves (vias are KEPT, as `rip --net` keeps them; re-route the
                  nets after). --keep-copper moves anyway, leaving the copper
                  where it is, with a stderr WARNING and copper_left in the
                  report — check `conflicts` afterwards. Reports {moved, count,
                  copper_nets, copper_ripped, vias_kept, copper_left}.
                  The REFUSAL keeps the same shape, so one reader handles both:
                  {status: "refused_carries_copper", moved: [], count: 0,
                  atomic: true, carries_copper:[{ref,items}], refused_refs,
                  movable_refs, nets, copper_items, hint} — `moved` is always an
                  array and `count` always its length.
"# },
    Section { topics: &["autoplace"], body: r#"  pcbr autoplace --board B --strategy grid [--out place.json] [--json]
                  A naive SEED placement: unstack parts onto a grid (sorted by
                  refdes, row-major, ~spacing from the largest bbox + margin,
                  inside the board outline if present). NOTE: this command ALWAYS
                  rewrites the board in place (snapshotting first). Unlike every
                  other mutating command, --out does NOT redirect the board — it
                  names a file to ALSO write the placement JSON (the --from
                  format) to; the board is still written to --board either way.
                  The grid strategy is deterministic (no --seed). Not a finish.
                  PRE-ROUTE ONLY: autoplace moves EVERY part, so on a board that
                  already carries copper it is refused (exit 2, nothing written)
                  — it would leave every track behind. Rip first, or move parts
                  one at a time with `place --rip-copper`.
"# },
    Section { topics: &["outline"], body: r#"  pcbr outline  --board B [--size WxH [--origin X,Y] | --rect x0,y0,x1,y1 |
                --fit [--margin M]] [--allow-offboard R1,J1 [--reason TEXT]]
                [--clear-offboard R1|all] [--dry-run] [--out FILE] [--json]
                  Change the board outline AFTER init, keeping placement, routing
                  and pours. RECTANGLES ONLY: the outline is redrawn as four
                  Edge.Cuts segments; a shaped outline (rounded corners, notches)
                  is refused, never squared off. --size keeps the current top-left
                  corner unless --origin is given; --fit is the tightest rectangle
                  around every footprint (pads+graphics), all copper (plus the
                  copper-to-edge clearance) and every zone not drawn to the board
                  edge, plus --margin (default 1.0 mm), rounded OUT to 0.1 mm.
                  REFUSED (exit 1, nothing written, every offending item named)
                  if any footprint, pad, track, via, zone or interior cut-out
                  would end up outside, or copper inside the copper_edge_clearance
                  band — unless it was ALREADY so under the current outline
                  (listed as pre_existing: drc cannot get worse). Zones: every
                  outline is clipped to the new edge, a pour that reached all
                  four old edges also grows to the new ones, and filled pours are
                  refilled. No resize flag = show the outline, the --fit size and
                  the declared offboard parts. --allow-offboard J1 --reason TEXT
                  RECORDS a deliberate edge part in the board file (property
                  pcbr_allow_offboard): place-check then accepts it, outline
                  exempts it, and drc/status/score ANNOTATE its edge violations
                  (still counted — a decision annotates, it never hides).
                  --clear-offboard J1 (or all) removes the decision.
"# },
    Section { topics: &["place-check"], body: r#"  pcbr place-check --board B [--allow-overhang MM] [--allow-offboard R1,J1]
                [--except GND,+3V3] [--from CAND.json | --ref R --at X,Y
                [--rot DEG]] [--json]
                  Placement quality — the cheap, PRE-ROUTE routability check; run
                  it in the placement loop (see PLACEMENT WORKFLOW below).
                  SCORE A CANDIDATE WITHOUT COMMITTING IT: --from CAND.json (the
                  same file `place --from` takes) or --ref R --at X,Y [--rot DEG]
                  applies those moves to an IN-MEMORY copy and scores that. The
                  board file is NOT written and no snapshot is minted, so a
                  floorplan can be evaluated before it is committed and a routed
                  board can be probed at all (a real `place` there is refused by
                  the copper contract). The result carries `candidate`
                  {from, moves, written:false} and is identical to what the same
                  moves score after `place` commits them. Reports
                  {overlaps (real footprint collisions, each with kind = pads |
                  courtyard | bbox — what collides, most severe first: pad boxes,
                  else the courtyard POLYGONS (the same poly-vs-poly test drc's
                  courtyards_overlap uses, so the two AGREE — a T- or L-shaped
                  module courtyard is not its bounding box), else, only when a
                  part draws NO courtyard for drc to test, the pad+graphics boxes
                  — plus overlap_mm (penetration depth: move a part this far to
                  clear), courtyard_overlap_mm, courtyard_overlap_area_mm2,
                  pads_overlap_mm, area_mm2, and — so a fix is a MEASUREMENT and
                  not a guess — a_bbox_mm / b_bbox_mm (the two rectangles that
                  actually collided), a_courtyard_mm / b_courtyard_mm,
                  overlap_bbox_mm (their intersection), clear_by_mm
                  {left,right,up,down} (how far to move part `b` each way to
                  clear it; `up` is toward the TOP of the render, i.e. -y), and
                  fix {move, dir, dist_mm, at, command} — the cheapest single
                  move, as the exact `place --at` that performs it),
                  graphic_overlaps (pairs whose SILKSCREEN graphics touch but
                  whose copper and courtyards do not — informational, NOT counted
                  in overlaps, because it is not a placement error; each row
                  names its `layers`. Two classes are COUNTED in
                  graphic_overlaps_suppressed {fab_only, no_graphic_contact}
                  rather than listed, because no placement can clear them: a
                  touch only on F.Fab/B.Fab (a documentation layer that is never
                  manufactured, and a module's fab body drawing spans its whole
                  footprint), and a pair whose overall boxes intersect while no
                  graphic touches at all — a part sitting legally in a notched
                  courtyard),
                  edge_clearance_mm + edge_clearance_items (pads that are ON the
                  board but inside the copper-edge keep-out band — {ref, what,
                  side, clearance_mm, required_mm, short_by_mm, bbox_mm}. This is
                  a DIFFERENT test from offboard: a part 100 % on the board can
                  still be a drc copper_edge_clearance ERROR, and this reports it
                  at placement time using the SAME rule value drc gates on (the
                  sibling .kicad_pro's min_copper_edge_clearance, else the board
                  default). It measures pad boxes against the Edge.Cuts BOUNDING
                  BOX; for a non-rectangular outline drc is authoritative.
                  --allow-offboard R also exempts R from this band, since a
                  deliberate board-edge part is inside it on purpose),
                  offboard (refs whose geometry leaves the
                  Edge.Cuts outline), offboard_items (per ref: the worst
                  offending item and every one of them — {what (pad R1.2 /
                  courtyard / graphics), side (which board edge), overhang_mm,
                  bbox_mm}, so you can move the part by exactly that much),
                  offboard_allowed (the same rows for parts accepted by
                  --allow-overhang / --allow-offboard), ratsnest_len_mm (total
                  unrouted length, a routability proxy), crossings (ratsnest
                  crossings over ALL edges), crossings_signal +
                  crossings_excluded_nets, worst_edges,
                  keepouts (rule areas ALREADY on the board, biggest first —
                  {ref (null for a board-owned one), layers (intersected with
                  the board's ENABLED layers, not the library's 32), forbids,
                  bbox_mm, size_mm, area_mm2, board_area_pct}. A module that
                  ships an antenna keep-out drops a no-copper region the router
                  and the filler both honour; nothing used to mention it while
                  the part could still be MOVED. A candidate placement carries
                  its keep-out with it, so --ref R --at X,Y answers where the
                  region would land),
                  stranded_keepouts (footprint
                  keepout/rule areas still at library-local coordinates, outside
                  their own footprint — left behind by an older pcbr that did not
                  move them with the part; they cause phantom items_not_allowed
                  DRC errors and protect nothing; expected_bbox_mm is where they
                  belong)}. Keep overlaps + offboard + edge_clearance_items at 0
                  and minimize ratsnest_len_mm + crossings_signal BEFORE routing.
                  WHICH CROSSING NUMBER: drive crossings_signal, not crossings. A
                  board-wide power net contributes one ratsnest edge per pad,
                  those edges fan across the whole board and cross everything,
                  and NO placement removes them — on a 103-edge board GND (30
                  edges) and +3V3 (23) were half the ratsnest, so removing an
                  obvious fan of eight crossing signal nets moved `crossings` by
                  3 %. crossings_signal leaves out every net named by --except
                  plus any net carrying >=10 % of the ratsnest AND >=8 edges (a
                  spine/power net; on a small board nothing qualifies, so
                  crossings_signal == crossings and no signal is discarded);
                  crossings_excluded_nets says exactly which, so the figure is
                  never a mystery. And a TOTAL hides the one bad net:
                  worst_edges lists the longest individual SIGNAL edges
                  ({net,a,b,len_mm}, 5 max) — the single 49 mm connection is the
                  thing to fix, not the sum.
                  --allow-overhang MM accepts any part hanging at most MM mm off
                  the edge; --allow-offboard R1,J1 accepts those refs by any
                  amount (a deliberate board-edge connector). Accepted parts move
                  from offboard to offboard_allowed — still reported, so the
                  decision stays visible, but no longer blocking 0.
                  --except GND,+3V3 additionally excludes those nets from
                  crossings_signal and worst_edges.
"# },
    Section { topics: &["partition"], body: r#"  pcbr partition --board B [--grid NxM] [--by-cluster] [--spine-nets G,V]
                [--out plan.json] [--json]
                  Suggest a spatial clustering of the ratsnest for parallel
                  routing (read-only). Tiles the board bbox into NxM and assigns
                  each connection to the tile its MIDPOINT falls in; a connection
                  whose endpoints straddle two tiles is inter_cluster (deferred).
                  --by-cluster (the default if no --grid) auto-picks NxM from the
                  connection count + bbox aspect. --spine-nets excludes high
                  fanout nets from clustering; the top nets by pad count are
                  always reported as suggested_spine. Emits {spine,
                  suggested_spine, clusters:[{id,region,connections}],
                  inter_cluster}; --out writes it, --json prints it.
"# },
    Section { topics: &["merge"], body: r#"  pcbr merge    --base B --add A [--nets N1,N2] [--out FILE] [--json]
                  Fold a routed cluster copy (--add) into --base, keyed by net
                  NAME (codes are renumbered on save, so name is the only stable
                  key). For each net: removes the base's existing copper on it,
                  then copies the add's tracks over, remapping each to the base's
                  code for that name. Default merges every net the add routed;
                  --nets restricts it. A net absent from base is skipped. Reports
                  {applied,removed,skipped,nets,new_conflicts}. Snapshots before
                  an in-place write.
"# },
    Section { topics: &["freeze"], body: r#"  pcbr freeze   --board B [--net N | --nets N1,N2 | --region x0,y0,x1,y1]
                [--thaw] [--out FILE] [--json]
                  Mark tracks immovable (set their (locked yes) flag) so the PNS
                  router routes AROUND them instead of shoving them — the fan-out
                  lane-keeper for the shared spine. --net/--nets (net NAMES, the
                  singular form mirrors route/via/rip) locks every track on those
                  nets; --region (mm) locks every track lying wholly inside the
                  rect. The PNS world build honours the flag (locked tracks are
                  marked MK_LOCKED; the shove core walks around a locked obstacle),
                  so freezing genuinely prevents a shove. --thaw inverts the verb
                  (UNLOCK the selected tracks; with no selector it releases the
                  whole board) and reports {thawed}. With NO selector and no
                  --thaw it is a read-only lock-STATE query (reports {locked,
                  tracks}, exit 0). Reports {frozen, nets:[..] | region}.
                  Snapshots before an in-place write.
"# },
    Section { topics: &["conflicts"], body: r#"  pcbr conflicts --board B [--limit N] [--json]
                  Count inter-net copper collisions via DRC (clearance /
                  shorting / solder-mask bridge / hole clearance between DIFFERENT
                  nets) — the fan-out merge gate. Reports {count, rules, shown,
                  truncated, limit, scope, items:[{type,severity,message,
                  at:[{what,x,y}]}]}; ignores silk/edge/courtyard/unconnected
                  noise. scope = {counts:"inter_net_copper_collisions", types:[the
                  counted DRC types], includes_unconnected:false, quick:false,
                  region:null} — the same shape `drc` reports, so its count equals
                  drc's by_type summed over these types. Items are listed errors
                  first; --limit N caps them (default: all), with truncated/shown
                  and a text "… N more not shown" line.
"# },
    Section { topics: &["netclass"], body: r#"  pcbr netclass --board B --class NAME [--width W_mm] [--clearance C_mm]
                [--via-size V_mm] [--via-drill D_mm] [--nets A,B,C] [--json]
                  Create or edit a net class and assign nets, in the board's
                  SIBLING .kicad_pro project file (net classes are project-
                  scoped in KiCad — NET_SETTINGS lives in the .kicad_pro, never
                  the .kicad_pcb). --class NAME upserts the class (the name
                  Default edits the default class); --width/--clearance/
                  --via-size/--via-drill (mm) set its fields, leaving unset
                  fields untouched on an existing class. --nets A,B,C records an
                  explicit net-name -> class assignment (the KiCad label form).
                  If no .kicad_pro exists one is created. Once assigned, the
                  class binds BOTH in DRC (drc/status/score read the project) and
                  in the router (route/autoroute/route-net resolve the class
                  clearance to shove and the class width to lay). Reports
                  {classes:[..], assignments:{..}, clearance_geometry}.
                  --clearance IS CHECKED AGAINST THE BOARD'S PAD GEOMETRY before
                  it is written: pads on different nets that this class governs
                  and that sit CLOSER than the requested clearance can never
                  satisfy it — no routing can move a connector's own pads — so
                  each is a permanent DRC conflict. A Power clearance of 0.25 mm
                  on a USB-C part whose VBUS and GND pads are 0.20 mm apart made
                  8 unfixable conflicts on a board with zero copper. The value is
                  still WRITTEN (a tighter-than-geometry clearance is a legitimate
                  temporary choice) but a stderr WARNING names the offending pads
                  and the largest clearance the geometry carries, and
                  clearance_geometry:{impossible_pairs, tightest_gap_mm,
                  max_satisfiable_clearance_mm, pairs:[{pads,nets,gap_mm,at,
                  same_footprint}]} carries the same as data. It is null when the
                  geometry carries the value. The gap is measured with the same
                  shape-collision test DRC uses, not centre-to-centre.
"# },
    Section { topics: &["rules"], body: r#"  pcbr rules    --board B [--fab PROFILE] [--json]
                  The board's DRC minimums (min_track_width, min_clearance,
                  min_via_annular_width, min_through_hole_diameter,
                  min_via_diameter). KiCad keeps these in the sibling .kicad_pro
                  (board.design_settings.rules), not the .kicad_pcb. Without
                  --fab: report each effective value and its source (project |
                  board default). With --fab PROFILE (jlcpcb|standard): WRITE the
                  profile's minimums there (creating the .kicad_pro if absent,
                  preserving every other key), so plain drc/status/score/conflicts
                  gate at the fab's values from now on — the persistent form of
                  `drc --fab`. Reports {rules:[{constraint, mm, source,
                  previous_mm, relaxed}]}. The board file is not touched.
"# },
    Section { topics: &["placement"], body: r#"PLACEMENT WORKFLOW — place, CHECK, SEE, then route:
  Placement decides routability: a good layout routes; a bad one fights every
  net. Treat placement as a loop and DO NOT route a placement you have not both
  CHECKED and LOOKED AT.
    0. pcbr list --board B --json           — every part's size and courtyard in
         one call; `pcbr footprint --lib-id <id> [--rot 90]` for a part's PAD
         geometry (sizes, pitch, escape gap) BEFORE it is placed. Do not grep
         `.kicad_mod` files; these two commands are the answer, and `footprint
         --rot` shows what a rotation does before you commit to it.
    1. place / autoplace / place --from    — lay the parts out.
    2. pcbr place-check --board B --json    — run this after EVERY placement change.
         Drive `overlaps`, `offboard` and `edge_clearance_items` to 0, and minimize
         `ratsnest_len_mm` and `crossings_signal` (NOT `crossings` — see the
         command's help: the total is dominated by power-net edges no placement can
         move). Each overlap row carries a `fix` with the exact `place --at` that
         clears it, so a fix is one command, not a bisect. If the numbers are high,
         re-place (move/rotate parts) BEFORE you route — not after.
    3. pcbr render --board B --refs --ratsnest --out place.png   — then OPEN the
         image and look: are the buses short and parallel to their connector? do
         any parts collide? does a net have no escape corridor out of its pad? The
         picture reveals congestion the numbers miss; an agent should view it.
    4. Iterate 1-3 until place-check is clean and the render looks routable, THEN
         route. Copper does NOT follow a part: once a part is routed, `place`
         refuses to move it unless you pass --rip-copper (rip the moved nets'
         track copper, then re-route them) or --keep-copper (move it and own the
         consequences). Converge on the placement BEFORE you route.
  For routed boards, `render` already draws EVERY enabled copper layer by default
  (each a distinct colour; inner-layer traces are drawn, not just vias) — narrow it
  with --layers only when you want one side on its own.
  To judge whether the board is READABLE FOR ASSEMBLY, add --refs (each part's real
  reference silk, at the position `pcbr text` put it) or --silk (the whole
  silkscreen: fields, fp_texts and footprint silk graphics). Both draw the stored
  geometry, so a `text`/`silk` edit is visible in the very next render; `drc` only
  tells you nothing COLLIDES.
"# },
];

/// Resolve a command name or alias to its index row.
fn canonical_command(name: &str) -> Option<&'static CommandHelp> {
    COMMANDS
        .iter()
        .find(|c| c.name == name || c.aliases.contains(&name))
}

/// Every section that answers for `topic`, in manual order.
fn sections_for(topic: &str) -> Vec<&'static Section> {
    SECTIONS
        .iter()
        .filter(|s| s.topics.contains(&topic))
        .collect()
}

/// The index: one line per command, grouped, plus the guide topics. This is
/// what bare `--help` prints — ~60 lines, so it survives a tool-output limit.
/// [R3-20: the whole manual used to print here, and from every `<cmd> --help`.]
fn help_index() -> String {
    let mut s = String::new();
    s.push_str(BANNER);
    s.push_str("\n\nusage: pcbr <command> [--flags]   (a flag may also precede the command)\n");
    s.push_str("  pcbr <command> --help    just that command's section of the manual\n");
    s.push_str("  pcbr help <topic>        the same, and the guide topics below\n");
    // The size hint is measured, not guessed: the manual is ~100 KB and an
    // agent that pipes it into a tool-output buffer loses the lot. [R3-20]
    s.push_str(&format!(
        "  pcbr --help --all        the whole manual ({} KB — redirect it to a file)\n",
        manual_bytes() / 1024
    ));
    s.push_str("  pcbr --help --json       this index as JSON\n\ncommands:\n");
    let mut group = "";
    for c in COMMANDS {
        if c.group != group {
            group = c.group;
            s.push_str(&format!("  {group}:\n"));
        }
        let alias = if c.aliases.is_empty() {
            String::new()
        } else {
            format!(" (also {})", c.aliases.join(", "))
        };
        s.push_str(&format!("    {:<17}{}{alias}\n", c.name, c.summary));
    }
    s.push_str("\nguide topics (pcbr help <topic>):\n");
    for (name, summary) in GUIDES {
        s.push_str(&format!("    {name:<17}{summary}\n"));
    }
    s.push_str("\nEvery command takes --json. `--board B` may come before the command.\n");
    s
}

/// How big `--help --all` is, for the hint in the index.
fn manual_bytes() -> usize {
    SECTIONS.iter().map(|s| s.body.len()).sum()
}

/// The whole manual: the index, then every section in file order.
fn help_all() -> String {
    let mut s = help_index();
    s.push('\n');
    s.push_str(&"=".repeat(78));
    s.push_str("\nTHE MANUAL — one section per command, in the index's order.\n\n");
    for sec in SECTIONS {
        s.push_str(sec.body);
    }
    s
}

/// One topic's help: its section(s), then where to go next. Nothing else —
/// this is the fix for `route --help` printing the other 47 commands too.
fn help_topic(topic: &str) -> Option<String> {
    let cmd = canonical_command(topic);
    let canon = cmd.map(|c| c.name).unwrap_or(topic);
    let secs = sections_for(canon);
    if secs.is_empty() {
        return None;
    }
    let mut s = String::new();
    match cmd {
        Some(c) => s.push_str(&format!("pcbr {} — {}\n\n", c.name, c.summary)),
        None => s.push_str(&format!("pcbr help {topic}\n\n")),
    }
    for sec in secs {
        s.push_str(sec.body);
    }
    let mut next: Vec<String> = Vec::new();
    if let Some(c) = cmd {
        for g in c.see_also {
            next.push(format!("pcbr help {g}"));
        }
    }
    next.push("pcbr --help".to_string());
    s.push_str(&format!("\nsee also: {}  (`--help --all` for the whole manual)\n", next.join(", ")));
    Some(s)
}

/// The index as JSON, for a scripted consumer that wants the topic list
/// without scraping columns. Hand-rolled: the strings are ASCII prose with no
/// quotes or backslashes (a test pins that), so no escaping is needed.
fn help_json() -> String {
    let mut s = String::from("{\n  \"commands\": [\n");
    for (i, c) in COMMANDS.iter().enumerate() {
        let aliases: Vec<String> = c.aliases.iter().map(|a| format!("\"{a}\"")).collect();
        let see: Vec<String> = c.see_also.iter().map(|a| format!("\"{a}\"")).collect();
        s.push_str(&format!(
            "    {{\"name\": \"{}\", \"group\": \"{}\", \"summary\": \"{}\", \"aliases\": [{}], \"see_also\": [{}], \"help\": \"pcbr {} --help\"}}{}\n",
            c.name,
            c.group,
            c.summary,
            aliases.join(", "),
            see.join(", "),
            c.name,
            if i + 1 == COMMANDS.len() { "" } else { "," }
        ));
    }
    s.push_str("  ],\n  \"guides\": [\n");
    for (i, (name, summary)) in GUIDES.iter().enumerate() {
        s.push_str(&format!(
            "    {{\"name\": \"{name}\", \"summary\": \"{summary}\", \"help\": \"pcbr help {name}\"}}{}\n",
            if i + 1 == GUIDES.len() { "" } else { "," }
        ));
    }
    s.push_str("  ]\n}\n");
    s
}

/// The names only, for an error message: wide enough to scan, small enough to
/// keep the ERROR the first thing on the screen.
fn command_names() -> String {
    let mut s = String::from("commands:");
    let mut col = 0;
    for c in COMMANDS {
        if col == 0 || col + c.name.len() + 1 > 74 {
            s.push_str("\n ");
            col = 1;
        }
        s.push(' ');
        s.push_str(c.name);
        col += c.name.len() + 1;
    }
    s.push_str("\n\n`pcbr --help` for one line each, `pcbr <command> --help` for a command.\n");
    s
}

/// `pcbr <cmd> --help` / `pcbr help <cmd>` / `pcbr --help [--all|--json]`.
/// Returns the process exit status.
fn print_help(topic: Option<&str>, all: bool, json: bool) -> i32 {
    match topic {
        None if json => print!("{}", help_json()),
        None if all => print!("{}", help_all()),
        None => print!("{}", help_index()),
        Some(t) => match help_topic(t) {
            Some(h) => print!("{h}"),
            None => {
                eprintln!("pcbr: no help topic '{t}'");
                if let Some(near) = nearest_command(t) {
                    eprintln!("      did you mean '{near}'?");
                }
                eprintln!("\n{}", command_names());
                return 2;
            }
        },
    }
    0
}

/// An unrecognised subcommand: the ERROR first, then the names — never the
/// manual. [R3-20: a typo used to bury the message under 700 lines.]
fn die_unknown_command(name: &str) -> ! {
    eprintln!("pcbr: unknown command '{name}'");
    if let Some(near) = nearest_command(name) {
        eprintln!("      did you mean '{near}'?  (`pcbr {near} --help`)");
    }
    eprintln!("\n{}", command_names());
    std::process::exit(2)
}

/// The closest command name within a small edit distance, for the "did you
/// mean" line. `outlin` -> `outline`; an unrelated word gets no suggestion.
fn nearest_command(name: &str) -> Option<&'static str> {
    let budget = if name.len() <= 4 { 1 } else { 2 };
    COMMANDS
        .iter()
        .flat_map(|c| std::iter::once(c.name).chain(c.aliases.iter().copied()))
        .map(|n| (edit_distance(name, n), n))
        .filter(|&(d, _)| d <= budget)
        .min_by_key(|&(d, n)| (d, n))
        .map(|(_, n)| n)
}

/// Plain Levenshtein distance over bytes (command names are ASCII).
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// A tiny flag bag: `--key value` and bare `--flag` toggles. A value key may
/// REPEAT (`--waypoints A --waypoints B`); every occurrence is kept in order, so
/// `get` returns the last (back-compat) and `get_joined` concatenates them all.
struct Args {
    map: std::collections::HashMap<String, Vec<String>>,
    flags: std::collections::HashSet<String>,
}

impl Args {
    /// Parse the argv tail. Known `value_keys` consume the next token; a bare
    /// `--x` must be in `bool_flags` (else it is rejected as unknown).
    ///
    /// VALIDATION: previously any unrecognised `--x` was silently absorbed as a
    /// no-op boolean. For an LLM-driven CLI that is a real footgun — a typo'd
    /// `--dry-run`→`--dryrun` would be ignored and the route would COMMIT, and
    /// `--rasntest` would render nothing. Each `cmd_*` now declares BOTH its
    /// value keys and its allowed boolean flags, and an unknown `--key` is a
    /// loud `die` rather than a silent no-op. [review unknown-flag validation]
    fn parse(argv: &[String], value_keys: &[&str], bool_flags: &[&str]) -> Args {
        let mut map: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut flags = std::collections::HashSet::new();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            if let Some(key) = a.strip_prefix("--") {
                if value_keys.contains(&key) {
                    let v = argv
                        .get(i + 1)
                        .unwrap_or_else(|| die(&format!("--{key} needs a value")));
                    // §1.6 — accumulate REPEATED occurrences in order (e.g. two
                    // `--waypoints` flags) instead of silently dropping all but the
                    // last. `get` still returns the last; `get_joined` sees them all.
                    map.entry(key.to_string()).or_default().push(v.clone());
                    i += 2;
                } else if bool_flags.contains(&key) {
                    flags.insert(key.to_string());
                    i += 1;
                } else {
                    die(&format!(
                        "unknown flag --{key} (allowed: {})",
                        Self::usage_keys(value_keys, bool_flags)
                    ));
                }
            } else {
                die(&format!("unexpected argument: {a}"));
            }
        }
        Args { map, flags }
    }

    /// A sorted, comma-joined list of a command's accepted `--keys` (value keys
    /// suffixed ` <v>`), for the unknown-flag error message.
    fn usage_keys(value_keys: &[&str], bool_flags: &[&str]) -> String {
        let mut all: Vec<String> = value_keys
            .iter()
            .map(|k| format!("--{k} <v>"))
            .chain(bool_flags.iter().map(|k| format!("--{k}")))
            .collect();
        all.sort();
        all.join(", ")
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.map.get(key).and_then(|v| v.last()).map(|s| s.as_str())
    }

    /// All occurrences of a repeated value key, joined by `sep` in argv order.
    /// `--waypoints "110,95" --waypoints "110,108"` → `"110,95;110,108"`, so two
    /// flags behave exactly like the single combined string (§1.6). Returns `None`
    /// when the key was never given.
    fn get_joined(&self, key: &str, sep: &str) -> Option<String> {
        self.map.get(key).map(|v| v.join(sep))
    }

    fn req(&self, key: &str) -> &str {
        self.get(key)
            .unwrap_or_else(|| die(&format!("missing required --{key}")))
    }

    fn has(&self, key: &str) -> bool {
        self.flags.contains(key)
    }
}

/// §7.1 — reorder argv so the subcommand leads, regardless of where the caller
/// put it: `pcbr --board B status` becomes `pcbr status --board B`. The
/// subcommand is the first bare token that is NOT the VALUE of a preceding
/// `--flag` — so the `B` in `--board B` is skipped and `status` is found. Every
/// other token keeps its order, so the per-command parser still sees an intact
/// `--board B` pair. If argv already leads with a bare token, or there is no
/// bare subcommand at all (e.g. only `--help`), it is returned unchanged.
fn hoist_subcommand(argv: Vec<String>) -> Vec<String> {
    let mut i = 0;
    let mut sub = None;
    while i < argv.len() {
        if argv[i].starts_with("--") {
            // A `--key value` pair: skip the value too (it is not the
            // subcommand). A trailing `--key` with no value just advances by one.
            i += 2;
        } else if argv[i].starts_with('-') {
            // A short flag like `-h`; not a subcommand value carrier.
            i += 1;
        } else {
            sub = Some(i);
            break;
        }
    }
    match sub {
        Some(0) | None => argv,
        Some(pos) => {
            let mut out = Vec::with_capacity(argv.len());
            out.push(argv[pos].clone());
            out.extend(argv[..pos].iter().cloned());
            out.extend(argv[pos + 1..].iter().cloned());
            out
        }
    }
}

/// Restore the DEFAULT disposition of `SIGPIPE` before anything prints. [H2.7]
///
/// The Rust runtime sets `SIGPIPE` to `SIG_IGN` at startup, so a write to a
/// closed stdout returns `EPIPE` instead of killing the process — and
/// `println!` turns that `EPIPE` into a **panic**:
///
/// ```text
/// $ pcbr dump --board B --net GND | head -4
/// thread 'main' panicked at library/std/src/io/stdio.rs:1166:9:
/// failed printing to stdout: Broken pipe (os error 32)
/// …exit 101
/// ```
///
/// Paging long output through `head` is a reflex, and three of the routing
/// agents hit this repeatedly and read the stack trace as a pcbr crash. Every
/// standard CLI (`yes`, `ls`, `seq`, `find`) dies quietly on `SIGPIPE` instead;
/// restoring `SIG_DFL` is the canonical way for a Rust CLI to do the same, and
/// it covers EVERY write path (`println!`, `print!`, `write!`, the JSON dump)
/// rather than one call site at a time.
#[cfg(unix)]
fn quiet_on_closed_stdout() {
    // SAFETY: `signal(2)` with SIG_DFL is async-signal-safe and is called once,
    // before any thread is spawned or any output is written.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
fn quiet_on_closed_stdout() {}

fn main() {
    quiet_on_closed_stdout();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // §7.1 — tolerate a flag BEFORE the subcommand (`pcbr --board B status`):
    // the agents naturally wrote the global `--board` first. The subcommand is
    // the first NON-`--flag` token; everything else stays in argv order so the
    // per-command parser still sees its flags. (A leading `-h/--help/help` is a
    // command in its own right and is handled below.)
    let argv = hoist_subcommand(argv);
    let Some(cmd) = argv.first() else {
        // No command at all: the INDEX (~60 lines), not the manual. [R3-20]
        eprintln!("{}", help_index());
        std::process::exit(2);
    };
    let rest = &argv[1..];
    // R3-23 — name the running command in stale-write / write-lock messages.
    state_tag::set_command(cmd);
    // §7.2 — `<subcommand> --help` prints help and exits 0 (was: the per-command
    // parser rejected `--help` as an unknown flag, exit 2). Intercept it before
    // dispatch so EVERY subcommand answers `--help` uniformly.
    //
    // R3-20 — and it prints ONLY that command's section now. It used to print
    // the whole ~75 KB manual, so `route --help | head -3` showed the global
    // banner and reading route's 155 lines meant dumping to a file and `sed`ing
    // a line range out of it.
    if !matches!(cmd.as_str(), "-h" | "--help" | "help")
        && rest.iter().any(|a| a == "--help" || a == "-h")
    {
        if cmd.starts_with('-') {
            // `pcbr --board B --help` — a flag, no subcommand: the index.
            print!("{}", help_index());
        } else {
            match help_topic(cmd) {
                Some(h) => print!("{h}"),
                // `pcbr outlin --help` is a typo, not a help request.
                None => die_unknown_command(cmd),
            }
        }
        return;
    }
    match cmd.as_str() {
        "init" => cmd_init(rest),
        "relayer" => cmd_relayer(rest),
        "netcheck" => cmd_netcheck(rest),
        "render" => cmd_render(rest),
        "status" => cmd_status(rest),
        "ratsnest" => cmd_ratsnest(rest),
        "locate" => cmd_locate(rest),
        "drc" => cmd_drc(rest),
        "route" => cmd_route(rest),
        "autoroute" => cmd_autoroute(rest),
        "route-net" => cmd_route_net(rest),
        "via" => cmd_via(rest),
        "rip" => cmd_rip(rest),
        "undo" => cmd_undo(rest),
        "restore" => cmd_restore(rest),
        "tags" | "history" => cmd_history(rest),
        "checkpoint" => cmd_checkpoint(rest),
        "fill" => cmd_fill(rest),
        "unfill" => cmd_unfill(rest),
        "islands" => cmd_islands(rest),
        "zone" => cmd_zone(rest),
        "set-zone-connect" => cmd_set_zone_connect(rest),
        "text" => cmd_text(rest),
        "silk" => cmd_silk(rest),
        "gerbers" => cmd_gerbers(rest),
        "render-gerber" => cmd_render_gerber(rest),
        "score" => cmd_score(rest),
        "place" => cmd_place(rest),
        "autoplace" => cmd_autoplace(rest),
        "place-check" => cmd_place_check(rest),
        "outline" => cmd_outline(rest),
        "partition" => cmd_partition(rest),
        "merge" => cmd_merge(rest),
        "freeze" => cmd_freeze(rest),
        "conflicts" => cmd_conflicts(rest),
        "netclass" => cmd_netclass(rest),
        "rules" => cmd_rules(rest),
        "list" => cmd_list(rest),
        "footprint" => cmd_footprint(rest),
        "dump" => cmd_dump(rest),
        "zones" => cmd_zones(rest),
        "remove-via" | "unvia" => cmd_remove_via(rest),
        "remove-track" | "untrack" => cmd_remove_track(rest),
        "edit-vias" => cmd_edit_vias(rest),
        "clean" => cmd_clean(rest),
        // `pcbr help [<topic>] [--all] [--json]`, and the same via `--help`.
        // A bare `--help` is the INDEX; `--all` is the full manual. [R3-20]
        "-h" | "--help" | "help" => {
            let topic = rest.iter().find(|a| !a.starts_with('-'));
            let code = print_help(
                topic.map(|s| s.as_str()),
                rest.iter().any(|a| a == "--all"),
                rest.iter().any(|a| a == "--json"),
            );
            if code != 0 {
                std::process::exit(code);
            }
        }
        other => die_unknown_command(other),
    }
}

fn cmd_init(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["net", "sch", "fp-dir", "outline", "fab", "layers", "out"],
        &["json"],
    );
    init::init(
        args.get("net"),
        args.get("sch"),
        args.get("fp-dir"),
        args.get("outline"),
        args.get("fab"),
        args.get("layers"),
        args.req("out"),
        args.has("json"),
    );
}

fn cmd_relayer(rest: &[String]) {
    let args = Args::parse(rest, &["board", "layers", "out"], &["json"]);
    let layers = args
        .req("layers")
        .parse::<i32>()
        .unwrap_or_else(|_| die("--layers wants an integer (2, 4, 6, …)"));
    relayer::relayer(args.req("board"), layers, args.get("out"), args.has("json"));
}

fn cmd_netcheck(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net", "sch", "out"], &["json"]);
    let board = args.req("board");
    // Like `init`, accept a schematic and shell out to produce the .net first.
    let net_path: String = match (args.get("net"), args.get("sch")) {
        (Some(n), None) => n.to_string(),
        (None, Some(s)) => init::netlist_from_sch_path(s, args.get("out")),
        (Some(_), Some(_)) => die("netcheck: give exactly one of --net or --sch"),
        (None, None) => die("netcheck needs --net FILE.net or --sch FILE.kicad_sch"),
    };
    netcheck::netcheck(board, &net_path, args.has("json"));
}

/// Resolve `--net NAME|CODE` to a net code: numeric is taken as the code, a
/// name is looked up. Delegates to the one shared `NetIndex::resolve` (was a
/// verbatim duplicate of `zone::resolve_net`). [review A4]
fn resolve_net(board: &kicad_pcb::board::Board, spec: &str) -> i32 {
    netindex::NetIndex::build(board).resolve(spec)
}

/// Parse `x0,y0,x1,y1` (mm) — the rect used by both `--area` and `--region`.
/// Delegates to the one shared `geom::Rect::parse`. [review A1]
fn parse_area(s: &str) -> geom::Rect {
    geom::Rect::parse(s)
}

fn cmd_render(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "out", "layers", "net", "connection", "area"],
        &["ratsnest", "grid", "refs", "silk", "json", "no-sidecar"],
    );
    let out = args.req("out");
    // F1 — check for the PNG rasteriser before loading or writing anything.
    if out.ends_with(".png") {
        require_png_rasteriser(out);
    }
    let board = load(args.req("board"));
    // §10.2 — a PNG render normally drops an intermediate `.svg` sidecar (the
    // rasteriser reads it); `--no-sidecar` removes that clutter once the PNG is
    // written. (Harmless on a `.svg` render, which writes no sidecar.)
    let no_sidecar = args.has("no-sidecar");

    let mut opts = RenderOpts {
        ratsnest: args.has("ratsnest"),
        grid: args.has("grid"),
        refs: args.has("refs"),
        silk: args.has("silk"),
        ..Default::default()
    };
    if let Some(l) = args.get("layers") {
        opts.layers = l.split(',').map(|s| s.trim().to_string()).collect();
    }
    if let Some(n) = args.get("net") {
        opts.net = Some(resolve_net(&board, n));
    }
    if let Some(c) = args.get("connection") {
        opts.connection = Some(resolve_connection(&board, c));
    }
    if let Some(a) = args.get("area") {
        opts.area = Some(parse_area(a));
    }

    let svg = render_svg(&board, &opts);
    write_render_opts(&svg, out, no_sidecar);
}

/// `--connection R1.1-C2.2` → `((f,p),(f,p))` via `load::find_pad`.
fn resolve_connection(
    board: &kicad_pcb::board::Board,
    spec: &str,
) -> ((usize, usize), (usize, usize)) {
    let (a, b) = spec
        .split_once('-')
        .unwrap_or_else(|| die("--connection wants R1.1-C2.2"));
    let pad = |rp: &str| {
        let (refdes, pin) =
            split_ref_pin(rp).unwrap_or_else(|| die(&format!("bad ref.pin: {rp}")));
        // H3.1 — say so when the ref.pin matched several pads of that footprint.
        load::warn_if_ambiguous(board, "--connection", rp);
        find_pad(board, refdes, pin).unwrap_or_else(|| die(&format!("no pad {rp}")))
    };
    (pad(a), pad(b))
}

/// Write the rendered SVG: directly for `.svg`, or via `cairosvg` for `.png`
/// (writing a sibling `.svg` first — the SVG carries width/height so the
/// rasteriser sizes the image). `pub(crate)` so the routing commands can reuse
/// the same SVG→PNG path for the `--suggest` overlay. Keeps the sidecar (the
/// historic default).
pub(crate) fn write_render(svg: &str, out: &str) {
    write_render_opts(svg, out, false);
}

/// `write_render` with §10.2's sidecar opt-out: when `no_sidecar` and `out` is a
/// PNG, the intermediate `.svg` is deleted after rasterisation so only the
/// requested PNG remains.
fn write_render_opts(svg: &str, out: &str, no_sidecar: bool) {
    if out.ends_with(".svg") {
        std::fs::write(out, svg).unwrap_or_else(|e| die(&format!("write {out}: {e}")));
        println!("wrote {out}");
        return;
    }
    if out.ends_with(".png") {
        // F1 — refuse BEFORE writing the sidecar, so a missing rasteriser never
        // leaves a half-result behind. (Commands that commit work before
        // rendering call `require_png_rasteriser` at their start as well.)
        let raster = require_png_rasteriser(out);
        let svg_path = format!("{}.svg", out.trim_end_matches(".png"));
        std::fs::write(&svg_path, svg)
            .unwrap_or_else(|e| die(&format!("write {svg_path}: {e}")));
        rasterise(raster, &svg_path, out);
        if no_sidecar {
            // Remove the intermediate sidecar so only the PNG is left behind.
            let _ = std::fs::remove_file(&svg_path);
            println!("wrote {out}");
        } else {
            println!("wrote {out} (via {svg_path})");
        }
        return;
    }
    die("--out must end in .svg or .png");
}

/// The SVG→PNG rasteriser `pcbr` shells out to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Rasteriser {
    /// A `cairosvg` executable on `PATH`.
    CairosvgExe,
    /// No executable, but `python3` can find the `cairosvg` module.
    PythonModule,
}

/// Detect an SVG→PNG rasteriser WITHOUT running a render (notes.md F1). Checks
/// for a `cairosvg` executable on `PATH`, else asks `python3` whether the
/// `cairosvg` module is importable via `importlib.util.find_spec` — a ~13 ms
/// probe, vs ~330 ms for actually importing cairosvg. Memoised per process.
fn detect_png_rasteriser() -> Option<Rasteriser> {
    static FOUND: std::sync::OnceLock<Option<Rasteriser>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        if exe_on_path("cairosvg") {
            return Some(Rasteriser::CairosvgExe);
        }
        let probe = Command::new("python3")
            .args([
                "-c",
                "import importlib.util,sys; sys.exit(0 if importlib.util.find_spec('cairosvg') else 1)",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match probe {
            Ok(s) if s.success() => Some(Rasteriser::PythonModule),
            _ => None,
        }
    })
}

/// Is there an executable file called `name` in a `PATH` directory?
fn exe_on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        std::fs::metadata(dir.join(name))
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}

/// The PNG-output preflight (notes.md F1): return the rasteriser, or exit
/// non-zero — having written NOTHING — with an actionable message naming the
/// install command and the dependency-free `.svg` alternative. Every command
/// that can write a PNG (`render --out X.png`, `route --suggest --out X.png`)
/// calls this before it loads, mutates or writes anything.
pub(crate) fn require_png_rasteriser(out: &str) -> Rasteriser {
    detect_png_rasteriser().unwrap_or_else(|| {
        let svg = format!("{}.svg", out.trim_end_matches(".png"));
        die(&format!(
            "cannot write {out}: PNG output needs the cairosvg rasteriser and none was found \
             (no `cairosvg` executable on PATH, and `python3` cannot import the `cairosvg` \
             module). Install it with `apt-get install python3-cairosvg` (or \
             `pip install cairosvg`), or render to SVG instead, which has no dependencies: \
             `--out {svg}`. Nothing was written."
        ))
    })
}

/// Rasterise `svg`→`png` with the rasteriser the preflight found. The spec calls
/// `cairosvg` directly; in this environment it ships only as a Python module, so
/// the executable is used when present and `python3 -m cairosvg` otherwise (an
/// executable that fails still falls back to the module, as before).
fn rasterise(raster: Rasteriser, svg: &str, png: &str) {
    if let Rasteriser::CairosvgExe = raster {
        let direct = Command::new("cairosvg").arg(svg).arg("-o").arg(png).status();
        if matches!(direct, Ok(s) if s.success()) {
            return;
        }
    }
    let fallback = Command::new("python3")
        .arg("-m")
        .arg("cairosvg")
        .arg(svg)
        .arg("-o")
        .arg(png)
        .status();
    let hint = format!(
        "the SVG was written to {svg} (open that instead); reinstall the rasteriser with \
         `apt-get install python3-cairosvg`"
    );
    match fallback {
        Ok(s) if s.success() => {}
        Ok(s) => die(&format!("cairosvg exited with {s}; {hint}")),
        Err(e) => die(&format!("cairosvg not runnable: {e}; {hint}")),
    }
}

fn cmd_status(rest: &[String]) {
    let args = Args::parse(rest, &["board", "region", "fab"], &["json"]);
    let board_path = args.req("board");
    let board = load(board_path);
    let region = args.get("region").map(parse_area);
    // Net classes live in the sibling `.kicad_pro` (project-scoped); load it so
    // the rolled-up DRC error count honors per-class clearances.
    let project = netclass::load_sibling_project(board_path);
    metrics::status(&board, board_path, region, args.get("fab"), project.as_ref(), args.has("json"));
}

fn cmd_ratsnest(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net"], &["json"]);
    let board = load(args.req("board"));
    let net = args.get("net").map(|n| resolve_net(&board, n));
    metrics::ratsnest_json(&board, net, args.has("json"));
}

fn cmd_locate(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "ref", "at", "region", "grid", "net", "width", "layer", "limit"],
        &["json"],
    );
    let as_json = args.has("json");
    // [R3-06] --region: every copper item in a rectangle, or (--grid P) where a
    // via / a track of --width W may legally be centred.
    if let Some(r) = args.get("region") {
        let region = parse_area(r);
        let num = |k: &str| {
            args.get(k).map(|v| v.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --{k} number: {v}"))))
        };
        if let Some(pitch) = num("grid") {
            query::locate_grid(
                args.req("board"),
                region,
                &query::GridProbe {
                    pitch_mm: pitch,
                    net: args.get("net"),
                    track_width_mm: num("width"),
                    layer: args.get("layer"),
                },
                as_json,
            );
        } else {
            for k in ["net", "width", "layer"] {
                if args.get(k).is_some() {
                    die(&format!("locate --{k} goes with --region … --grid P"));
                }
            }
            let limit = args
                .get("limit")
                .map(|l| l.parse::<usize>().unwrap_or_else(|_| die("bad --limit number")));
            query::locate_region(args.req("board"), region, limit, as_json);
        }
        return;
    }
    for k in ["grid", "net", "width", "layer", "limit"] {
        if args.get(k).is_some() {
            die(&format!("locate --{k} goes with --region x0,y0,x1,y1"));
        }
    }
    let board = load(args.req("board"));
    if let Some(rp) = args.get("ref") {
        // §7.6 — a bare footprint ref (`U4`, no `.pin`) enumerates the
        // footprint's pads; `R.1` still locates the single pad. We treat a `.`
        // as a pad separator ONLY when the trailing token names a real pad, so a
        // refdes that happens to contain a dot still falls back to the whole
        // footprint.
        match split_ref_pin(rp) {
            Some((refdes, pin)) if find_pad(&board, refdes, pin).is_some() => {
                // H3.1 — name the alternatives when the ref.pin is ambiguous.
                load::warn_if_ambiguous(&board, "--ref", rp);
                metrics::locate_ref(&board, refdes, pin, as_json);
            }
            _ => metrics::locate_footprint(&board, rp, as_json),
        }
    } else if let Some(at) = args.get("at") {
        let (x, y) = at
            .split_once(',')
            .unwrap_or_else(|| die("--at wants x,y"));
        let x = x.trim().parse::<f64>().unwrap_or_else(|_| die("bad --at x"));
        let y = y.trim().parse::<f64>().unwrap_or_else(|_| die("bad --at y"));
        metrics::locate_at(&board, x, y, as_json);
    } else {
        die("locate needs --ref R.1, --at x,y or --region x0,y0,x1,y1");
    }
}

fn cmd_drc(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "region", "fab", "limit", "floor-width"],
        &["json", "quick", "floor"],
    );
    let board_path = args.req("board");
    let board = load(board_path);
    let region = args.get("region").map(parse_area);
    let limit = args.get("limit").map(|l| {
        l.parse::<usize>().unwrap_or_else(|_| die("bad --limit number"))
    });
    // `--floor-width W` implies `--floor`.
    let floor_width = args.get("floor-width").map(|w| {
        let w = w.parse::<f64>().unwrap_or_else(|_| die("bad --floor-width number (mm)"));
        if !w.is_finite() || w < 0.0 {
            die("--floor-width wants a track width >= 0 in mm");
        }
        route::mm_to_iu(w)
    });
    let floor = args.has("floor") || floor_width.is_some();
    // Per-net-class clearances bind from the sibling `.kicad_pro` (project-
    // scoped). With no sibling project this is the board-default DRC (today's
    // behavior); the output names which rules are in effect (§11.1).
    let project = netclass::load_sibling_project(board_path);
    // --quick runs only the original clearance/connectivity subset (skips the
    // Tier A dimensional/text checks) so dense routing loops can self-check fast.
    metrics::drc(
        &board,
        board_path,
        region,
        args.get("fab"),
        project.as_ref(),
        limit,
        args.has("json"),
        args.has("quick"),
        floor.then_some(floor_width),
    );
}

fn cmd_route(rest: &[String]) {
    let args = Args::parse(
        rest,
        &[
            "board", "from", "to", "layer", "width", "waypoints", "waypoint-leg", "via-at",
            "via2-at", "via-size", "via-drill", "out", "max-detour",
            // R6-02 / R6-03 — observability: a wall-clock limit and where the
            // per-attempt progress lines go.
            "timeout", "progress-file",
        ],
        &[
            "dry-run", "suggest", "json", "allow-conflicts", "parallel", "force-new", "no-retry",
            // R6-02 — `route` had no --progress at all; `autoroute` has had one
            // since R3-39 "so a slow pass can be told from a hung one".
            "progress",
        ],
    );
    // R6-03 — a progress FILE implies --progress (asking where the lines go and
    // then getting none would be a footgun), and is opened before any work so an
    // unwritable path fails fast.
    if let Some(f) = args.get("progress-file") {
        route::set_progress_file(f);
    }
    let board_path = args.req("board");
    let from = args.req("from");
    let to = args.req("to");
    let width = args
        .get("width")
        .map(|w| w.parse::<f64>().unwrap_or_else(|_| die("bad --width number")));
    let via_size_mm = args
        .get("via-size")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-size number (mm)")));
    let via_drill_mm = args
        .get("via-drill")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-drill number (mm)")));
    // §1.6 — honour ALL `--waypoints` flags (in order), not just the last: a
    // repeated flag concatenates into one `"x,y;x,y;…"` list, identical to the
    // combined single string.
    let waypoints = args.get_joined("waypoints", ";");
    route::route(route::RouteCmd {
        board_path,
        from_spec: from,
        to_spec: to,
        layer: args.get("layer"),
        width_mm: width,
        waypoints: waypoints.as_deref(),
        via_at: args.get("via-at"),
        via2_at: args.get("via2-at"),
        via_size_mm,
        via_drill_mm,
        dry_run: args.has("dry-run"),
        out: args.get("out"),
        as_json: args.has("json"),
        suggest: args.has("suggest"),
        waypoint_leg: args.get("waypoint-leg"),
        allow_conflicts: args.has("allow-conflicts"),
        // R3-11 / R3-14 / R3-16.
        max_detour: args.get("max-detour"),
        parallel: args.has("parallel") || args.has("force-new"),
        no_retry: args.has("no-retry"),
        // R6-02.
        progress: args.has("progress") || args.get("progress-file").is_some(),
        timeout_s: args.get("timeout").map(|t| {
            t.parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0)
                .unwrap_or_else(|| die("bad --timeout (want a positive number of SECONDS)"))
        }),
    });
}

fn cmd_autoroute(rest: &[String]) {
    let args = Args::parse(
        rest,
        &[
            "board", "max-len", "nets", "except", "layer", "width", "region", "out",
            "dip-layers", "rip-up", "max-detour", "order",
            // R3-13 / R3-02
            "alt-pairs", "first", "last",
            // R6-03 — where --progress lines go (default stderr).
            "progress-file",
            // Attempt-C finding 3.
            "timeout", "budget-per-connection",
        ],
        // R3-02 / R3-52 / R4-08 (--no-lock)
        &["json", "clean", "progress", "no-power-last", "summary", "no-lock", "rip-up-any"],
    );
    let seconds_arg = |name: &str| {
        args.get(name).map(|v| {
            v.parse::<f64>()
                .ok()
                .filter(|s| s.is_finite() && *s > 0.0)
                .map(std::time::Duration::from_secs_f64)
                .unwrap_or_else(|| die(&format!("bad --{name} (want a positive number of SECONDS)")))
        })
    };
    let deadline = seconds_arg("timeout").map(|d| std::time::Instant::now() + d);
    let conn_budget = seconds_arg("budget-per-connection");
    let max_len = args
        .get("max-len")
        .map(|m| m.parse::<f64>().unwrap_or_else(|_| die("bad --max-len number")));
    let width = args
        .get("width")
        .map(|w| w.parse::<f64>().unwrap_or_else(|_| die("bad --width number")));
    let region = args.get("region").map(parse_area);
    // R6-03 — where --progress lines go; opened before any work so an
    // unwritable path fails fast, and implies --progress.
    if let Some(f) = args.get("progress-file") {
        route::set_progress_file(f);
    }
    // H4 — the effort/quality policy. Defaults ON: a stuck connection is retried
    // as a via dip onto the two emptiest copper layers, and up to 3 blocking
    // connections may be ripped up and re-routed to free it.
    let usize_arg = |name: &str, default: usize| {
        args.get(name)
            .map(|v| v.parse::<usize>().unwrap_or_else(|_| die(&format!("bad --{name} number"))))
            .unwrap_or(default)
    };
    let policy = autoroute::Policy {
        clean: args.has("clean"),
        dip_layers: usize_arg("dip-layers", autoroute::DEFAULT_DIP_LAYERS),
        rip_up: usize_arg("rip-up", autoroute::DEFAULT_RIP_UP),
        // R4-01 — the budget DEFAULTS now (to the same number an unsteered
        // `route` uses); `--max-detour off` (also `none`/`0`) lifts it, exactly
        // as `route --max-detour off` does.
        max_detour: match args.get("max-detour") {
            Some("off") | Some("none") | Some("0") => None,
            Some(v) => {
                let r = v.parse::<f64>().unwrap_or_else(|_| {
                    die("bad --max-detour (want a RATIO >= 1.0, or 'off')")
                });
                if r < 1.0 {
                    die("--max-detour must be >= 1.0 (a ratio of routed length to straight-line distance)");
                }
                Some(r)
            }
            None => Some(autoroute::DEFAULT_MAX_DETOUR),
        },
        // R4-08 — the lock-as-you-go is the default; --no-lock turns it off.
        lock: !args.has("no-lock"),
        alt_pairs: usize_arg("alt-pairs", autoroute::DEFAULT_ALT_PAIRS),
        // R6-03 — --progress-file implies --progress.
        progress: args.has("progress") || args.get("progress-file").is_some(),
        deadline,
        conn_budget,
        rip_up_any: args.has("rip-up-any"),
    };
    let order = args.get("order").map(autoroute::Order::parse).unwrap_or(autoroute::Order::Short);
    // §9.1 — `--progress` is an opt-in observability flag: a backgrounded run's
    // stdout is otherwise empty until the end-of-run summary, so we announce the
    // pass has STARTED on stderr (which the harness flushes live) before the
    // batch runs. The per-connection result detail is in the final report's
    // `results` array. stderr keeps stdout/`--json` clean for the summary.
    if args.has("progress") || args.get("progress-file").is_some() {
        route::progress_banner(
            "autoroute: starting pass (progress) — one `progress k/N net NAME pair A-B STATUS` \
             line per connection follows, then the summary",
        );
    }
    autoroute::autoroute(autoroute::AutorouteCmd {
        board_path: args.req("board"),
        max_len,
        nets: args.get("nets"),
        except: args.get("except"),
        clean: args.has("clean"),
        layer: args.get("layer"),
        width_mm: width,
        region,
        out: args.get("out"),
        as_json: args.has("json"),
        policy,
        order,
        staging: autoroute::Staging {
            first: args.get("first"),
            last: args.get("last"),
            no_power_last: args.has("no-power-last"),
        },
        summary: args.has("summary"),
    });
}

fn cmd_route_net(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "net", "order", "width", "region", "out", "progress-file"],
        // R6-04 — `--no-lock`: `route-net` shares autoroute's lock-as-you-go
        // policy but had no way to turn it off (only a cross-reference in help).
        &["json", "summary", "progress", "no-lock"],
    );
    if let Some(f) = args.get("progress-file") {
        route::set_progress_file(f);
    }
    let width = args
        .get("width")
        .map(|w| w.parse::<f64>().unwrap_or_else(|_| die("bad --width number")));
    let region = args.get("region").map(parse_area);
    autoroute::route_net(
        args.req("board"),
        args.req("net"),
        args.get("order").unwrap_or("mst"),
        width,
        region,
        args.get("out"),
        args.has("json"),
        args.has("summary"),
        args.has("progress") || args.get("progress-file").is_some(),
        // R6-04 — lock-as-you-go is the default, exactly as in `autoroute`.
        !args.has("no-lock"),
    );
}

fn cmd_via(rest: &[String]) {
    // §8.7/§12 — `via --at X,Y --remove` removes the single via at that point
    // (the inverse of placement), so `--net` is optional in the remove path.
    let args = Args::parse(
        rest,
        &["board", "at", "net", "via-size", "via-drill", "fab"],
        &["json", "remove", "allow-conflicts"],
    );
    if args.has("remove") {
        route::remove_via(
            args.req("board"),
            args.req("at"),
            args.get("net"),
            args.has("json"),
        );
        return;
    }
    // §5.6 — reject an EXACT-duplicate drill: a free-standing second via at an
    // existing via's identical coordinate is an unmanufacturable co-located hole
    // the agents had to delete by hand. Refuse it loudly (exit 2) before
    // placement so the board never ends with two stray vias at the same point.
    //
    // EXCEPTION: a via landing ON a pad is a deliberate pad stitch (taking the
    // pad's net to the other layer), so duplicates there are NOT a stray-via
    // accident — we leave them to DRC's `holes_co_located` to flag. Only a
    // duplicate at a point with no pad is the §5.6 stray-duplicate to reject.
    let board_path = args.req("board");
    let at = args.req("at");
    if let Some((x, y)) = parse_xy(at) {
        let board = load(board_path);
        if via_at(&board, x, y) && !pad_at(&board, x, y) {
            die(&format!(
                "via: a via already exists at ({x:.3}, {y:.3}); refusing to place an \
                 exact-duplicate drill (use `via --at {x:.3},{y:.3} --remove` to clear it first)"
            ));
        }
    }
    let via_size_mm = args
        .get("via-size")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-size number (mm)")));
    let via_drill_mm = args
        .get("via-drill")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-drill number (mm)")));
    // R3-05 — the via's own design rules (keepouts, annular/diameter/drill
    // minimums) via the real DRC, and a warning for a cut in another net's pour.
    if let Some((x, y)) = parse_xy(at) {
        vias::via_placement_guard(&vias::ViaGuardCmd {
            board_path,
            x,
            y,
            net: args.req("net"),
            via_size_mm,
            via_drill_mm,
            fab: args.get("fab"),
            allow: args.has("allow-conflicts"),
            as_json: args.has("json"),
        });
    }
    route::place_via(
        board_path,
        at,
        args.req("net"),
        via_size_mm,
        via_drill_mm,
        args.has("allow-conflicts"),
        args.has("json"),
    );
}

/// Parse an `"x,y"` mm pair (the `--at` form), or `None` if malformed.
fn parse_xy(at: &str) -> Option<(f64, f64)> {
    let (a, b) = at.split_once(',')?;
    Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
}

/// Is there already a via at (near) the exact mm coordinate `(x, y)`? A tiny
/// tolerance (1 µm) absorbs the mm→IU round-trip so two `--at` placements at the
/// same printed coordinate collide even after rounding. Used for §5.6 dedup.
fn via_at(board: &kicad_pcb::board::Board, x: f64, y: f64) -> bool {
    use kicad_pcb::board::TrackItem;
    board.tracks.iter().any(|t| {
        let TrackItem::Via(v) = t else { return false };
        let c = v.track.start;
        (iu_mm(c.x) - x).abs() < 1e-3 && (iu_mm(c.y) - y).abs() < 1e-3
    })
}

/// Is a pad center at (near) the exact mm coordinate `(x, y)`? A via there is a
/// deliberate pad stitch, not a stray duplicate (§5.6 exception).
fn pad_at(board: &kicad_pcb::board::Board, x: f64, y: f64) -> bool {
    for (f, fp) in board.footprints.iter().enumerate() {
        for (p, _) in fp.pads.iter().enumerate() {
            let pos = load::pad_pos(board, f, p);
            if (iu_mm(pos.x) - x).abs() < 1e-3 && (iu_mm(pos.y) - y).abs() < 1e-3 {
                return true;
            }
        }
    }
    false
}

fn cmd_rip(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "net", "connection", "out"],
        &["json", "include-vias", "keep-orphans", "dry-run"],
    );
    let board_path = args.req("board");
    // Load ONCE and hand the loaded board to the rip routine so it does not parse
    // the file a second time. [review cmd_rip double-parse]
    let board = load(board_path);
    match (args.get("net"), args.get("connection")) {
        (Some(n), None) => {
            // `--keep-orphans` belongs to the `--connection` sweep; accepting it
            // silently on `--net` would be a no-op flag (the footgun this CLI
            // rejects everywhere else).
            if args.has("keep-orphans") {
                die(
                    "rip --keep-orphans applies to --connection only; --net removes the whole \
                     net's track copper and leaves no orphans to sweep",
                );
            }
            let idx = netindex::NetIndex::build(&board);
            let code = idx.resolve(n);
            // A numeric --net resolves to a code that may have no name; fall back
            // to the spec the user typed (the old behavior).
            let net_label = idx.code_to_name_or(code, n);
            route::rip(
                board,
                board_path,
                code,
                &net_label,
                args.has("include-vias"),
                args.has("dry-run"),
                args.get("out"),
                args.has("json"),
            );
        }
        (None, Some(c)) => {
            if args.has("include-vias") {
                die(
                    "rip --include-vias applies to --net only; --connection already removes \
                     the vias on that connection's path",
                );
            }
            // §8.3 — `--connection A-B` removes ONLY that connection's copper (the
            // A↔B leg), not the whole net. Parse the two ref.pins and hand them to
            // the from/to-path rip.
            let (a, b) = c
                .split_once('-')
                .unwrap_or_else(|| die("--connection wants R1.1-C2.2"));
            let (ar, ap) = split_ref_pin(a).unwrap_or_else(|| die(&format!("bad ref.pin: {a}")));
            let (br, bp) = split_ref_pin(b).unwrap_or_else(|| die(&format!("bad ref.pin: {b}")));
            // H3.1 — a ref.pin that matches several pads names which one it took.
            load::warn_if_ambiguous(&board, "--connection", a);
            load::warn_if_ambiguous(&board, "--connection", b);
            route::rip_connection(
                board,
                board_path,
                route::RefPin::new(ar, ap),
                route::RefPin::new(br, bp),
                args.has("keep-orphans"),
                args.has("dry-run"),
                args.get("out"),
                args.has("json"),
            );
        }
        _ => die("rip needs exactly one of --net or --connection"),
    }
}

fn cmd_undo(rest: &[String]) {
    // `undo` = restore the PARENT of the current tag (the result of the previous
    // write). `--count N` walks back N steps along the parent chain in one call
    // (multi-undo, kept for back-compat); default 1. Restoring past the oldest
    // reachable tag stops there.
    let args = Args::parse(rest, &["board", "count"], &["json"]);
    let board = args.req("board");
    let as_json = args.has("json");
    let count = args
        .get("count")
        .map(|c| c.parse::<usize>().unwrap_or_else(|_| die("--count wants a positive integer")))
        .unwrap_or(1);
    match state_tag::undo(board, count) {
        Some(m) => {
            if as_json {
                let doc = serde_json::json!({
                    "restored": board, "tag": m.tag, "parent": m.parent,
                });
                println!("{}", serde_json::to_string_pretty(&doc).unwrap());
            } else {
                println!("undo: restored {board} to {}", m.tag);
                println!("{}", state_tag::line(&m));
            }
        }
        None => {
            if as_json {
                println!("{}", serde_json::json!({ "restored": null, "reason": "nothing to undo" }));
            } else {
                eprintln!("undo: nothing to undo (already at the oldest tagged state)");
            }
            std::process::exit(1);
        }
    }
}

/// `pcbr restore <tag|checkpoint> --board B [--json]` — restore that state's
/// EXACT bytes (deterministic) and move HEAD there.
fn cmd_restore(rest: &[String]) {
    let (board, spec, as_json) = parse_positional(rest, "restore");
    let spec = spec.unwrap_or_else(|| die("restore needs a <tag> or checkpoint name"));
    let m = state_tag::restore(board, &spec);
    if as_json {
        let doc = serde_json::json!({
            "restored": board, "tag": m.tag, "parent": m.parent,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("restore: {board} -> {}", m.tag);
        println!("{}", state_tag::line(&m));
    }
}

/// `pcbr tags` / `pcbr history [--prune] --board B [--json]` — list newest-first.
fn cmd_history(rest: &[String]) {
    let args = Args::parse(rest, &["board"], &["json", "prune"]);
    state_tag::list(args.req("board"), args.has("json"), args.has("prune"));
}

/// `pcbr checkpoint <name> --board B [--json]` — pin the current tag as a
/// named milestone (restorable by that name; never evicted).
fn cmd_checkpoint(rest: &[String]) {
    let (board, name, as_json) = parse_positional(rest, "checkpoint");
    let name = name.unwrap_or_else(|| die("checkpoint needs a <name>"));
    let m = state_tag::checkpoint(board, &name);
    if as_json {
        let doc = serde_json::json!({
            "checkpoint": name, "tag": m.tag, "parent": m.parent,
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        println!("checkpoint: '{name}' pinned to {} (restore with `pcbr restore {name}`)", m.tag);
    }
}

/// Parse the `<positional> --board B [--json]` shape shared by `restore` /
/// `checkpoint` (the tag/name is a bare token, not a `--flag`). Tolerates either
/// order (`restore good --board B` or `--board B restore good`).
fn parse_positional<'a>(rest: &'a [String], cmd: &str) -> (&'a str, Option<String>, bool) {
    let mut board: Option<&str> = None;
    let mut positional: Option<String> = None;
    let mut as_json = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--board" => {
                board = Some(rest.get(i + 1).unwrap_or_else(|| die("--board needs a value")));
                i += 2;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            other if other.starts_with("--") => die(&format!("{cmd}: unknown flag {other}")),
            other => {
                if positional.is_some() {
                    die(&format!("{cmd}: unexpected extra argument '{other}'"));
                }
                positional = Some(other.to_string());
                i += 1;
            }
        }
    }
    let board = board.unwrap_or_else(|| die(&format!("{cmd}: missing required --board")));
    (board, positional, as_json)
}

fn cmd_fill(rest: &[String]) {
    // §9.2 — `--region x0,y0,x1,y1` scopes the re-pour to zones overlapping the
    // tile, so a local edit doesn't force a whole-board 2-zone re-pour.
    let args = Args::parse(rest, &["board", "out", "region"], &["json"]);
    let region = args.get("region").map(parse_area);
    fill::fill(args.req("board"), region, args.get("out"), args.has("json"));
}

/// `unfill` — drop the zones' filled_polygon copper (the inverse of `fill`),
/// optionally scoped by `--net`/`--layer`, keeping the zone outlines.
fn cmd_unfill(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net", "layer", "out"], &["json"]);
    fill::unfill(
        args.req("board"),
        args.get("net"),
        args.get("layer"),
        args.get("out"),
        args.has("json"),
    );
}

fn cmd_islands(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net", "layer"], &["json"]);
    islands::islands(
        args.req("board"),
        args.get("net"),
        args.get("layer"),
        args.has("json"),
    );
}

fn cmd_zone(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "net", "layer", "area", "points", "priority", "set-priority", "index", "out",
          "forbid", "name"],
        &["full-board", "remove", "json", "keepout"],
    );
    let area = args.get("area").map(parse_area);
    let priority = args.get("priority").map(|p| {
        p.trim()
            .parse::<u32>()
            .unwrap_or_else(|_| load::die(&format!("--priority wants a non-negative integer (got {p})")))
    });
    // H1.4 — the EDIT forms (delete a zone / re-prioritise an existing one) take
    // a selector instead of an outline, so they branch before the ADD path.
    let set_priority = args.get("set-priority").map(|p| {
        p.trim().parse::<u32>().unwrap_or_else(|_| {
            load::die(&format!("--set-priority wants a non-negative integer (got {p})"))
        })
    });
    if args.has("remove") || set_priority.is_some() {
        if args.has("remove") && set_priority.is_some() {
            load::die("zone: --remove and --set-priority contradict each other; pick one");
        }
        let index = args.get("index").map(|i| {
            i.trim()
                .parse::<usize>()
                .unwrap_or_else(|_| load::die(&format!("--index wants a zone index (got {i})")))
        });
        zone::zone_edit(zone::ZoneEdit {
            board_path: args.req("board"),
            index,
            net_spec: args.get("net"),
            layer_name: args.get("layer"),
            remove: args.has("remove"),
            set_priority,
            out: args.get("out"),
            as_json: args.has("json"),
        });
        return;
    }
    // [R4-05] --keepout creates a RULE AREA instead of a pour: no net, no fill,
    // and the DRC/router/filler keep the forbidden classes out of it. There was
    // no way to make one from the CLI at all, so a module's antenna keep-out
    // went unenforced and a later `autoroute` routed straight through it.
    if args.has("keepout") {
        if args.get("net").is_some() {
            load::die(
                "zone --keepout: a rule area carries NO net (KiCad writes net 0 for one) — \
                 drop --net. What it forbids is --forbid tracks,vias,pads,copperpour,footprints.",
            );
        }
        if args.get("priority").is_some() {
            load::die("zone --keepout: a rule area is never filled, so --priority means nothing");
        }
        zone::zone_keepout(zone::ZoneKeepout {
            board_path: args.req("board"),
            layer_spec: args.req("layer"),
            full_board: args.has("full-board"),
            area,
            points: args.get("points"),
            forbid: args.get("forbid"),
            name: args.get("name"),
            out: args.get("out"),
            as_json: args.has("json"),
        });
        return;
    }
    for k in ["forbid", "name"] {
        if args.get(k).is_some() {
            load::die(&format!("zone --{k} goes with --keepout (it describes a RULE AREA, not a pour)"));
        }
    }
    if args.get("net").is_none() {
        load::die(
            "zone: --net NAME is required — a zone with a net is a COPPER POUR. For a KEEPOUT / \
             rule area (no net, never filled, copper of the forbidden classes kept out) use \
             `zone --keepout --layer L[,L..]|all (--full-board|--area x0,y0,x1,y1|--points ...) \
             [--forbid tracks,vias,pads,copperpour,footprints]`.",
        );
    }
    zone::zone(zone::ZoneAdd {
        board_path: args.req("board"),
        net_spec: args.req("net"),
        layer_name: args.req("layer"),
        full_board: args.has("full-board"),
        area,
        points: args.get("points"),
        priority,
        out: args.get("out"),
        as_json: args.has("json"),
    });
}

/// `text` — move / rotate / hide a footprint's reference or value text, the
/// missing remedy for silk overlaps. [H1.5]
fn cmd_text(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "ref", "field", "at", "offset", "rot", "out"],
        &["hide", "show", "json", "dry-run"],
    );
    let rot = args
        .get("rot")
        .map(|r| r.parse::<f64>().unwrap_or_else(|_| die("bad --rot number (degrees)")));
    text_edit::text(text_edit::TextCmd {
        board_path: args.req("board"),
        refs: args.req("ref"),
        field: args.get("field"),
        at: args.get("at"),
        offset: args.get("offset"),
        rot,
        hide: args.has("hide"),
        show: args.has("show"),
        dry_run: args.has("dry-run"),
        out: args.get("out"),
        as_json: args.has("json"),
    });
}

/// `silk` — the missing remedy for a footprint's own silkscreen GRAPHICS
/// (`silk_edge_clearance` on an edge connector's body outline). [R3-17]
fn cmd_silk(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "ref", "index", "offset", "to-layer", "out"],
        &["delete", "hide", "show", "json", "dry-run"],
    );
    text_edit::silk(text_edit::SilkCmd {
        board_path: args.req("board"),
        refs: args.req("ref"),
        index: args.get("index"),
        offset: args.get("offset"),
        to_layer: args.get("to-layer"),
        delete: args.has("delete"),
        hide: args.has("hide"),
        show: args.has("show"),
        dry_run: args.has("dry-run"),
        out: args.get("out"),
        as_json: args.has("json"),
    });
}

fn cmd_set_zone_connect(rest: &[String]) {
    let args = Args::parse(rest, &["board", "ref", "mode", "net", "out"], &["json", "dry-run"]);
    pad_edit::set_zone_connect(pad_edit::SetZoneConnect {
        board_path: args.req("board"),
        ref_spec: args.req("ref"),
        mode: args.req("mode"),
        net_spec: args.get("net"),
        out: args.get("out"),
        dry_run: args.has("dry-run"),
        as_json: args.has("json"),
    });
}

fn cmd_gerbers(rest: &[String]) {
    let args = Args::parse(rest, &["board", "out"], &["drill", "json"]);
    fab::gerbers(
        args.req("board"),
        args.req("out"),
        args.has("drill"),
        args.has("json"),
    );
}

fn cmd_render_gerber(rest: &[String]) {
    let args = Args::parse(rest, &["dir", "out", "layers"], &["json", "all"]);
    fab::render_gerber(
        args.req("dir"),
        args.req("out"),
        args.get("layers"),
        args.has("all"),
        args.has("json"),
    );
}

fn cmd_score(rest: &[String]) {
    let args = Args::parse(rest, &["board", "fab"], &["json"]);
    score::score(args.req("board"), args.get("fab"), args.has("json"));
}

fn cmd_place(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "ref", "at", "rot", "from", "side", "out"],
        &["lock", "rip-copper", "keep-copper", "json"],
    );
    let rot = args
        .get("rot")
        .map(|r| r.parse::<f64>().unwrap_or_else(|_| die("bad --rot number")));
    place::place(
        args.req("board"),
        args.get("ref"),
        args.get("at"),
        rot,
        args.get("from"),
        args.get("side"),
        args.has("lock"),
        args.has("rip-copper"),
        args.has("keep-copper"),
        args.get("out"),
        args.has("json"),
    );
}

fn cmd_autoplace(rest: &[String]) {
    let args = Args::parse(rest, &["board", "strategy", "seed", "out"], &["json"]);
    let seed = args
        .get("seed")
        .map(|s| s.parse::<u64>().unwrap_or_else(|_| die("bad --seed number")));
    place::autoplace(
        args.req("board"),
        args.get("strategy").unwrap_or("grid"),
        seed,
        args.get("out"),
        args.has("json"),
    );
}

/// [R3-12, R3-44] `outline` — resize the board / record board-edge decisions.
fn cmd_outline(rest: &[String]) {
    let args = Args::parse(
        rest,
        &[
            "board", "size", "origin", "rect", "margin", "allow-offboard", "reason",
            "clear-offboard", "out",
        ],
        &["fit", "dry-run", "json"],
    );
    let margin = args.get("margin").map(|m| {
        m.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --margin: {m} (want mm)")))
    });
    outline::outline(
        args.req("board"),
        &outline::OutlineOpts {
            size: args.get("size"),
            origin: args.get("origin"),
            rect: args.get("rect"),
            fit: args.has("fit"),
            margin,
            allow_offboard: args.get("allow-offboard"),
            reason: args.get("reason"),
            clear_offboard: args.get("clear-offboard"),
            dry_run: args.has("dry-run"),
            out: args.get("out"),
            json: args.has("json"),
        },
    );
}

fn cmd_place_check(rest: &[String]) {
    let args = Args::parse(
        rest,
        &[
            "board",
            "allow-overhang",
            "allow-offboard",
            "except",
            // [R4-03] Score a CANDIDATE placement without writing the board.
            "from",
            "ref",
            "at",
            "rot",
        ],
        &["json"],
    );
    // [H2.5] A deliberate board-edge overhang can be accepted, by amount or by
    // ref, so the placement loop can actually drive `offboard` to 0.
    let opts = place::PlaceCheckOpts {
        allow_overhang_mm: args
            .get("allow-overhang")
            .map(|s| {
                s.parse::<f64>()
                    .unwrap_or_else(|_| die(&format!("bad --allow-overhang: {s} (want mm)")))
            })
            .unwrap_or(0.0),
        allow_offboard: args
            .get("allow-offboard")
            .map(|s| {
                s.split(',')
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        // [R3-10] Nets to leave out of `crossings_signal` / `worst_edges`.
        except_nets: args
            .get("except")
            .map(|s| {
                s.split(',')
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        // [R4-03] `--from CAND.json` / `--ref R --at X,Y [--rot DEG]`: apply
        // these moves to an IN-MEMORY copy and score that, writing nothing.
        from: args.get("from").map(str::to_string),
        cand_ref: args.get("ref").map(str::to_string),
        cand_at: args.get("at").map(str::to_string),
        cand_rot: args
            .get("rot")
            .map(|s| s.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --rot: {s}")))),
    };
    // [R3-44] Parts DECLARED deliberate edge parts (`outline --allow-offboard`,
    // stored in the board) are accepted exactly like the --allow-offboard flag.
    let mut opts = opts;
    for r in outline::declared_offboard(&load(args.req("board"))).into_keys() {
        if !opts.allow_offboard.contains(&r) {
            opts.allow_offboard.push(r);
        }
    }
    place::place_check(args.req("board"), &opts, args.has("json"));
}

fn cmd_partition(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "grid", "spine-nets", "out"],
        &["by-cluster", "json"],
    );
    partition::partition(
        args.req("board"),
        args.get("grid"),
        args.has("by-cluster"),
        args.get("spine-nets"),
        args.get("out"),
        args.has("json"),
    );
}

fn cmd_merge(rest: &[String]) {
    let args = Args::parse(rest, &["base", "add", "nets", "out"], &["json"]);
    merge::merge(
        args.req("base"),
        args.req("add"),
        args.get("nets"),
        args.get("out"),
        args.has("json"),
    );
}

fn cmd_freeze(rest: &[String]) {
    // §3.4 — accept `--net` (singular) like route/via/rip, in addition to the
    // existing `--nets` (plural). Either flag feeds the same comma-separated
    // net-name selector.
    let args = Args::parse(rest, &["board", "nets", "net", "region", "out"], &["json", "thaw"]);
    let region = args.get("region").map(parse_area);
    let nets = args.get("nets").or_else(|| args.get("net"));
    freeze::freeze(
        args.req("board"),
        nets,
        region,
        args.has("thaw"),
        args.get("out"),
        args.has("json"),
    );
}

fn cmd_conflicts(rest: &[String]) {
    let args = Args::parse(rest, &["board", "limit"], &["json"]);
    let limit = args.get("limit").map(|l| {
        l.parse::<usize>().unwrap_or_else(|_| die("bad --limit number"))
    });
    conflicts::conflicts(args.req("board"), limit, args.has("json"));
}

fn cmd_netclass(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "class", "width", "clearance", "via-size", "via-drill", "nets"],
        &["json"],
    );
    let mm = |key: &str| {
        args.get(key)
            .map(|v| v.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --{key} number"))))
    };
    netclass::netclass(
        args.req("board"),
        args.req("class"),
        mm("width"),
        mm("clearance"),
        mm("via-size"),
        mm("via-drill"),
        args.get("nets"),
        args.has("json"),
    );
}

/// notes.md E6 — `rules` shows the board's effective DRC minimums, or with
/// `--fab PROFILE` persists the profile's minimums into the sibling `.kicad_pro`.
fn cmd_rules(rest: &[String]) {
    let args = Args::parse(rest, &["board", "fab"], &["json"]);
    fab_profiles::rules_cmd(args.req("board"), args.get("fab"), args.has("json"));
}

/// §7.8 — `list` enumerates the board's refs and nets (discovery).
fn cmd_list(rest: &[String]) {
    let args = Args::parse(rest, &["board"], &["json"]);
    query::list(args.req("board"), args.has("json"));
}

/// [R3-01] `footprint --lib-id LIB:NAME [--rot DEG]` — a LIBRARY footprint's pad
/// geometry, before it is on any board. The one question `locate` could not
/// answer, which every agent answered by grepping `.kicad_mod` files.
fn cmd_footprint(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["lib-id", "fp-dir", "rot", "board", "ref", "at", "side", "graphics"],
        &["json"],
    );
    // `--board B --ref R` is a convenience: look the lib-id up on a board you
    // already have, so an agent that knows the refdes need not go and find the
    // library name first.
    let lib_id: String = match (args.get("lib-id"), args.get("ref")) {
        (Some(id), _) => id.to_string(),
        (None, Some(r)) => {
            let board = load(args.req("board"));
            board
                .footprints
                .iter()
                .find(|fp| fp.reference() == r)
                .map(|fp| fp.fpid.format())
                .unwrap_or_else(|| die(&format!("no footprint '{r}' on that board")))
        }
        (None, None) => die(
            "footprint needs --lib-id LIB:NAME (e.g. --lib-id Resistor_SMD:R_0603_1608Metric), \
             or --board B --ref R to look one up on a board",
        ),
    };
    let rot = args.get("rot").map(|s| {
        s.parse::<f64>()
            .unwrap_or_else(|_| die(&format!("bad --rot: {s} (want degrees)")))
    });
    // [R4-03] `--at X,Y` turns every coordinate into ABSOLUTE board mm for that
    // hypothetical placement — the hand arithmetic four of six round-4 agents
    // did for dozens of pads each.
    footprint_query::footprint_info(&footprint_query::FootprintQuery {
        lib_id: &lib_id,
        fp_dir: args.get("fp-dir"),
        rot,
        at: args.get("at"),
        side: args.get("side"),
        graphics: args.get("graphics"),
        as_json: args.has("json"),
    });
}

/// §12 — `dump --net N` enumerates a net's laid segment/arc/via geometry.
fn cmd_dump(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net"], &["json"]);
    query::dump(args.req("board"), args.req("net"), args.has("json"));
}

/// §12 — `zones` enumerates the board's zones / filled pours.
fn cmd_zones(rest: &[String]) {
    let args = Args::parse(rest, &["board", "net"], &["json"]);
    // [R5] `--net` was registered and never read: `zones --net GND` returned
    // every zone on the board. It filters now — see `query::zones`.
    query::zones(args.req("board"), args.get("net"), args.has("json"));
}

/// §8.7/§12 — `remove-via`/`unvia` remove the single via nearest a coordinate.
fn cmd_remove_via(rest: &[String]) {
    let args = Args::parse(rest, &["board", "at", "net"], &["json"]);
    route::remove_via(
        args.req("board"),
        args.req("at"),
        args.get("net"),
        args.has("json"),
    );
}

/// `remove-track` — delete ONE track/arc segment by point (+ optional layer /
/// net), the `remove-via` precedent applied to the other half of the copper.
/// [H1.3]
fn cmd_remove_track(rest: &[String]) {
    let args = Args::parse(rest, &["board", "at", "layer", "net"], &["json", "dry-run", "force"]);
    route::remove_track(
        args.req("board"),
        args.req("at"),
        args.get("layer"),
        args.get("net"),
        args.has("dry-run"),
        args.has("force"),
        args.has("json"),
    );
}

/// `edit-vias` — the Global-Edit-Tracks-&-Vias port (via half): batch-resize the
/// filtered vias to net-class or a specified size. The KiCad-faithful remediation
/// for existing sub-fab copper (replaces the blind `sed`).
fn cmd_edit_vias(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "via-size", "via-drill", "net", "layer", "fab", "out"],
        &["to-netclass", "undersized", "json"],
    );
    let via_size_mm = args
        .get("via-size")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-size number (mm)")));
    let via_drill_mm = args
        .get("via-drill")
        .map(|v| v.parse::<f64>().unwrap_or_else(|_| die("bad --via-drill number (mm)")));
    vias::edit_vias(vias::EditViasCmd {
        board_path: args.req("board"),
        to_netclass: args.has("to-netclass"),
        via_size_mm,
        via_drill_mm,
        net: args.get("net"),
        layer: args.get("layer"),
        undersized: args.has("undersized"),
        fab: args.get("fab"),
        out: args.get("out"),
        as_json: args.has("json"),
    });
}

/// R3-08 — `clean --dangling`: sweep the copper the DRC reports as dangling.
fn cmd_clean(rest: &[String]) {
    let args = Args::parse(
        rest,
        &["board", "net", "out"],
        &["dangling", "pad-stubs", "dry-run", "json"],
    );
    clean::clean(clean::CleanCmd {
        board_path: args.req("board"),
        dangling: args.has("dangling"),
        pad_stubs: args.has("pad-stubs"),
        net: args.get("net"),
        dry_run: args.has("dry-run"),
        out: args.get("out"),
        as_json: args.has("json"),
    });
}
