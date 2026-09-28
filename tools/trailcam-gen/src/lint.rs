//! `Builder::lint()` — the geometry checks that were previously done by
//! rasterising the sheet and looking at it.
//!
//! Two generator agents reported "≈25 render-look cycles this round", and one
//! later pass "took three render cycles to find value text under wires and a
//! GND symbol landing on a +3V3 symbol". Every one of those is a geometric
//! predicate over data the `Builder` already has.
//!
//! One of them is a **correctness trap rather than an ergonomic one**: a
//! `+3V3_CLK` power symbol whose arrow tip landed exactly on a *different
//! net's* wire row. The netlist was right — they are genuinely separate nets —
//! but the drawing says they are joined, so a human reviewing the schematic
//! reads it wrong. Nothing but a render revealed it.
//! [`LintKind::SymbolGraphicOnForeignWire`] is that check, and
//! `tests/lint.rs::a_power_symbol_glyph_touching_a_foreign_net_is_reported`
//! is the fixture, with the netlist asserted separately to show the two nets
//! really are distinct.
//!
//! Findings are **structured** so a generator's own test can assert on them
//! (`report.count(LintKind::TextOverWire) == 0`) instead of scraping prose, and
//! the output is **bounded** — an author who has just mis-scaled a whole page
//! wants the first few hits, not ten thousand.
//!
//! Scope and honesty about it:
//!   * `lint()` covers ONE screen. In a hierarchy, call it on each
//!     `sheet_body()` builder as well;
//!   * text extents come from the real stroke font
//!     ([`crate::builder::text_extents_iu`]), so the width is exact, but the
//!     anchor handling is `EDA_TEXT::GetTextBox` *simplified* — justification
//!     and rendered angle are honoured, the italic shear and multi-line layout
//!     are not;
//!   * the net partition used by [`LintKind::SymbolGraphicOnForeignWire`] and
//!     [`LintKind::WireThroughSymbolBody`] is a local, deliberately
//!     **over**-connecting geometric union-find (see [`NetSets`]) — over- rather
//!     than under-connecting, because a missed report costs a render and a
//!     false one costs trust.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use kicad_eda::eda_shape::ShapeT;
use kicad_eda::{GrTextHAlign, GrTextVAlign};
use kicad_math::vector2d::Vector2I;
use kicad_sch::{FieldT, LibSymbol, LibSymbolDrawing, SchItem, SchSymbol, SchematicFile};

use crate::builder::{
    body_bbox, collinear_overlap_len, fmt_mm, label_points, point_on_segment,
    sheet_pin_points, symbol_pin_points, text_extents_iu, wire_segments, Builder, DEFAULT_TEXT_MM,
};

/// At most this many findings of any one kind; the rest are counted in
/// [`LintReport::suppressed`].
pub const MAX_PER_KIND: usize = 20;
/// At most this many findings in total.
pub const MAX_TOTAL: usize = 100;

/// What a [`Finding`] is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintKind {
    /// A wire end that touches nothing: no other wire, pin, junction, label,
    /// sheet pin or no-connect flag.
    ///
    /// The mistake that produces it is putting a label part-way along a stub
    /// instead of at its end, which is exactly what KiCad's ERC then reports as
    /// `unconnected_wire_endpoint` (`kicad-erc`'s
    /// `ERCE_UNCONNECTED_WIRE_ENDPOINT`). Catching it here saves the write /
    /// ERC round trip.
    UnconnectedWireEnd,
    /// A visible text's bounding box crosses a wire — "value text under wires".
    TextOverWire,
    /// A visible text's bounding box crosses another symbol's body.
    TextOverSymbol,
    /// **The trap.** A symbol's drawn graphic touches a wire that is not on
    /// that symbol's net, so the sheet reads as connected where it is not.
    SymbolGraphicOnForeignWire,
    /// A wire passes through a symbol's body box without connecting to any of
    /// its pins.
    WireThroughSymbolBody,
    /// Two symbol bodies overlap — "a GND symbol landing on a +3V3 symbol".
    SymbolBodiesOverlap,
    /// Two collinear wires share more than a point of their span: a duplicated
    /// or unsplit trunk. [`Builder::cleanup_now`] warns about the same thing.
    OverlappingCollinearWires,
    /// Two pieces of drawn **text** overprint each other — two labels on
    /// adjacent 2.54 mm rows, a field landing on a label, a note under a
    /// designator. Unreadable, and never deliberate.
    ///
    /// This is the check that makes R7-05's stagger advice testable: a local
    /// label's text is drawn beside its connection point
    /// (`SCH_LABEL_BASE::GetSchematicTextOffset`), so a column of them on a pin
    /// pitch collides unless the author measures with
    /// [`crate::builder::text_width_mm`] and spreads them along the run.
    TextOverText,
}

