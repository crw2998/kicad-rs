//! Project model for `pcbui serve` — the schematic half of the follow viewer
//! plus the lookups the presenter commands navigate by.
//!
//! `pcbui serve` accepts a `.kicad_pro`, a project directory, a root
//! `.kicad_sch` or a `.kicad_pcb`; [`resolve`] turns any of those into a
//! [`Project`] (root schematic and/or board, both optional but not both
//! absent). The schematic is followed the same way the board is — whole-file,
//! parse-gated — except that a schematic is *many* files (one per sub-sheet),
//! so the watcher stats every file of the loaded hierarchy and reloads the
//! whole thing on any change ([`load_schematic`]).
//!
//! Each sheet is rendered to SVG **server-side** by the same `kicad-sch-plot`
//! pipeline `kicad-cli-rs sch export svg` uses (drawing sheet on, KiCad
//! background colour), so the browser only has to pan/zoom an `<img>`. The
//! SVG user unit is the millimetre with the origin at the page's top-left
//! (`SvgPlotter::set_viewport` at offset 0, scale 1, Y down), so a schematic
//! IU position maps to SVG space as `iu / IU_PER_MM` — which is how symbol
//! bounding boxes and changed-item flashes are expressed to the browser.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use kicad_plot::types::PlotFormat;
use kicad_sch::sch_screen::SchItem;
use kicad_sch_conn::sch_sheet_path::SheetList;
use kicad_sch_conn::schematic::Schematic;
use kicad_sch_plot::{SchPlotOpts, SchPlotter};

/// Schematic internal units per millimetre (`schIUScale.IU_PER_MM`).
const IU_PER_MM: f64 = 10_000.0;

// ---------------------------------------------------------------------------
// Project resolution
// ---------------------------------------------------------------------------

/// The files one `pcbui serve` session follows.
#[derive(Debug, Clone)]
pub struct Project {
    /// Display name (the `.kicad_pro` stem, else the file stem).
    pub name: String,
    pub schematic: Option<PathBuf>,
    pub board: Option<PathBuf>,
}

/// Resolve the `serve` argument into a project. Siblings are found by stem:
/// `x.kicad_pro` → `x.kicad_sch` + `x.kicad_pcb`; `x.kicad_sch` also picks up
/// `x.kicad_pcb` and vice versa; a directory must hold exactly one `.kicad_pro`
/// (or, failing that, exactly one root `.kicad_sch` / `.kicad_pcb`).
pub fn resolve(arg: &Path) -> Result<Project, String> {
    let arg = arg.canonicalize().map_err(|e| format!("{}: {e}", arg.display()))?;
    if arg.is_dir() {
        return resolve_dir(&arg);
    }
    let stem = arg
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("{}: no file name", arg.display()))?
        .to_string();
    let dir = arg.parent().unwrap_or(Path::new(".")).to_path_buf();
    let sibling = |ext: &str| {
        let p = dir.join(format!("{stem}.{ext}"));
        p.is_file().then_some(p)
    };
    let (schematic, board) = match arg.extension().and_then(|e| e.to_str()) {
        Some("kicad_pro") => (sibling("kicad_sch"), sibling("kicad_pcb")),
        Some("kicad_sch") => (Some(arg.clone()), sibling("kicad_pcb")),
        Some("kicad_pcb") => (sibling("kicad_sch"), Some(arg.clone())),
        _ => {
            return Err(format!(
                "{}: expected a .kicad_pro, .kicad_sch, .kicad_pcb or a project directory",
                arg.display()
            ))
        }
    };
    if schematic.is_none() && board.is_none() {
        return Err(format!("{}: no {stem}.kicad_sch or {stem}.kicad_pcb beside it", arg.display()));
    }
    Ok(Project { name: stem, schematic, board })
}

fn resolve_dir(dir: &Path) -> Result<Project, String> {
    let mut by_ext: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            by_ext.entry(ext.to_string()).or_default().push(p);
        }
    }
    let one = |ext: &str| -> Option<PathBuf> {
        match by_ext.get(ext).map(Vec::as_slice) {
            Some([p]) => Some(p.clone()),
            _ => None,
        }
    };
    if let Some(pro) = one("kicad_pro") {
        return resolve(&pro);
    }
    if by_ext.get("kicad_pro").is_some_and(|v| v.len() > 1) {
        return Err(format!("{}: several .kicad_pro files — name one", dir.display()));
    }
    // No project file: a single board, else a single schematic.
    if let Some(p) = one("kicad_pcb").or_else(|| one("kicad_sch")) {
        return resolve(&p);
    }
    Err(format!("{}: no .kicad_pro (and no single .kicad_pcb/.kicad_sch) to serve", dir.display()))
}

