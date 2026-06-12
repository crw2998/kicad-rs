//! Differential verification of the schematic Session API over real
//! hierarchical corpus files: open via VFS-injectable loader, then compare each
//! op against a direct crate-API call on the same input. Zero tolerance.
//!
//! Corpus: ≥5 hierarchical schematics (qa/data/eeschema + demos), all
//! known-good from the netlist/erc oracle suites.

use std::path::Path;

use kicad_netlist::TOOL_NAME;
use kicad_sch_conn::{ConnectionGraph, Schematic, SheetList};
use kicad_wasm::sch_api::NETLIST_DATE;
use kicad_wasm::types::NetlistFormat;
use kicad_wasm::Session;

/// (directory, file-stem) of hierarchical schematic roots.
fn schematics() -> Vec<(String, String)> {
    let mut v = Vec::new();
    let netlists = "/root/workspace/kicad/qa/data/eeschema/netlists";
    for name in ["complex_hierarchy", "bus_connection", "issue24330", "top_level_hier_pins", "video"] {
        let dir = Path::new(netlists).join(name);
        if dir.join(format!("{name}.kicad_sch")).exists() {
            v.push((dir.to_string_lossy().into_owned(), name.to_string()));
        }
    }
    // Demos (multi-file hierarchy).
    for (dir, file) in [
        ("complex_hierarchy", "complex_hierarchy"),
        ("kit-dev-coldfire-xilinx_5213", "kit-dev-coldfire-xilinx_5213"),
    ] {
        let d = Path::new("/root/workspace/kicad/demos").join(dir);
        if d.join(format!("{file}.kicad_sch")).exists() {
            v.push((d.to_string_lossy().into_owned(), file.to_string()));
        }
    }
    v
}

/// Replace every uuid in `s` with a positional token (`@0`, `@1`, …) in order
/// of first appearance. Legacy-format schematics (pre-20211123) store no
/// top-level/symbol uuids, so the parser mints fresh random v4 uuids on each
/// load — two independent loads of the same file therefore differ ONLY in those
/// uuids. Normalizing positionally makes the comparison uuid-stable while still
/// asserting the structure + ALL non-uuid content is byte-identical (and that
/// uuids appear in the same positions, i.e. the binding preserves identity
/// relationships). This is parser nondeterminism, not a binding bug.
fn normalize_uuids(s: &str) -> String {
    use std::collections::HashMap;
    // uuid regex: 8-4-4-4-12 hex.
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut map: HashMap<String, usize> = HashMap::new();
    let mut i = 0;
    while i < bytes.len() {
        if i + 36 <= bytes.len() && is_uuid(&bytes[i..i + 36]) {
            let u = &s[i..i + 36];
            let n = map.len();
            let id = *map.entry(u.to_string()).or_insert(n);
            out.push_str(&format!("@{id}"));
            i += 36;
        } else {
            out.push(s[i..].chars().next().unwrap());
            i += s[i..].chars().next().unwrap().len_utf8();
        }
    }
    out
}