impl LintKind {
    /// A stable short name, for messages and for a test that wants to match on
    /// text.
    pub fn as_str(self) -> &'static str {
        match self {
            LintKind::UnconnectedWireEnd => "unconnected_wire_end",
            LintKind::TextOverWire => "text_over_wire",
            LintKind::TextOverSymbol => "text_over_symbol",
            LintKind::SymbolGraphicOnForeignWire => "symbol_graphic_on_foreign_wire",
            LintKind::WireThroughSymbolBody => "wire_through_symbol_body",
            LintKind::SymbolBodiesOverlap => "symbol_bodies_overlap",
            LintKind::OverlappingCollinearWires => "overlapping_collinear_wires",
            LintKind::TextOverText => "text_over_text",
        }
    }

    /// Every kind, for iterating a report.
    pub fn all() -> [LintKind; 8] {
        [
            LintKind::UnconnectedWireEnd,
            LintKind::TextOverWire,
            LintKind::TextOverSymbol,
            LintKind::SymbolGraphicOnForeignWire,
            LintKind::WireThroughSymbolBody,
            LintKind::SymbolBodiesOverlap,
            LintKind::OverlappingCollinearWires,
            LintKind::TextOverText,
        ]
    }
}

/// One lint hit: what kind, **where to look**, and what the two things are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: LintKind,
    /// A point on the sheet, in IU — the place to put the cursor.
    pub at: Vector2I,
    /// The thing at fault, e.g. `"R1.Value"` or `"#PWR03 +3V3_CLK"`.
    pub subject: String,
    /// The thing it collides with, e.g. `"wire (100.00, 50.00) → (120.00, 50.00)"`.
    pub other: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {}: {} vs {}",
            self.kind.as_str(),
            fmt_mm(self.at),
            self.subject,
            self.other
        )
    }
}

/// The result of [`Builder::lint`]: a bounded, deterministically ordered list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LintReport {
    pub findings: Vec<Finding>,
    /// How many further findings the [`MAX_PER_KIND`] / [`MAX_TOTAL`] caps
    /// dropped. Non-zero means "there is more of this".
    pub suppressed: usize,
}

impl LintReport {
    pub fn is_empty(&self) -> bool {
        self.findings.is_empty()
    }

    /// Every finding of one kind.
    pub fn of_kind(&self, kind: LintKind) -> Vec<&Finding> {
        self.findings.iter().filter(|f| f.kind == kind).collect()
    }

    /// How many findings of one kind (after the caps).
    pub fn count(&self, kind: LintKind) -> usize {
        self.findings.iter().filter(|f| f.kind == kind).count()
    }

    /// Which kinds fired at all — the one-line summary a generator can assert.
    pub fn kinds(&self) -> BTreeSet<LintKind> {
        self.findings.iter().map(|f| f.kind).collect()
    }

    /// Panic with the whole report unless it is clean. For a generator that
    /// wants the sheet to be lint-free as a build step.
    pub fn assert_clean(&self) {
        assert!(self.is_empty(), "schematic lint found problems:\n{self}");
    }
}

impl fmt::Display for LintReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.findings.is_empty() {
            return write!(f, "lint: clean");
        }
        for finding in &self.findings {
            writeln!(f, "  {finding}")?;
        }
        if self.suppressed > 0 {
            writeln!(f, "  … and {} more (output bounded)", self.suppressed)?;
        }
        Ok(())
    }
}

/// An axis-aligned box in sheet IU.
#[derive(Clone, Copy, Debug)]
struct Box2 {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Box2 {
    fn from_tuple((x0, y0, x1, y1): (i32, i32, i32, i32)) -> Box2 {
        Box2 { x0, y0, x1, y1 }
    }