// ---------------------------------------------------------------------------
// Schematic snapshot
// ---------------------------------------------------------------------------

/// A symbol placed on one sheet instance, for `focus <REF>`.
#[derive(Debug, Clone)]
pub struct SymbolRef {
    pub reference: String,
    pub value: String,
    /// Body+pins bounding box in SVG mm `(x0, y0, x1, y1)`.
    pub bbox: (f64, f64, f64, f64),
}

/// One page of the hierarchy (a sheet *instance*: a sub-sheet used twice is
/// two pages, each with its own references).
#[derive(Debug, Clone)]
pub struct SheetView {
    /// Page number as KiCad shows it (may be any string).
    pub page: String,
    /// Sheet name (`"Root"` for the root sheet).
    pub name: String,
    /// Human-readable hierarchical path, e.g. `/power/`.
    pub path: String,
    /// Stable id: the sheet instance's KIID path (`/uuid/uuid…`).
    pub key: String,
    /// The `.kicad_sch` file behind this page, relative to the root's dir.
    pub file: String,
    /// Nesting depth (root = 0) for the tree.
    pub depth: usize,
    pub svg: std::sync::Arc<Vec<u8>>,
    pub sha: String,
    pub symbols: Vec<SymbolRef>,
    /// item uuid → (content hash, anchor in SVG mm) for the changed-item diff.
    pub items: HashMap<String, (u64, f64, f64)>,
}