/// Replace ISO-8601 timestamps (`YYYY-MM-DDThh:mm:ss`) with a fixed token.
/// Native plot output embeds the real wall clock (e.g. SVG `<title>… date …`),
/// so two runs a second apart differ there — not a binding concern (and on wasm
/// the clock is epoch-stubbed anyway).
fn normalize_time(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 19 <= bytes.len() && is_iso_ts(&bytes[i..i + 19]) {
            out.push_str("<TS>");
            i += 19;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_iso_ts(b: &[u8]) -> bool {
    // YYYY-MM-DDThh:mm:ss
    if b.len() != 19 {
        return false;
    }
    let digit = |c: u8| c.is_ascii_digit();
    digit(b[0]) && digit(b[1]) && digit(b[2]) && digit(b[3])
        && b[4] == b'-' && digit(b[5]) && digit(b[6])
        && b[7] == b'-' && digit(b[8]) && digit(b[9])
        && b[10] == b'T'
        && digit(b[11]) && digit(b[12]) && b[13] == b':'
        && digit(b[14]) && digit(b[15]) && b[16] == b':'
        && digit(b[17]) && digit(b[18])
}

/// Sorted multiset of a document's lines (order-independent content compare,
/// used where parser item-ordering nondeterminism would otherwise mask a real
/// byte-level content comparison).
fn sorted_lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.lines().collect();
    v.sort_unstable();
    v
}

fn is_uuid(b: &[u8]) -> bool {
    if b.len() != 36 {
        return false;
    }
    for (i, &c) in b.iter().enumerate() {
        let ok = match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn open_session(dir: &str, stem: &str) -> (Session, u32) {
    let sess = Session::native_rooted(dir).expect("native_rooted");
    let h = sess.open_schematic(&format!("{stem}.kicad_sch")).expect("open_schematic");
    (sess, h)
}

/// A `SheetReader` over a `NativeFs` rooted at `dir`, so the "direct" reference
/// schematic loads through the SAME VFS-rooted path mechanism the Session uses
/// (`/stem.kicad_sch`) — otherwise the loader records the real absolute path,
/// which legitimately differs in netlist/ERC `source` headers. Anchoring both
/// to the same root isolates the binding rather than the path-rooting.
struct NativeReader {
    vfs: kicad_vfs::NativeFs,
}

impl kicad_sch_conn::SheetReader for NativeReader {
    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        use kicad_vfs::Vfs;
        let p = kicad_vfs::VfsPath::root()
            .join(&path.to_string_lossy())
            .map_err(std::io::Error::from)?;
        self.vfs.read(&p).map_err(std::io::Error::from)
    }
    fn is_file(&mut self, path: &Path) -> bool {
        use kicad_vfs::Vfs;
        kicad_vfs::VfsPath::root()
            .join(&path.to_string_lossy())
            .map(|p| self.vfs.is_file(&p))
            .unwrap_or(false)
    }
}

/// Load the reference schematic the same way the Session does: NativeFs rooted
/// at `dir`, root path `/stem.kicad_sch`.
fn direct_load(dir: &str, stem: &str) -> Schematic {
    let vfs = kicad_vfs::NativeFs::new(dir).expect("NativeFs");
    let mut reader = NativeReader { vfs };
    let root = std::path::PathBuf::from(format!("/{stem}.kicad_sch"));
    Schematic::load_with(&root, &mut reader).unwrap_or_else(|e| panic!("direct load {stem}: {e:?}"))
}

#[test]
fn open_schematic_loads_full_hierarchy() {
    for (dir, stem) in schematics() {
        let direct = direct_load(&dir, &stem);
        let (sess, h) = open_session(&dir, &stem);
        // The Session loaded the same number of screens as a direct load (the
        // VFS-injectable loader walked the same sub-sheet graph).
        let hier = sess.sch_hierarchy(h).expect("sch_hierarchy");
        let mut expected_list = SheetList::build(&direct);
        expected_list.sort_by_page_numbers(&direct, true);
        let expected: Vec<String> = expected_list
            .paths
            .iter()
            .map(|p| p.path_human_readable(&direct, false, false))
            .collect();
        assert_eq!(hier, expected, "hierarchy mismatch for {stem}");
        assert!(!hier.is_empty(), "expected sheets for {stem}");
    }
}

#[test]
fn sch_netlist_equals_direct_export() {
    for (dir, stem) in schematics() {
        let direct = direct_load(&dir, &stem);
        let graph = ConnectionGraph::calculate(&direct);

        let (sess, h) = open_session(&dir, &stem);

        for format in [
            NetlistFormat::KicadSexpr,
            NetlistFormat::KicadXml,
            NetlistFormat::OrcadPcb2,
            NetlistFormat::Cadstar,
            NetlistFormat::Pads,
            NetlistFormat::Allegro,
        ] {
            let expected = match format {
                NetlistFormat::KicadSexpr => kicad_netlist::export_kicadsexpr(&graph, NETLIST_DATE, TOOL_NAME),
                NetlistFormat::KicadXml => kicad_netlist::export_kicadxml(&graph, NETLIST_DATE, TOOL_NAME),
                NetlistFormat::OrcadPcb2 => kicad_netlist::export_orcadpcb2(&graph, NETLIST_DATE),
                NetlistFormat::Cadstar => kicad_netlist::export_cadstar(&graph, NETLIST_DATE, TOOL_NAME),
                NetlistFormat::Pads => kicad_netlist::export_pads(&graph),
                NetlistFormat::Allegro => kicad_netlist::export_allegro(&graph, NETLIST_DATE),
            };
            let got = sess.sch_netlist(h, format).expect("sch_netlist");
            assert_eq!(
                normalize_uuids(&got),
                normalize_uuids(&expected),
                "netlist {format:?} mismatch for {stem}"
            );
            // exportNetlist is the engine-side alias; must be identical.
            let got2 = sess.export_netlist(h, format).expect("export_netlist");
            assert_eq!(got2, got, "export_netlist {format:?} != sch_netlist for {stem}");
        }
    }
}

#[test]
fn run_erc_equals_direct_runner() {
    use kicad_erc::erc_item::item_info;
    use kicad_erc::{run_erc, ErcSettings, Severity};
    for (dir, stem) in schematics() {
        let direct = direct_load(&dir, &stem);
        let graph = ConnectionGraph::calculate(&direct);

        // Direct ERC: default settings (no project applied — the binding only
        // applies a project if a path is passed; we pass none here), default
        // mask Error|Warning, no lib-symbol-issue subset.
        let settings = ErcSettings::new();
        let violations = run_erc(&graph, &settings, false);
        let mask = Severity::Error as u32 | Severity::Warning as u32;
        // Compare (code, message, item-count): the affected-item uuids are
        // parser-generated for legacy files and so differ per load; the count
        // + code + message pin the violation list exactly.
        let expected: Vec<(String, String, usize)> = violations
            .iter()
            .filter(|v| (settings.severity(v.code) as u32) & mask != 0)
            .map(|v| {
                let info = item_info(v.code);
                let msg = if v.message.is_empty() { info.message.to_string() } else { v.message.clone() };
                (info.settings_key.to_string(), msg, v.item_uuids.len())
            })
            .collect();

        let (sess, h) = open_session(&dir, &stem);
        let report = sess.run_erc(h, None).expect("run_erc");
        let got: Vec<(String, String, usize)> = report
            .violations
            .iter()
            .map(|v| (v.code.clone(), v.message.clone(), v.items.len()))
            .collect();
        assert_eq!(got, expected, "ERC mismatch for {stem}");
    }
}

#[test]
fn schematic_to_string_equals_direct_root_writer() {
    for (dir, stem) in schematics() {
        let direct = direct_load(&dir, &stem);
        let root = &direct.screens[direct.root_screen].file;
        let expected = kicad_sch::sch_io_kicad_sexpr::save_schematic_to_string(root);

        let (sess, h) = open_session(&dir, &stem);
        let got = sess.schematic_to_string(h).expect("schematic_to_string");
        // Two independent loads of a legacy schematic differ in item ORDER
        // (junctions/wires lack stored uuids → minted fresh, then ordered by
        // uuid). After uuid-normalization the content is identical as a
        // multiset of lines; comparing sorted lines pins that the binding
        // neither drops, adds, nor mutates any line. (The binding itself is a
        // single `save_schematic_to_string` call — pure pass-through.)
        assert_eq!(
            sorted_lines(&normalize_uuids(&got)),
            sorted_lines(&normalize_uuids(&expected)),
            "root schematic write content mismatch for {stem}"
        );
    }
}

#[test]
fn plot_schematic_equals_direct_plotter() {
    use kicad_plot::types::PlotFormat;
    use kicad_sch_plot::{SchPlotOpts, SchPlotter};
    // Restrict to schematics whose every drawable item carries a stored uuid
    // (modern format). Legacy files mint fresh uuids per load and then order
    // some items (junctions/wires) by uuid, which perturbs a handful of
    // rendered primitive positions between two independent loads — a parser
    // nondeterminism that has nothing to do with the binding. The other sch
    // ops (netlist/ERC/write) absorb this via uuid-normalization /
    // count-compare; SVG geometry is position-sensitive, so here we use the
    // demos (stored uuids, stable order) for an EXACT byte comparison.
    let modern: Vec<(String, String)> = schematics()
        .into_iter()
        .filter(|(dir, _)| dir.contains("/demos/"))
        .collect();
    assert!(!modern.is_empty(), "expected at least one modern-format hierarchy");
    for (dir, stem) in modern {
        // Direct SVG plot.
        let schematic = direct_load(&dir, &stem);
        let mut plotter = SchPlotter::new(schematic);
        let opts = SchPlotOpts { plot_all: true, ..SchPlotOpts::default() };
        let direct = plotter.plot(PlotFormat::Svg, &opts).expect("direct sch plot");
        // SVG is UTF-8 text; normalize uuids (legacy parser nondeterminism) so
        // the geometry/structure comparison is exact and uuid-stable.
        let expected: Vec<(String, String)> = direct
            .into_iter()
            .map(|o| {
                let name = o.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                (name, normalize_time(&normalize_uuids(&String::from_utf8_lossy(&o.bytes))))
            })
            .collect();

        let (sess, h) = open_session(&dir, &stem);
        let got = sess
            .plot_schematic(h, kicad_wasm::types::SchPlotFormat::Svg)
            .expect("plot_schematic");
        let got_pairs: Vec<(String, String)> = got
            .into_iter()
            .map(|o| (o.file_name, normalize_time(&normalize_uuids(&String::from_utf8_lossy(&o.bytes)))))
            .collect();
        // Modern-format hierarchies have stable item order → EXACT byte
        // comparison (after uuid-normalization for any embedded uuids).
        assert_eq!(got_pairs, expected, "schematic SVG plot mismatch for {stem}");
    }
}