    fn overlaps(&self, o: &Box2) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    fn center(&self) -> Vector2I {
        Vector2I::new((self.x0 + self.x1) / 2, (self.y0 + self.y1) / 2)
    }
}

/// One placed symbol, pre-digested.
struct PlacedSym {
    refdes: String,
    value: String,
    /// Sheet-frame body-graphics-only box (`None` for a graphic-less symbol).
    body: Option<Box2>,
    /// Every drawn graphic as a sheet-frame polyline.
    graphics: Vec<Vec<Vector2I>>,
    pins: Vec<(String, Vector2I)>,
    is_power: bool,
}

impl PlacedSym {
    fn label(&self) -> String {
        if self.value.is_empty() {
            self.refdes.clone()
        } else {
            format!("{} {}", self.refdes, self.value)
        }
    }
}

/// A **deliberately over-connecting** geometric net partition.
///
/// It exists only to answer "are these two things obviously on the same net?"
/// for the collision lints, and it errs towards *yes*: a missed report costs an
/// author one render, whereas a false report on a correct sheet costs trust in
/// the whole lint. It is NOT a netlist — use `kicad-sch-conn` for that (which
/// is what `tests/lint.rs` does to prove the trap fixture's two nets really are
/// separate).
///
/// Nodes, all in one union-find: every wire, every `(symbol, pin)`, and one per
/// label name. Merged when
///   * two wires share an endpoint, or one wire's endpoint lies anywhere on
///     another (no junction required — that is the over-connecting part, and it
///     matches what [`Builder::cleanup_now`] will do at write time);
///   * a pin point lies anywhere on a wire, or on another pin point;
///   * a label sits on a wire or a pin (labels of the same name share a node);
///   * a power symbol's pin joins the node named after its rail, which is how a
///     `+3V3` glyph belongs to the `+3V3` net without a wire.
struct NetSets {
    parent: Vec<usize>,
    wire: Vec<usize>,
    pin: HashMap<(usize, String), usize>,
}

impl NetSets {
    fn find(&mut self, mut a: usize) -> usize {
        while self.parent[a] != a {
            let g = self.parent[self.parent[a]];
            self.parent[a] = g;
            a = g;
        }
        a
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

impl Builder {
    /// **Lint this screen's geometry** — the render-and-look pass, as data.
    ///
    /// See the [module docs][crate::lint] for the categories, the bounds and
    /// the honest limits. Cheap enough to call after every block:
    ///
    /// ```ignore
    /// let report = b.lint();
    /// assert_eq!(report.count(LintKind::SymbolGraphicOnForeignWire), 0, "{report}");
    /// ```
    pub fn lint(&self) -> LintReport {
        // A `(sheet …)` item is not in `file.items` until `finish()`/`save()`
        // folds it in, so its pins have to be handed over separately or every
        // wire running into a child sheet reads as dangling.
        lint_file_with(&self.file, &self.pending_sheet_pins())
    }
}

/// [`Builder::lint`] over a bare `SchematicFile` — useful for a sheet that was
/// already finished, or for a file read back from disk.
pub fn lint_file(file: &SchematicFile) -> LintReport {
    lint_file_with(file, &[])
}

/// [`lint_file`] plus connection points that are not in `file.items` yet — see
/// [`Builder::pending_sheet_pins`].
pub fn lint_file_with(file: &SchematicFile, extra_pins: &[Vector2I]) -> LintReport {
    let syms = placed_symbols(file);
    let wires = wire_segments(file);
    let nets = build_nets(file, &syms, &wires);

    let mut nets = nets;
    let mut out = Collector::default();
    check_unconnected_wire_ends(file, &syms, &wires, extra_pins, &mut out);
    check_symbols_vs_wires(&syms, &wires, &mut nets, &mut out);
    check_text(file, &syms, &wires, &mut out);
    check_symbol_bodies(&syms, &mut out);
    check_collinear_overlaps(&wires, &mut out);
    out.finish()
}

// ---------------------------------------------------------------------------
// Collecting, with the output bound
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Collector {
    findings: Vec<Finding>,
    per_kind: HashMap<LintKind, usize>,
    suppressed: usize,
}

impl Collector {
    fn push(&mut self, kind: LintKind, at: Vector2I, subject: String, other: String) {
        let n = self.per_kind.entry(kind).or_insert(0);
        *n += 1;
        if *n > MAX_PER_KIND || self.findings.len() >= MAX_TOTAL {
            self.suppressed += 1;
            return;
        }
        self.findings.push(Finding { kind, at, subject, other });
    }

    fn finish(mut self) -> LintReport {
        // Deterministic order: by kind, then by position, then by text — so a
        // test can index into it and a diff of two runs is meaningful.
        self.findings.sort_by(|a, b| {
            (a.kind, a.at.x, a.at.y, &a.subject, &a.other)
                .cmp(&(b.kind, b.at.x, b.at.y, &b.subject, &b.other))
        });
        LintReport { findings: self.findings, suppressed: self.suppressed }
    }
}

// ---------------------------------------------------------------------------
// Digesting the screen
// ---------------------------------------------------------------------------

fn placed_symbols(file: &SchematicFile) -> Vec<PlacedSym> {
    file.items
        .iter()
        .filter_map(|it| match it {
            SchItem::Symbol(s) => Some(digest_symbol(s)),
            _ => None,
        })
        .collect()
}

fn digest_symbol(s: &SchSymbol) -> PlacedSym {
    let refdes = s
        .field(FieldT::Reference)
        .map(|f| f.text.text.clone())
        .unwrap_or_default();
    let value = s
        .field(FieldT::Value)
        .map(|f| f.text.text.clone())
        .unwrap_or_default();
    let (body, graphics, is_power) = match s.lib_symbol.as_deref() {
        Some(ls) => (
            body_bbox(ls, s.symbol.transform).map(|b| offset_box(Box2::from_tuple(b), s.pos)),
            graphic_polylines(ls)
                .into_iter()
                .map(|line| {
                    line.into_iter()
                        .map(|p| {
                            let t = s.symbol.transform.transform_coordinate(p);
                            Vector2I::new(s.pos.x + t.x, s.pos.y + t.y)
                        })
                        .collect()
                })
                .collect(),
            ls.is_power(),
        ),
        None => (None, Vec::new(), false),
    };
    PlacedSym { refdes, value, body, graphics, pins: symbol_pin_points(s), is_power }
}

fn offset_box(b: Box2, p: Vector2I) -> Box2 {
    Box2 { x0: b.x0 + p.x, y0: b.y0 + p.y, x1: b.x1 + p.x, y1: b.y1 + p.y }
}

/// Every body graphic of a library symbol as a polyline in the LOCAL frame.
/// Rectangles become their four edges, circles a 16-gon, arcs their
/// start/mid/end chord — enough for "does this touch a wire?".
fn graphic_polylines(ls: &LibSymbol) -> Vec<Vec<Vector2I>> {
    let mut out = Vec::new();
    for d in &ls.drawings {
        let LibSymbolDrawing::Shape(sh) = d else { continue };
        match sh.shape.shape {
            ShapeT::Poly => {
                if sh.shape.poly.outline_count() > 0 {
                    let o = sh.shape.poly.outline(0);
                    let pts: Vec<Vector2I> = (0..o.point_count()).map(|i| o.cpoint(i)).collect();
                    if pts.len() >= 2 {
                        out.push(pts);
                    }
                }
            }
            ShapeT::Rectangle => {
                let (a, b) = (sh.shape.start, sh.shape.end);
                out.push(vec![
                    Vector2I::new(a.x, a.y),
                    Vector2I::new(b.x, a.y),
                    Vector2I::new(b.x, b.y),
                    Vector2I::new(a.x, b.y),
                    Vector2I::new(a.x, a.y),
                ]);
            }
            ShapeT::Circle => {
                let c = sh.shape.get_center();
                let r = sh.shape.get_radius() as f64;
                let mut pts = Vec::with_capacity(17);
                for i in 0..=16 {
                    let a = std::f64::consts::TAU * i as f64 / 16.0;
                    pts.push(Vector2I::new(
                        c.x + (r * a.cos()).round() as i32,
                        c.y + (r * a.sin()).round() as i32,
                    ));
                }
                out.push(pts);
            }
            ShapeT::Arc => {
                out.push(vec![sh.shape.start, sh.shape.get_arc_mid(), sh.shape.end]);
            }
            _ => out.push(vec![sh.shape.start, sh.shape.end]),
        }
    }
    out
}

fn build_nets(
    file: &SchematicFile,
    syms: &[PlacedSym],
    wires: &[(usize, Vector2I, Vector2I)],
) -> NetSets {
    let mut parent: Vec<usize> = Vec::new();
    let new_node = |parent: &mut Vec<usize>| {
        parent.push(parent.len());
        parent.len() - 1
    };

    let wire: Vec<usize> = (0..wires.len()).map(|_| new_node(&mut parent)).collect();
    let mut pin: HashMap<(usize, String), usize> = HashMap::new();
    for (si, s) in syms.iter().enumerate() {
        for (num, _) in &s.pins {
            let id = new_node(&mut parent);
            pin.insert((si, num.clone()), id);
        }
    }
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut nets = NetSets { parent, wire, pin };

    // Wire ↔ wire.
    for (i, &(_, a1, b1)) in wires.iter().enumerate() {
        for (j, &(_, a2, b2)) in wires.iter().enumerate().skip(i + 1) {
            let touches = point_on_segment(a2, b2, a1)
                || point_on_segment(a2, b2, b1)
                || point_on_segment(a1, b1, a2)
                || point_on_segment(a1, b1, b2);
            if touches {
                let (wi, wj) = (nets.wire[i], nets.wire[j]);
                nets.union(wi, wj);
            }
        }
    }

    // Pin ↔ wire, pin ↔ pin, and a power symbol's pin ↔ its rail name.
    let mut pin_at: Vec<(Vector2I, usize)> = Vec::new();
    for (si, s) in syms.iter().enumerate() {
        for (num, p) in &s.pins {
            let id = nets.pin[&(si, num.clone())];
            for (wi, &(_, a, b)) in wires.iter().enumerate() {
                if point_on_segment(a, b, *p) {
                    let w = nets.wire[wi];
                    nets.union(id, w);
                }
            }
            for (q, other) in &pin_at {
                if q == p {
                    nets.union(id, *other);
                }
            }
            pin_at.push((*p, id));
        }
        // A power symbol IS its rail: `power:GND`'s single hidden pin is named
        // after the net (`LibSymbolOptions::GlobalPower`, which is how
        // `kicad-sch-conn` gives it a name with no label present).
        if s.is_power && !s.value.is_empty() {
            let rail = *names
                .entry(format!("#rail:{}", s.value))
                .or_insert_with(|| new_node(&mut nets.parent));
            for (num, _) in &s.pins {
                let id = nets.pin[&(si, num.clone())];
                nets.union(id, rail);
            }
        }
    }

    // Labels: same name ⇒ same node; the node joins whatever sits under it.
    let mut labelled: Vec<(Vector2I, String)> = Vec::new();
    for it in &file.items {
        let named = match it {
            SchItem::GlobalLabel(l) => Some((l.label.text.text.pos, l.label.text.text.text.clone())),
            SchItem::HierLabel(l) => Some((l.label.text.text.pos, l.label.text.text.text.clone())),
            SchItem::Label(l) => Some((l.label.text.text.pos, l.label.text.text.text.clone())),
            _ => None,
        };
        if let Some(nt) = named {
            labelled.push(nt);
        }
    }
    for (p, name) in labelled {
        let node = *names
            .entry(format!("#net:{name}"))
            .or_insert_with(|| new_node(&mut nets.parent));
        for (wi, &(_, a, b)) in wires.iter().enumerate() {
            if point_on_segment(a, b, p) {
                let w = nets.wire[wi];
                nets.union(node, w);
            }
        }
        for (si, s) in syms.iter().enumerate() {
            for (num, q) in &s.pins {
                if *q == p {
                    let id = nets.pin[&(si, num.clone())];
                    nets.union(node, id);
                }
            }
        }
    }

    nets
}

/// Is wire `wi` on the same (approximate) net as any pin of symbol `si`?
/// `None` when the symbol has no pins at all, so the question is unanswerable.
fn same_net(nets: &mut NetSets, si: usize, sym: &PlacedSym, wi: usize) -> Option<bool> {
    if sym.pins.is_empty() {
        return None;
    }
    let w = nets.wire[wi];
    let root = nets.find(w);
    for (num, _) in &sym.pins {
        let id = nets.pin[&(si, num.clone())];
        if nets.find(id) == root {
            return Some(true);
        }
    }
    Some(false)
}

// ---------------------------------------------------------------------------
// The checks
// ---------------------------------------------------------------------------

fn check_unconnected_wire_ends(
    file: &SchematicFile,
    syms: &[PlacedSym],
    wires: &[(usize, Vector2I, Vector2I)],
    extra_pins: &[Vector2I],
    out: &mut Collector,
) {
    let junctions: Vec<Vector2I> = file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::Junction(j) => Some(j.pos),
            _ => None,
        })
        .collect();
    let no_connects: Vec<Vector2I> = file
        .items
        .iter()
        .filter_map(|it| match it {
            SchItem::NoConnect(n) => Some(n.pos),
            _ => None,
        })
        .collect();
    let labels = label_points(file);
    let mut sheet_pins: Vec<Vector2I> = sheet_pin_points(file).into_iter().map(|(_, p)| p).collect();
    sheet_pins.extend_from_slice(extra_pins);