/// A fully rendered schematic hierarchy.
#[derive(Debug, Clone)]
pub struct SchSnapshot {
    pub sheets: Vec<SheetView>,
    /// Every `.kicad_sch` file the hierarchy loaded (the watch set).
    pub files: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// Load + render the whole hierarchy under `root`. A torn write anywhere in
/// the hierarchy fails the load, which is the watcher's parse gate.
pub fn load_schematic(root: &Path) -> Result<SchSnapshot, String> {
    let sch = Schematic::load(root).map_err(|e| format!("schematic load failed: {e}"))?;
    let root_dir = root.parent().unwrap_or(Path::new(".")).to_path_buf();

    let mut list = SheetList::build(&sch);
    list.sort_by_page_numbers(&sch, true);

    let mut files: Vec<PathBuf> = sch.screens.iter().map(|s| s.abs_path.clone()).collect();
    files.sort();
    files.dedup();

    let mut sheets = Vec::with_capacity(list.paths.len());
    for path in &list.paths {
        let Some(screen_idx) = path.last_screen() else { continue };
        let screen = &sch.screens[screen_idx];
        let kiid_path = path.kiid_path();
        let name = match path.nodes.last() {
            Some(n) if !n.is_root() => sch.sheet_shown_name(n),
            _ => "Root".to_string(),
        };
        let file = screen
            .abs_path
            .strip_prefix(&root_dir)
            .unwrap_or(&screen.abs_path)
            .display()
            .to_string();

        let mut symbols = Vec::new();
        for entry in &screen.symbols {
            let reference = sch.symbol_ref(screen_idx, entry, path, false);
            if reference.starts_with('#') {
                continue; // power symbols / flags aren't navigable parts
            }
            let SchItem::Symbol(sym) = &screen.file.items[entry.item_idx] else { continue };
            let bbox = symbol_bbox(sym, &kiid_path);
            symbols.push(SymbolRef { reference, value: sch.symbol_value(screen_idx, entry, path), bbox });
        }

        let items = screen
            .file
            .items
            .iter()
            .filter_map(|it| item_fingerprint(it, &kiid_path))
            .collect();

        sheets.push(SheetView {
            page: path.page_number(&sch),
            name,
            path: path.path_human_readable(&sch, false, false),
            key: kiid_path.as_string(),
            file,
            depth: path.nodes.len().saturating_sub(1),
            svg: Default::default(),
            sha: String::new(),
            symbols,
            items,
        });
    }

    // Render. The plotter builds the same page-sorted list internally and
    // emits one SVG per page in that order.
    let mut plotter = SchPlotter::new(sch);
    let outputs = plotter
        .plot(PlotFormat::Svg, &SchPlotOpts::default())
        .map_err(|e| format!("schematic plot failed: {e}"))?;
    if outputs.len() != sheets.len() {
        return Err(format!(
            "schematic plot produced {} pages for {} sheets",
            outputs.len(),
            sheets.len()
        ));
    }
    for (sheet, out) in sheets.iter_mut().zip(outputs) {
        sheet.sha = crate::serve::sha1_hex(&without_plot_date(&out.bytes));
        sheet.svg = std::sync::Arc::new(out.bytes);
    }

    Ok(SchSnapshot { sheets, files, warnings: plotter.warnings().to_vec() })
}

/// The SVG minus its `<title>SVG Image created as  date …</title>` line: the
/// plot timestamp changes on every render, and the sha is the page's content
/// identity (an unchanged page must not look edited after a reload).
fn without_plot_date(svg: &[u8]) -> Vec<u8> {
    const MARK: &[u8] = b"<title>SVG Image created as";
    let Some(i) = svg.windows(MARK.len()).position(|w| w == MARK) else { return svg.to_vec() };
    let end = svg[i..].iter().position(|&b| b == b'\n').map_or(svg.len(), |j| i + j);
    [&svg[..i], &svg[end..]].concat()
}

fn mm(v: i32) -> f64 {
    v as f64 / IU_PER_MM
}

fn symbol_bbox(sym: &kicad_sch::sch_symbol::SchSymbol, path: &kicad_core::kiid::KiidPath) -> (f64, f64, f64, f64) {
    let unit = sym.instance(path).map(|i| i.unit).unwrap_or(sym.common.unit);
    let bb = sym.lib_symbol.as_deref().and_then(|part| {
        kicad_sch_plot::symbol::body_bounding_box(
            part,
            unit,
            sym.common.body_style,
            &sym.symbol.transform,
            sym.pos,
            true,
        )
    });
    match bb {
        Some((x0, y0, x1, y1)) => (mm(x0), mm(y0), mm(x1), mm(y1)),
        None => {
            let (x, y) = (mm(sym.pos.x), mm(sym.pos.y));
            (x - 2.54, y - 2.54, x + 2.54, y + 2.54)
        }
    }
}

/// `(uuid, (content hash, anchor x mm, anchor y mm))` for the items worth
/// flashing when they change (a hash of the item's full state).
fn item_fingerprint(item: &SchItem, path: &kicad_core::kiid::KiidPath) -> Option<(String, (u64, f64, f64))> {
    let (uuid, x, y) = match item {
        SchItem::Symbol(s) => {
            let (x0, y0, x1, y1) = symbol_bbox(s, path);
            (&s.common.uuid, (x0 + x1) / 2.0, (y0 + y1) / 2.0)
        }
        SchItem::Line(l) => (
            &l.common.uuid,
            mm(l.start.x) / 2.0 + mm(l.end.x) / 2.0,
            mm(l.start.y) / 2.0 + mm(l.end.y) / 2.0,
        ),
        SchItem::Junction(j) => (&j.common.uuid, mm(j.pos.x), mm(j.pos.y)),
        SchItem::NoConnect(n) => (&n.common.uuid, mm(n.pos.x), mm(n.pos.y)),
        SchItem::BusEntry(b) => (&b.common.uuid, mm(b.pos.x), mm(b.pos.y)),
        SchItem::Sheet(s) => (
            &s.common.uuid,
            mm(s.pos.x) + mm(s.size.x) / 2.0,
            mm(s.pos.y) + mm(s.size.y) / 2.0,
        ),
        SchItem::Text(t) => (&t.common.uuid, mm(t.text.pos.x), mm(t.text.pos.y)),
        SchItem::Label(l) => label_anchor(&l.label)?,
        SchItem::GlobalLabel(l) => label_anchor(&l.label)?,
        SchItem::HierLabel(l) => label_anchor(&l.label)?,
        SchItem::DirectiveLabel(l) => label_anchor(&l.label)?,
        SchItem::Shape(s) => (&s.common.uuid, mm(s.shape.start.x), mm(s.shape.start.y)),
        SchItem::TextBox(t) => (&t.shape.common.uuid, mm(t.shape.shape.start.x), mm(t.shape.shape.start.y)),
        _ => return None,
    };
    let text = format!("{item:?}");
    let mut h = DefaultHasher::new();
    strip_kiids(&text).hash(&mut h);
    Some((format!("{uuid:?}"), (h.finish(), x, y)))
}

/// Blank every `Kiid(…)` in a `Debug` dump: nested ids (pins, fields, lib
/// drawings) can be runtime-minted per load, and the item's own id is already
/// the diff key — so ids never make an item look "modified".
fn strip_kiids(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("Kiid(") {
        out.push_str(&rest[..i + 5]);
        rest = &rest[i + 5..];
        match rest.find(')') {
            Some(j) => rest = &rest[j..],
            None => break,
        }
    }
    out.push_str(rest);
    out
}

fn label_anchor(l: &kicad_sch::sch_label::SchLabelBase) -> Option<(&kicad_core::kiid::Kiid, f64, f64)> {
    Some((&l.text.common.uuid, mm(l.text.text.pos.x), mm(l.text.text.pos.y)))
}

/// Per-sheet changed items between two snapshots, as the `changed` object the
/// browser flashes: `{added|modified|removed: [{x, y}]}` in SVG mm. Sheets are
/// matched by KIID path; a sheet absent from `prev` reports nothing (it's new
/// — the tree marks it instead).
pub fn diff_sheet(prev: Option<&SheetView>, cur: &SheetView) -> serde_json::Value {
    let Some(prev) = prev else { return serde_json::Value::Null };
    let pt = |x: f64, y: f64| serde_json::json!({"x": x, "y": y});
    let (mut added, mut modified, mut removed) = (vec![], vec![], vec![]);
    for (k, &(h, x, y)) in &cur.items {
        match prev.items.get(k) {
            None => added.push(pt(x, y)),
            Some(&(ph, _, _)) if ph != h => modified.push(pt(x, y)),
            _ => {}
        }
    }
    for (k, &(_, x, y)) in &prev.items {
        if !cur.items.contains_key(k) {
            removed.push(pt(x, y));
        }
    }
    serde_json::json!({"added": added, "modified": modified, "removed": removed})
}

// ---------------------------------------------------------------------------
// Board lookups
// ---------------------------------------------------------------------------

/// A footprint's position on the board (world IU = nm), for `focus <REF>`.
pub fn board_footprint(bytes: &[u8], name: &str, reference: &str) -> Option<(f64, f64)> {
    let board = kicad_pcb::load_board_bytes(bytes, name).ok()?;
    board
        .footprints
        .iter()
        .find(|f| f.reference().eq_ignore_ascii_case(reference))
        .map(|f| (f.pos.x as f64, f.pos.y as f64))
}

/// All footprint references on the board (for `status` / completion).
pub fn board_references(bytes: &[u8], name: &str) -> Vec<String> {
    match kicad_pcb::load_board_bytes(bytes, name) {
        Ok(b) => b.footprints.iter().map(|f| f.reference().to_string()).collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kiids_are_blanked() {
        assert_eq!(strip_kiids("a Kiid(1234-5) b Kiid(x) c"), "a Kiid() b Kiid() c");
        assert_eq!(strip_kiids("no ids"), "no ids");
    }

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn resolves_pro_sch_and_board_siblings() {
        let pro = repo().join("tools/pcbr/tests/fixtures/smoke555.kicad_pro");
        if !pro.is_file() {
            return;
        }
        let p = resolve(&pro).unwrap();
        assert_eq!(p.name, "smoke555");
        assert!(p.board.is_some());
    }

    #[test]
    fn hierarchical_schematic_renders_every_page() {
        let root = repo().join("scratch/hier_demo/hier.kicad_sch");
        if !root.is_file() {
            return;
        }
        let snap = load_schematic(&root).unwrap();
        assert!(snap.sheets.len() >= 2, "root + at least one sub-sheet");
        assert_eq!(snap.sheets[0].depth, 0);
        assert!(snap.sheets.iter().skip(1).all(|s| s.depth >= 1));
        for s in &snap.sheets {
            assert!(s.svg.starts_with(b"<?xml"), "page {} is an SVG", s.page);
        }
        assert!(snap.files.len() >= 2, "watch set covers the sub-sheet file");
        // Unchanged reload → empty diff.
        let again = load_schematic(&root).unwrap();
        for (a, b) in snap.sheets.iter().zip(&again.sheets) {
            assert_eq!(a.sha, b.sha, "page {} re-renders identically (modulo plot date)", a.page);
            let d = diff_sheet(Some(a), b);
            assert!(d["added"].as_array().unwrap().is_empty(), "page {}: {d}", a.page);
            assert!(d["modified"].as_array().unwrap().is_empty(), "page {}: {d}", a.page);
        }
    }
}