    for (i, &(_, a, b)) in wires.iter().enumerate() {
        for end in [a, b] {
            let connected = wires
                .iter()
                .enumerate()
                .any(|(j, &(_, c, d))| j != i && point_on_segment(c, d, end))
                || syms.iter().any(|s| s.pins.iter().any(|(_, p)| *p == end))
                || junctions.contains(&end)
                || no_connects.contains(&end)
                || labels.contains(&end)
                || sheet_pins.contains(&end);
            if !connected {
                out.push(
                    LintKind::UnconnectedWireEnd,
                    end,
                    format!("wire {} → {}", fmt_mm(a), fmt_mm(b)),
                    format!("nothing at {}", fmt_mm(end)),
                );
            }
        }
    }
}

/// A symbol against every wire, in ONE pass so each pair produces at most one
/// finding, partitioned by how badly they collide:
///
///   * the wire crosses the body's INTERIOR → [`LintKind::WireThroughSymbolBody`];
///   * otherwise a drawn graphic of the symbol merely TOUCHES the wire, and the
///     wire is not on the symbol's net → [`LintKind::SymbolGraphicOnForeignWire`],
///     **the trap**: a glyph resting on a foreign wire row reads as connected.
///
/// A wire that terminates on one of this symbol's own pins is the ordinary stub
/// and is skipped — every power symbol's pin sits inside its own glyph, so
/// without this every rail would report.
fn check_symbols_vs_wires(
    syms: &[PlacedSym],
    wires: &[(usize, Vector2I, Vector2I)],
    nets: &mut NetSets,
    out: &mut Collector,
) {
    for (si, s) in syms.iter().enumerate() {
        for (wi, &(_, a, b)) in wires.iter().enumerate() {
            if s.pins.iter().any(|(_, p)| *p == a || *p == b) {
                continue;
            }
            if let Some(body) = s.body {
                if let Some(p) = segment_crosses_box(a, b, &body) {
                    out.push(
                        LintKind::WireThroughSymbolBody,
                        p,
                        format!("{} body", s.label()),
                        format!("wire {} → {}", fmt_mm(a), fmt_mm(b)),
                    );
                    continue;
                }
            }
            if same_net(nets, si, s, wi) == Some(true) {
                continue;
            }
            if let Some(hit) = first_graphic_hit(&s.graphics, a, b) {
                out.push(
                    LintKind::SymbolGraphicOnForeignWire,
                    hit,
                    format!("{} graphic", s.label()),
                    format!("wire {} → {} (different net)", fmt_mm(a), fmt_mm(b)),
                );
            }
        }
    }
}

/// The first point at which any of `graphics`' segments meets `a..b`.
fn first_graphic_hit(graphics: &[Vec<Vector2I>], a: Vector2I, b: Vector2I) -> Option<Vector2I> {
    for line in graphics {
        for seg in line.windows(2) {
            if let Some(p) = segments_touch(seg[0], seg[1], a, b) {
                return Some(p);
            }
        }
    }
    None
}

fn check_symbol_bodies(syms: &[PlacedSym], out: &mut Collector) {
    for (i, a) in syms.iter().enumerate() {
        let Some(ba) = a.body else { continue };
        for b in syms.iter().skip(i + 1) {
            let Some(bb) = b.body else { continue };
            if ba.overlaps(&bb) {
                out.push(
                    LintKind::SymbolBodiesOverlap,
                    ba.center(),
                    format!("{} body", a.label()),
                    format!("{} body", b.label()),
                );
            }
        }
    }
}

fn check_collinear_overlaps(wires: &[(usize, Vector2I, Vector2I)], out: &mut Collector) {
    for (i, &(_, a1, b1)) in wires.iter().enumerate() {
        for &(_, a2, b2) in wires.iter().skip(i + 1) {
            if collinear_overlap_len(a1, b1, a2, b2) > 0 {
                out.push(
                    LintKind::OverlappingCollinearWires,
                    a1,
                    format!("wire {} → {}", fmt_mm(a1), fmt_mm(b1)),
                    format!("wire {} → {}", fmt_mm(a2), fmt_mm(b2)),
                );
            }
        }
    }
}

/// Text checks: every visible symbol field and every notes text against the
/// wires and against other symbols' bodies.
fn check_text(
    file: &SchematicFile,
    syms: &[PlacedSym],
    wires: &[(usize, Vector2I, Vector2I)],
    out: &mut Collector,
) {
    let mut texts: Vec<TextEntry> = Vec::new();
    let mut si = 0usize;
    for it in &file.items {
        match it {
            SchItem::Symbol(s) => {
                for f in &s.fields {
                    if !f.text.visible || f.text.text.is_empty() {
                        continue;
                    }
                    let rendered_vertical = (f.text.attrs.angle.as_degrees().abs() > 45.0)
                        == (s.symbol.transform.y1 == 0);
                    texts.push(TextEntry {
                        name: format!(
                            "{}.{}",
                            syms.get(si).map(|x| x.refdes.as_str()).unwrap_or("?"),
                            field_label(f.id, &f.name)
                        ),
                        bx: text_box(
                            &f.text.text,
                            f.text.pos,
                            f.text.attrs.size.y,
                            f.text.attrs.halign,
                            f.text.attrs.valign,
                            rendered_vertical,
                        ),
                        owner: Some(si),
                        is_label: false,
                    });
                }
                si += 1;
            }
            SchItem::Text(t) => {
                if t.text.text.is_empty() {
                    continue;
                }
                texts.push(TextEntry {
                    name: format!("text {:?}", short(&t.text.text)),
                    bx: text_box(
                        &t.text.text,
                        t.text.pos,
                        t.text.attrs.size.y,
                        t.text.attrs.halign,
                        t.text.attrs.valign,
                        t.text.attrs.angle.as_degrees().abs() > 45.0,
                    ),
                    owner: None,
                    is_label: false,
                });
            }
            SchItem::Label(l) => texts.push(label_entry(&l.label, "label", LabelTextKind::Local)),
            SchItem::GlobalLabel(l) => {
                texts.push(label_entry(&l.label, "glabel", LabelTextKind::Global))
            }
            SchItem::HierLabel(l) => {
                texts.push(label_entry(&l.label, "hier_label", LabelTextKind::Hier))
            }
            SchItem::Sheet(sh) => {
                for p in &sh.pins {
                    texts.push(label_entry(&p.label, "sheet_pin", LabelTextKind::Hier));
                }
            }
            _ => {}
        }
    }
    texts.retain(|t| !t.name.is_empty());

    for t in &texts {
        // Labels are deliberately NOT checked against wires or symbol bodies: a
        // label's flag straddles the very wire it terminates and a global label
        // stubbed off a pin sits against that symbol, so both would be pure
        // false positives. Text-vs-text below is the check that matters for
        // them.
        if t.is_label {
            continue;
        }
        for &(_, a, b) in wires {
            if segment_crosses_box(a, b, &t.bx).is_some() {
                out.push(
                    LintKind::TextOverWire,
                    t.bx.center(),
                    t.name.clone(),
                    format!("wire {} → {}", fmt_mm(a), fmt_mm(b)),
                );
            }
        }
        for (i, s) in syms.iter().enumerate() {
            if Some(i) == t.owner {
                continue; // a symbol's own field is allowed near its body
            }
            let Some(body) = s.body else { continue };
            if t.bx.overlaps(&body) {
                out.push(
                    LintKind::TextOverSymbol,
                    t.bx.center(),
                    t.name.clone(),
                    format!("{} body", s.label()),
                );
            }
        }
    }

    // Text over text, every pair once. Two fields of ONE symbol are exempt:
    // KiCad's own autoplace stacks Reference and Value tight and a generator
    // that wants them apart says so with `fields_beside`.
    for (i, a) in texts.iter().enumerate() {
        for b in texts.iter().skip(i + 1) {
            if a.owner.is_some() && a.owner == b.owner {
                continue;
            }
            if a.bx.overlaps(&b.bx) {
                out.push(
                    LintKind::TextOverText,
                    a.bx.center(),
                    a.name.clone(),
                    b.name.clone(),
                );
            }
        }
    }
}

/// One piece of drawn text, digested for the collision checks.
struct TextEntry {
    name: String,
    bx: Box2,
    /// Index into `syms` when this is a symbol's own field.
    owner: Option<usize>,
    /// A label / sheet-pin text; see the comment in [`check_text`].
    is_label: bool,
}

/// Which `GetSchematicTextOffset` override a label's text is drawn with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelTextKind {
    Local,
    Global,
    Hier,
}

fn label_entry(
    l: &kicad_sch::SchLabelBase,
    what: &str,
    kind: LabelTextKind,
) -> TextEntry {
    let eda = &l.text.text;
    let pos = Vector2I::new(
        eda.pos.x + label_text_offset(l, kind).x,
        eda.pos.y + label_text_offset(l, kind).y,
    );
    let name = if eda.text.is_empty() {
        String::new()
    } else {
        format!("{what} {:?}", short(&eda.text))
    };
    TextEntry {
        name,
        bx: text_box(
            &eda.text,
            pos,
            eda.attrs.size.y,
            eda.attrs.halign,
            eda.attrs.valign,
            eda.attrs.angle.as_degrees().abs() > 45.0,
        ),
        owner: None,
        is_label: true,
    }
}

/// NOTE(kicad parity): a label's text is NOT drawn at its stored position — the
/// plotter offsets it clear of the connection point first, which is why a lint
/// that used `pos` would measure the wrong box.
///
/// Ported from the three overrides, read at
/// `87de73b20bb971b71dcf7f67d54867249acbeb98`:
///
/// * `SCH_LABEL_BASE::GetSchematicTextOffset` (`eeschema/sch_label.cpp:448`) —
///   `dist = GetTextOffset() + GetPenWidth()`, where `GetTextOffset()` is
///   `round(0.15 × size.y)`; applied on **x** for a vertical spin and on **y**
///   otherwise;
/// * `SCH_HIERLABEL::GetSchematicTextOffset` (`:2509`) —
///   `dist = GetTextOffset() + GetTextWidth()` **along** the spin axis;
/// * `SCH_GLOBALLABEL::GetSchematicTextOffset` (`:2203`) — the flag body:
///   `GetLabelBoxExpansion() = round(0.375 × size.y)` horizontally, plus
///   `size.y × 3/4` for the INPUT/BIDI/TRISTATE arrow, and
///   `int( size.y × 0.0715 )` across.
///
/// `kicad-sch-plot::items` has the same three, private; these are the plotting
/// code's own formulas, not an approximation of them.
fn label_text_offset(l: &kicad_sch::SchLabelBase, kind: LabelTextKind) -> Vector2I {
    use kicad_sch::sch_label::SpinStyle;
    let eda = &l.text.text;
    let size_y = if eda.attrs.size.y > 0 {
        eda.attrs.size.y
    } else {
        crate::builder::mm(DEFAULT_TEXT_MM)
    };
    let text_offset = (0.15 * size_y as f64).round() as i32;
    let spin = l.get_spin_style();

    match kind {
        LabelTextKind::Local => {
            let dist = text_offset + eda.get_effective_text_pen_width(0);
            match spin {
                SpinStyle::Up | SpinStyle::Bottom => Vector2I::new(-dist, 0),
                _ => Vector2I::new(0, -dist),
            }
        }
        LabelTextKind::Hier => {
            let dist = text_offset + eda.attrs.size.x;
            match spin {
                SpinStyle::Up => Vector2I::new(0, -dist),
                SpinStyle::Right => Vector2I::new(dist, 0),
                SpinStyle::Bottom => Vector2I::new(0, dist),
                SpinStyle::Left => Vector2I::new(-dist, 0),
            }
        }
        LabelTextKind::Global => {
            let mut horiz = (0.375 * size_y as f64).round() as i32;
            let vert = (size_y as f64 * 0.0715) as i32;
            if matches!(
                l.shape,
                kicad_sch::LabelFlagShape::Input
                    | kicad_sch::LabelFlagShape::Bidi
                    | kicad_sch::LabelFlagShape::Tristate
            ) {
                horiz += size_y * 3 / 4;
            }
            match spin {
                SpinStyle::Up => Vector2I::new(vert, -horiz),
                SpinStyle::Right => Vector2I::new(horiz, vert),
                SpinStyle::Bottom => Vector2I::new(vert, horiz),
                SpinStyle::Left => Vector2I::new(-horiz, vert),
            }
        }
    }
}

fn field_label(id: FieldT, name: &str) -> String {
    match id {
        FieldT::Reference => "Reference".to_string(),
        FieldT::Value => "Value".to_string(),
        FieldT::Footprint => "Footprint".to_string(),
        FieldT::Datasheet => "Datasheet".to_string(),
        _ => name.to_string(),
    }
}

fn short(s: &str) -> String {
    if s.chars().count() <= 16 {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(15).collect::<String>())
    }
}

/// A single line of text's rendered box, from the real stroke-font extents.
///
/// Simplification of `EDA_TEXT::GetTextBox`: the extents are exact (same stroke
/// font, same pen width as the plotter) and the justification is honoured in the
/// text's own READING frame, which is then mapped onto the sheet according to
/// whether the text renders horizontally or vertically. The italic shear and
/// multi-line layout are not modelled, and for a rotated text the *sense* of a
/// non-centre justification (which end of the line the anchor is at) is a guess
/// — every field `Builder` places is `Center`/`Center`, the one justification
/// that is orientation independent, so that guess does not arise in practice.
fn text_box(
    s: &str,
    pos: Vector2I,
    size: i32,
    halign: GrTextHAlign,
    valign: GrTextVAlign,
    vertical: bool,
) -> Box2 {
    let size = if size > 0 { size } else { crate::builder::mm(DEFAULT_TEXT_MM) };
    let e = text_extents_iu(s, size);
    // In the reading frame: `x` runs along the line, `y` across it.
    let along = span(e.x, halign == GrTextHAlign::Left, halign == GrTextHAlign::Right);
    let across = span(e.y, valign == GrTextVAlign::Top, valign == GrTextVAlign::Bottom);
    let (dx, dy) = if vertical { (across, along) } else { (along, across) };
    Box2 {
        x0: pos.x + dx.0,
        y0: pos.y + dy.0,
        x1: pos.x + dx.1,
        y1: pos.y + dy.1,
    }
}

/// The `(lo, hi)` offsets of a `len`-long run from its anchor.
fn span(len: i32, at_start: bool, at_end: bool) -> (i32, i32) {
    if at_start {
        (0, len)
    } else if at_end {
        (-len, 0)
    } else {
        (-len / 2, len / 2)
    }
}

// ---------------------------------------------------------------------------
// Segment geometry
// ---------------------------------------------------------------------------

/// Where segments `p1..p2` and `q1..q2` meet, if they do (touching at an
/// endpoint counts — the trap is an arrow TIP resting on a wire).
///
/// Exact in `i64` for the proper-crossing case; the returned point is rounded
/// to the nearest IU, which is 0.1 µm and far below anything visible.
fn segments_touch(p1: Vector2I, p2: Vector2I, q1: Vector2I, q2: Vector2I) -> Option<Vector2I> {
    let d1 = ((p2.x - p1.x) as i64, (p2.y - p1.y) as i64);
    let d2 = ((q2.x - q1.x) as i64, (q2.y - q1.y) as i64);
    let denom = d1.0 * d2.1 - d1.1 * d2.0;
    let r = ((q1.x - p1.x) as i64, (q1.y - p1.y) as i64);

    if denom == 0 {
        // Parallel: only a collinear overlap counts.
        if r.0 * d1.1 - r.1 * d1.0 != 0 {
            return None;
        }
        for c in [p1, p2] {
            if point_on_segment(q1, q2, c) {
                return Some(c);
            }
        }
        for c in [q1, q2] {
            if point_on_segment(p1, p2, c) {
                return Some(c);
            }
        }
        return None;
    }

    // t along p1..p2, u along q1..q2, both in [0, 1] (scaled by denom).
    let t_num = r.0 * d2.1 - r.1 * d2.0;
    let u_num = r.0 * d1.1 - r.1 * d1.0;
    let (t_num, u_num, denom) = if denom < 0 {
        (-t_num, -u_num, -denom)
    } else {
        (t_num, u_num, denom)
    };
    if t_num < 0 || t_num > denom || u_num < 0 || u_num > denom {
        return None;
    }
    let t = t_num as f64 / denom as f64;
    Some(Vector2I::new(
        p1.x + (d1.0 as f64 * t).round() as i32,
        p1.y + (d1.1 as f64 * t).round() as i32,
    ))
}

/// Does segment `a..b` cross the INTERIOR of `box_`? Returns a point inside the
/// shared span. A segment that merely touches the boundary at one point, or
/// ends exactly on it, does not count.
fn segment_crosses_box(a: Vector2I, b: Vector2I, box_: &Box2) -> Option<Vector2I> {
    // Liang–Barsky in f64: the coordinates are IU (≤ ~3e9 for A0 sheets), so a
    // f64 mantissa is exact for them and the clip parameters are ratios.
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let mut t0 = 0.0f64;
    let mut t1 = 1.0f64;
    for (p, q) in [
        (-dx, a.x as f64 - box_.x0 as f64),
        (dx, box_.x1 as f64 - a.x as f64),
        (-dy, a.y as f64 - box_.y0 as f64),
        (dy, box_.y1 as f64 - a.y as f64),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None; // parallel and outside this slab
            }
            continue;
        }
        let r = q / p;
        if p < 0.0 {
            if r > t1 {
                return None;
            }
            t0 = t0.max(r);
        } else {
            if r < t0 {
                return None;
            }
            t1 = t1.min(r);
        }
    }
    if t1 <= t0 {
        return None; // touches in at most a point
    }
    let t = (t0 + t1) / 2.0;
    let p = Vector2I::new(
        a.x + (dx * t).round() as i32,
        a.y + (dy * t).round() as i32,
    );
    // STRICTLY inside: a segment lying along an edge of the box grazes it, it
    // does not pass through it. That distinction is what separates a wire
    // routed across a body from a glyph whose tip rests on a wire row — the
    // trap `SymbolGraphicOnForeignWire` is about.
    if p.x <= box_.x0 || p.x >= box_.x1 || p.y <= box_.y0 || p.y >= box_.y1 {
        return None;
    }
    Some(p)
}
