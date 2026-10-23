//! Board → DRC adapter: the shared geometry/snapshot layer the wave-2
//! providers run against.
//!
//! Ports the relevant parts of:
//! * `drc_cache_generator.cpp` — copper-zone lists, per-layer item R-trees,
//!   `m_DRCMaxClearance` / `m_DRCMaxPhysicalClearance` computation;
//! * `drc_rtree.h` — `DRC_RTREE` (rstar-backed; one tree per layer, entries
//!   carry the sub-shape bounding boxes, queries dedupe by parent item);
//! * `pcbexpr_functions.cpp` — `intersectsArea()` / `enclosedByArea()` /
//!   `memberOfGroup()` (the [`GeometryProvider`] installed on the engine);
//! * `drc_engine.cpp::IsNetTieExclusion`;
//! * `board_design_settings.cpp` — default DRC severities + project-file
//!   (`.kicad_pro`) severity/exclusion loading;
//! * effective shapes: pads/tracks/vias/graphics from `kicad-connectivity`,
//!   texts via the `kicad-font` stroke font (`EDA_TEXT::GetEffectiveTextShape`).
//!
//! Known deviations (see COVERAGE.md "Providers: clearance group"):
//! * Conditionally-flashed pads/vias (unconnected-layer removal) are treated
//!   as unflashed on non start/end layers — the C++ consults connectivity and
//!   `ZONE_LAYER_OVERRIDE`s computed during zone filling, which the Rust data
//!   model does not carry.
//! * Dimension/table geometry is not snapshotted (no corpus DRC coverage).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::OnceLock;

use kicad_connectivity::effective_shape::{
    arc_effective_shape, pad_effective_shape, track_effective_shape, via_effective_shape,
};
use kicad_core::kiid::Kiid;
use kicad_font::font::{text_style, Font, TextStyleFlags};
use kicad_font::font_metrics::FontMetrics;
use kicad_font::glyph::Glyph;
use kicad_font::stroke_font::StrokeFont;
use kicad_math::box2::Box2I;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_collisions::{collide_polyset_shape, collide_shapes, OwnedShape};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::shape_segment::ShapeSegment;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadProp, PadShape, UnconnectedLayerMode};
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::pcb_track::{PcbVia, ViaType};
use kicad_pcb::zone::Zone;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation, DRCE_TABLE};
use crate::drc_rule::Severity;
use crate::engine::{DrcEngine, KeepoutZoneInfo, NetClassInfo};
use crate::item::{DrcItem, KicadT, PadKind, ViaKind};
use crate::pcbexpr::GeometryProvider;

/// `ARC_LOW_DEF` (`base_units.h`): 0.02 mm in IU.
pub const ARC_LOW_DEF: i32 = 20_000;

/// `FOOTPRINT::BuildCourtyardCaches`' local `maxError`
/// (`pcbnew/footprint.cpp:3754`): `pcbIUScale.mmToIU( 0.005 )`.
///
/// NOTE(kicad parity): the courtyard builder does NOT use `ARC_LOW_DEF` — it
/// declares its own, four-times tighter, polygonization tolerance, and then
/// deflates the finished polygon by the same amount (see
/// [`chain_courtyard_shapes`]).
pub const COURTYARD_MAX_ERROR: i32 = 5_000;

/// `FOOTPRINT::BuildCourtyardCaches`' local `chainingEpsilon`
/// (`pcbnew/footprint.cpp:3755`): `pcbIUScale.mmToIU( 0.02 )` — the largest
/// gap between one shape's end point and the next one's start point that still
/// chains into a single outline.
pub const COURTYARD_CHAINING_EPSILON: i64 = 20_000;

/// `BOARD_DESIGN_SETTINGS::GetDRCEpsilon()`:
/// `ADVANCED_CFG::m_DRCEpsilon` = 0.0005 mm in IU.
pub const DRC_EPSILON: i32 = 500;

/// `ADVANCED_CFG::m_SliverWidthTolerance` (0.08 mm) in IU.
pub const SLIVER_WIDTH_TOLERANCE: i64 = 80_000;
/// `ADVANCED_CFG::m_SliverMinimumLength` (0.0008 mm) in IU.
pub const SLIVER_MINIMUM_LENGTH: i32 = 800;
/// `ADVANCED_CFG::m_SliverAngleTolerance` in degrees.
pub const SLIVER_ANGLE_TOLERANCE: f64 = 20.0;

// (Message formatting — `formatMsg` / `MessageTextFromValue` — lives in
// `crate::providers`, shared by all wave-2 providers.)

// ---------------------------------------------------------------------------
// Violation records & run state
// ---------------------------------------------------------------------------

/// One reported violation with the marker geometry the C++ `reportViolation`
/// family captures (the [`DrcViolation`] itself only stores item UUIDs).
#[derive(Debug, Clone)]
pub struct ViolationRecord {
    pub item: DrcViolation,
    /// `aMarkerPos`.
    pub position: Vector2I,
    /// `aMarkerLayer` (`UndefinedLayer` for layerless markers).
    pub layer: PcbLayerId,
    /// Resolved severity (rule severity, else board-settings severity).
    pub severity: Severity,
    /// Whether [`ViolationRecord::position`] is a real `aMarkerPos` supplied by
    /// the reporting provider, or a placeholder.
    ///
    /// The C++ `reportViolation( item, markerPos, layer )` always carries the
    /// violation locus, but several of this port's providers (connectivity,
    /// schematic parity, the Tier A dimensional/text family, the Tier B
    /// footprint/courtyard family) report a bare `DRC_ITEM` with no marker —
    /// the host resolves their position from the affected item's own geometry.
    /// `false` marks those records so downstream anchoring does not treat the
    /// placeholder `(0, 0)` as the violation locus.
    pub has_marker: bool,
}

/// Mutable per-run state shared by the providers: error limits
/// (`DRC_ENGINE::m_errorLimits`) and the violation list.
pub struct RunState {
    /// `m_errorLimits[code]` — decremented on report; 0 for ignored codes.
    pub error_limits: HashMap<DrcCode, i32>,
    pub violations: Vec<ViolationRecord>,
    /// `m_reportAllTrackErrors`.
    pub report_all_track_errors: bool,
    /// Resolved per-code severities (defaults + project overrides).
    pub severities: HashMap<DrcCode, Severity>,
}

/// `#define ERROR_LIMIT 199` / `EXTENDED_ERROR_LIMIT 499` (`drc_engine.cpp`).
pub const ERROR_LIMIT: i32 = 199;
pub const EXTENDED_ERROR_LIMIT: i32 = 499;

impl RunState {
    /// `DRC_ENGINE::RunTests` limit setup.
    pub fn new(severities: HashMap<DrcCode, Severity>, report_all_track_errors: bool) -> Self {
        let mut error_limits = HashMap::new();
        // Diagnostic knob (not in KiCad): `KICAD_RS_DRC_NO_ERROR_LIMIT=1` lifts
        // the per-code report caps so every violation is listed — for parity
        // analysis, where a capped list's composition depends on the order
        // the providers happen to find violations in.
        let unlimited = std::env::var_os("KICAD_RS_DRC_NO_ERROR_LIMIT")
            .is_some_and(|v| !v.is_empty() && v != "0");

        for (code, _, _) in DRCE_TABLE {
            let severity = severities.get(code).copied().unwrap_or(Severity::Error);
            let limit = if severity == Severity::Ignore {
                0
            } else if unlimited {
                i32::MAX
            } else if *code == DrcCode::Clearance || *code == DrcCode::UnconnectedItems {
                EXTENDED_ERROR_LIMIT
            } else {
                ERROR_LIMIT
            };
            error_limits.insert(*code, limit);
        }

        RunState {
            error_limits,
            violations: Vec::new(),
            report_all_track_errors,
            severities,
        }
    }

    /// `DRC_ENGINE::IsErrorLimitExceeded`.
    pub fn is_error_limit_exceeded(&self, code: DrcCode) -> bool {
        self.error_limits.get(&code).copied().unwrap_or(ERROR_LIMIT) <= 0
    }

    /// Resolve the final severity for a violation: the violating rule's
    /// explicit severity wins, else the board-settings severity for the code
    /// (`PCB_MARKER::GetSeverity`).
    pub fn resolve_severity(&self, code: DrcCode, rule_severity: Severity) -> Severity {
        if rule_severity != Severity::Undefined {
            rule_severity
        } else {
            self.severities.get(&code).copied().unwrap_or(Severity::Error)
        }
    }

    /// `DRC_ENGINE::ReportViolation` (sans handler): decrement limit & store.
    pub fn report_violation(
        &mut self,
        item: DrcViolation,
        position: Vector2I,
        layer: PcbLayerId,
        rule_severity: Severity,
    ) {
        let code = item.code;
        *self.error_limits.entry(code).or_insert(ERROR_LIMIT) -= 1;
        let severity = self.resolve_severity(code, rule_severity);
        self.violations.push(ViolationRecord {
            item,
            position,
            layer,
            severity,
            has_marker: true,
        });
    }

    /// `reportViolation` for a provider that carries **no** marker position —
    /// the bare-`DRC_ITEM` providers (connectivity, parity, Tier A/B). The
    /// record's `position` is a placeholder; the host resolves the affected
    /// item's own `GetPosition()` when it builds the report.
    pub fn report_violation_markerless(
        &mut self,
        item: DrcViolation,
        rule_severity: Severity,
    ) {
        let code = item.code;
        *self.error_limits.entry(code).or_insert(ERROR_LIMIT) -= 1;
        let severity = self.resolve_severity(code, rule_severity);
        self.violations.push(ViolationRecord {
            item,
            position: Vector2I::default(),
            layer: PcbLayerId::UndefinedLayer,
            severity,
            has_marker: false,
        });
    }
}

/// Default DRC severities (`BOARD_DESIGN_SETTINGS` ctor,
/// `board_design_settings.cpp:167`).
pub fn default_severities() -> HashMap<DrcCode, Severity> {
    use DrcCode::*;
    let mut map = HashMap::new();

    for (code, _, _) in DRCE_TABLE {
        map.insert(*code, Severity::Error);
    }

    for code in [
        DrilledHolesColocated,
        DrilledHolesTooClose,
        DanglingTrack,
        DanglingVia,
        CopperSliver,
        IsolatedCopper,
        Padstack,
        MissingFootprint,
        DuplicateFootprint,
        ExtraFootprint,
        NetConflict,
        SchematicParity,
        SchematicFieldsParity,
        SilkClearance,
        SilkMaskClearance,
        SilkEdgeClearance,
        TextHeight,
        TextThickness,
        LibFootprintIssues,
        LibFootprintMismatch,
        ConnectionWidth,
        MirroredTextOnFrontLayer,
        NonmirroredTextOnBackLayer,
        MissingTuningProfile,
    ] {
        map.insert(code, Severity::Warning);
    }

    for code in [
        MissingCourtyard,
        FootprintFilters,
        FootprintTypeMismatch,
        TuningProfileImplicitRules,
        TrackNotCenteredOnVia,
    ] {
        map.insert(code, Severity::Ignore);
    }

    map
}

/// Apply `.kicad_pro` `board.design_settings.rules.rule_severities` overrides
/// (`BOARD_DESIGN_SETTINGS::m_DRCSeverities` JSON loader) onto `severities`.
pub fn apply_project_severities(
    severities: &mut HashMap<DrcCode, Severity>,
    project_json: &serde_json::Value,
) {
    let Some(rules) = project_json
        .pointer("/board/design_settings/rules/rule_severities")
        .and_then(|v| v.as_object())
    else {
        return;
    };

    for (key, value) in rules {
        let Some(code) = DrcCode::from_settings_key(key) else {
            continue;
        };
        let severity = match value.as_str() {
            Some("error") => Severity::Error,
            Some("warning") => Severity::Warning,
            Some("ignore") => Severity::Ignore,
            Some("exclusion") => Severity::Exclusion,
            Some("info") => Severity::Info,
            _ => continue,
        };
        severities.insert(code, severity);
    }
}

/// `.kicad_pro` `board.design_settings.drc_exclusions`: serialized markers to
/// exclude. Each entry is `"<settings_key>|x|y|uuid1|uuid2|..."`; we match on
/// `(settings_key, uuids)`.
pub fn project_exclusions(project_json: &serde_json::Value) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();

    if let Some(list) = project_json
        .pointer("/board/design_settings/drc_exclusions")
        .and_then(|v| v.as_array())
    {
        for entry in list {
            let Some(s) = entry.as_str() else { continue };
            let parts: Vec<&str> = s.split('|').collect();
            if parts.len() >= 3 {
                let key = parts[0].to_string();
                let uuids = parts[3..].iter().map(|p| p.to_string()).collect();
                out.push((key, uuids));
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Net classes (NET_SETTINGS::GetEffectiveNetClass — simplified resolution)
// ---------------------------------------------------------------------------

/// Wildcard match (`wxString::Matches`): `*` and `?` globbing, case-sensitive,
/// `?` matching exactly one character (Unicode scalar value).
///
/// Perf-only rewrite of the original recursive `Vec<char>` matcher (kept as
/// `wildcard_reference::wildcard_match_recursive` in the tests, with a
/// proptest asserting the two agree): rule conditions call this per footprint
/// / zone / group for every evaluated item pair, so it must not allocate. A
/// pattern without `*` / `?` can only match the identical string; otherwise
/// this is the classic greedy matcher that backtracks to the last `*`, which
/// accepts exactly the same language as the exhaustive recursion.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if !pattern.contains(['*', '?']) {
        return pattern == text;
    }

    let (pb, tb) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    // (pattern index just after the last `*`, text index that `*` resumes at)
    let mut star: Option<(usize, usize)> = None;

    // Byte offsets always sit on char boundaries: `*` / `?` are ASCII, and
    // every other step advances by the matched char's UTF-8 length.
    while ti < tb.len() {
        let tc_len = utf8_len(tb[ti]);
        if pi < pb.len() {
            match pb[pi] {
                b'*' => {
                    pi += 1;
                    star = Some((pi, ti));
                    continue;
                }
                b'?' => {
                    pi += 1;
                    ti += tc_len;
                    continue;
                }
                _ => {
                    let pc_len = utf8_len(pb[pi]);
                    if pc_len == tc_len
                        && pb.get(pi..pi + pc_len) == tb.get(ti..ti + tc_len)
                    {
                        pi += pc_len;
                        ti += tc_len;
                        continue;
                    }
                }
            }
        }

        // Mismatch: let the last `*` swallow one more character.
        let Some((sp, st)) = star else { return false };
        let st = st + utf8_len(tb[st]);
        star = Some((sp, st));
        pi = sp;
        ti = st;
    }

    pb[pi..].iter().all(|&c| c == b'*')
}

/// Length of the UTF-8 sequence starting with lead byte `b` (`b` is always a
/// lead byte here: callers index at char boundaries of a valid `str`).
#[inline]
fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

/// One resolved netclass description (values in IU).
#[derive(Debug, Clone, Default)]
pub struct ResolvedNetclasses {
    /// Netclass descriptors for `DrcEngine::load_netclass_rules` (default
    /// class first, then explicit classes, then composites).
    pub infos: Vec<NetClassInfo>,
    /// Net name → effective netclass name (used for `A.NetClass` /
    /// `hasExactNetclass`).
    pub by_net: HashMap<String, String>,
    /// Effective name → constituent names (composites only).
    pub constituents: HashMap<String, Vec<String>>,
}

fn mm_opt_to_iu(v: Option<f64>) -> Option<i32> {
    v.map(|mm| (mm * 1e6).round() as i32)
}

/// Resolve netclasses from the project's net settings (mirrors
/// `NET_SETTINGS` pattern/label assignment + composite-class aggregation,
/// without per-value parent tracking — composite rule *names* therefore use
/// the composite class name rather than the defining constituent's name).
pub fn resolve_netclasses(
    net_settings: &kicad_settings::net_settings::NetSettings,
    net_names: &[String],
) -> ResolvedNetclasses {
    let mut out = ResolvedNetclasses::default();
    let default = net_settings.default_netclass.get();

    let to_info = |name: &str, nc: &kicad_settings::net_settings::NetClass| NetClassInfo {
        name: name.to_string(),
        clearance: mm_opt_to_iu(nc.clearance),
        track_width: mm_opt_to_iu(nc.track_width),
        diff_pair_width: mm_opt_to_iu(nc.diff_pair_width),
        diff_pair_gap: mm_opt_to_iu(nc.diff_pair_gap),
        via_diameter: mm_opt_to_iu(nc.via_diameter),
        via_drill: mm_opt_to_iu(nc.via_drill),
        uvia_diameter: mm_opt_to_iu(nc.microvia_diameter),
        uvia_drill: mm_opt_to_iu(nc.microvia_drill),
    };

    // NET_SETTINGS::makeEffectiveNetclass (net_settings.cpp) always folds in
    // the Default netclass as the lowest-priority constituent, so any
    // parameter a class (or an implicit, never-configured class) leaves unset
    // inherits from Default.
    let default_info = to_info("Default", &default);
    let fold_default = |info: &mut NetClassInfo| {
        info.clearance = info.clearance.or(default_info.clearance);
        info.track_width = info.track_width.or(default_info.track_width);
        info.diff_pair_width = info.diff_pair_width.or(default_info.diff_pair_width);
        info.diff_pair_gap = info.diff_pair_gap.or(default_info.diff_pair_gap);
        info.via_diameter = info.via_diameter.or(default_info.via_diameter);
        info.via_drill = info.via_drill.or(default_info.via_drill);
        info.uvia_diameter = info.uvia_diameter.or(default_info.uvia_diameter);
        info.uvia_drill = info.uvia_drill.or(default_info.uvia_drill);
    };

    out.infos.push(default_info.clone());

    let classes = net_settings.netclasses.get();
    for (name, nc) in classes.iter() {
        let mut info = to_info(name, nc);
        fold_default(&mut info);
        out.infos.push(info);
    }

    // net → matching classes, ordered by priority then name (C++ sorts the
    // constituent set by priority).
    let mut composites: BTreeSet<Vec<String>> = BTreeSet::new();
    // Classes assigned to a net by name but never configured (undefined in
    // `classes`) become implicit empty netclasses; their nets inherit every
    // parameter from Default.
    let mut implicit_singles: BTreeSet<String> = BTreeSet::new();

    for net in net_names {
        if net.is_empty() {
            continue;
        }

        let mut matched: Vec<(i32, String)> = Vec::new();

        // m_netClassLabelAssignments: net name -> set of class names.
        if let Some(class_names) = net_settings.netclass_label_assignments.get().get(net) {
            for class_name in class_names {
                let prio = classes.get(class_name).map(|c| c.priority).unwrap_or(0);
                matched.push((prio, class_name.clone()));
            }
        }

        for (pattern, class_name) in net_settings.netclass_patterns.get().iter() {
            if wildcard_match(pattern, net) {
                let prio = classes.get(class_name).map(|c| c.priority).unwrap_or(0);
                matched.push((prio, class_name.clone()));
            }
        }

        matched.sort();
        matched.dedup_by(|a, b| a.1 == b.1);

        let effective = match matched.len() {
            0 => "Default".to_string(),
            1 => {
                let name = matched[0].1.clone();
                if !classes.contains_key(&name) {
                    implicit_singles.insert(name.clone());
                }
                name
            }
            _ => {
                let names: Vec<String> = matched.iter().map(|(_, n)| n.clone()).collect();
                composites.insert(names.clone());
                names.join(",")
            }
        };

        out.by_net.insert(net.clone(), effective);
    }

    // Implicit single netclasses: empty → all values from Default.
    for name in implicit_singles {
        let mut info = NetClassInfo { name: name.clone(), ..Default::default() };
        fold_default(&mut info);
        out.infos.push(info);
    }

    // Composite classes: first-defined value wins along the priority order,
    // then the Default netclass fills any remaining unset parameters.
    for names in composites {
        let mut info = NetClassInfo { name: names.join(","), ..Default::default() };
        for n in &names {
            if let Some(nc) = classes.get(n) {
                let c = to_info(n, nc);
                info.clearance = info.clearance.or(c.clearance);
                info.track_width = info.track_width.or(c.track_width);
                info.diff_pair_width = info.diff_pair_width.or(c.diff_pair_width);
                info.diff_pair_gap = info.diff_pair_gap.or(c.diff_pair_gap);
                info.via_diameter = info.via_diameter.or(c.via_diameter);
                info.via_drill = info.via_drill.or(c.via_drill);
                info.uvia_diameter = info.uvia_diameter.or(c.uvia_diameter);
                info.uvia_drill = info.uvia_drill.or(c.uvia_drill);
            }
        }
        fold_default(&mut info);
        out.constituents.insert(info.name.clone(), names);
        out.infos.push(info);
    }

    out
}

// ---------------------------------------------------------------------------
// Text → stroke shapes (EDA_TEXT::GetEffectiveTextShape via newstroke)
// ---------------------------------------------------------------------------

fn stroke_font() -> &'static StrokeFont {
    static FONT: OnceLock<StrokeFont> = OnceLock::new();
    FONT.get_or_init(|| {
        StrokeFont::load_font("").expect("embedded newstroke font is always loadable")
    })
}

/// Build the stroked-glyph segments of a text (the segment list of
/// `EDA_TEXT::GetEffectiveTextShape( aTriangulate=false )`). Mirrors the
/// layout path of `KIFONT::FONT::Draw` (see `kicad-plot::draw_text_with_font`).
pub fn text_effective_shapes(text: &PcbText) -> Vec<OwnedShape> {
    let attrs = &text.text.attrs;
    let content = &text.text.text;

    if content.is_empty() {
        return Vec::new();
    }

    let font: &dyn Font = stroke_font();
    let metrics = FontMetrics::default_metrics();
    let position = text.text.pos;

    // EDA_TEXT::GetEffectiveTextPenWidth( 0 )
    let mut pen_width = attrs.stroke_width;
    if pen_width == 0 && attrs.bold {
        pen_width = kicad_font::gr_text::get_pen_size_for_bold_size(attrs.size);
    }
    if pen_width < 0 {
        pen_width = -pen_width;
    }
    pen_width =
        kicad_font::gr_text::clamp_text_pen_size_v(pen_width, attrs.size, true);

    let line_positions = font.get_line_positions(content, position, attrs, metrics);

    let mut style: TextStyleFlags = 0;
    if attrs.italic {
        style |= text_style::ITALIC;
    }
    if attrs.underlined {
        style |= text_style::UNDERLINE;
    }

    let mut out = Vec::new();

    for (i, line) in line_positions.lines.iter().enumerate() {
        let mut glyphs: Vec<Glyph> = Vec::new();

        font.draw_markup(
            None,
            Some(&mut glyphs),
            line,
            line_positions.positions[i],
            attrs.size,
            attrs.angle,
            attrs.mirrored,
            position,
            style,
            metrics,
        );

        for glyph in &glyphs {
            match glyph {
                Glyph::Stroke(stroke) => {
                    for point_list in stroke.strokes() {
                        for w in point_list.windows(2) {
                            let a = Vector2I::new(w[0].x.round() as i32, w[0].y.round() as i32);
                            let b = Vector2I::new(w[1].x.round() as i32, w[1].y.round() as i32);
                            out.push(OwnedShape::Segment(ShapeSegment::new(a, b, pen_width)));
                        }
                    }
                }
                Glyph::Outline(outline) => {
                    for ii in 0..outline.poly.outline_count() {
                        let chain = outline.poly.outline(ii).clone();
                        out.push(OwnedShape::LineChain(chain));
                    }
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Hole shapes
// ---------------------------------------------------------------------------

fn rotate_point(pt: Vector2I, center: Vector2I, angle: EdaAngle) -> Vector2I {
    if angle.as_degrees() == 0.0 {
        return pt;
    }
    let rad = angle.as_radians();
    let s = rad.sin();
    let c = rad.cos();
    let dx = (pt.x - center.x) as f64;
    let dy = (pt.y - center.y) as f64;
    Vector2I::new(
        center.x + (dx * c + dy * s).round() as i32,
        center.y + (-dx * s + dy * c).round() as i32,
    )
}

/// `PAD::GetEffectiveHoleShape`: a fat segment along the slot axis (zero
/// length for round drills).
pub fn pad_hole_shape(pad: &Pad) -> ShapeSegment {
    let drill = pad.padstack.drill.size;
    let pos = pad.pos;
    let orientation = pad.padstack.orientation;

    if drill.x > drill.y {
        let dx = (drill.x - drill.y) / 2;
        let a = rotate_point(Vector2I::new(pos.x - dx, pos.y), pos, orientation);
        let b = rotate_point(Vector2I::new(pos.x + dx, pos.y), pos, orientation);
        ShapeSegment::new(a, b, drill.y)
    } else if drill.y > drill.x {
        let dy = (drill.y - drill.x) / 2;
        let a = rotate_point(Vector2I::new(pos.x, pos.y - dy), pos, orientation);
        let b = rotate_point(Vector2I::new(pos.x, pos.y + dy), pos, orientation);
        ShapeSegment::new(a, b, drill.x)
    } else {
        ShapeSegment::new(pos, pos, drill.x)
    }
}

/// `PCB_VIA::GetEffectiveHoleShape`: zero-length segment of the drill width.
pub fn via_hole_shape(via: &PcbVia) -> ShapeSegment {
    let drill = via.drill_value().unwrap_or(0);
    ShapeSegment::new(via.track.start, via.track.start, drill)
}

// ---------------------------------------------------------------------------
// The snapshot item
// ---------------------------------------------------------------------------

/// Pad-specific metadata.
#[derive(Debug, Clone)]
pub struct PadMeta {
    pub attribute: PadAttrib,
    pub property: PadProp,
    pub number: String,
    pub drill: Vector2I,
    pub is_free: bool,
    pub unconnected_layer_mode: UnconnectedLayerMode,
    pub drill_start: Option<PcbLayerId>,
    pub drill_end: Option<PcbLayerId>,
    /// Whether the pad copper shape equals the drill (NPTH with no annulus)
    /// per copper layer family — `PAD::IsNPTHWithNoCopper` precomputation.
    pub npth_with_no_copper: bool,
    /// `PAD::GetSolderMaskExpansion(layer)` per mask side (front, back).
    pub mask_expansion: (i32, i32),
}

/// Via-specific metadata.
#[derive(Debug, Clone)]
pub struct ViaMeta {
    pub via_type: ViaType,
    pub drill: i32,
    pub unconnected_layer_mode: UnconnectedLayerMode,
    pub drill_start: Option<PcbLayerId>,
    pub drill_end: Option<PcbLayerId>,
    pub mask_expansion: i32,
    pub is_tented_front: bool,
    pub is_tented_back: bool,
}

/// Zone metadata (outline + fills), shared by zone-aware checks.
#[derive(Debug)]
pub struct ZoneMeta {
    /// Index of the zone's [`AdapterItem`].
    pub item_id: usize,
    pub outline: ShapePolySet,
    pub fills: BTreeMap<PcbLayerId, ShapePolySet>,
    pub fill_bboxes: BTreeMap<PcbLayerId, Box2I>,
    pub is_rule_area: bool,
    pub is_teardrop: bool,
    pub priority: u32,
    pub layer_set: Lset,
    pub net_code: i32,
    pub zone_name: String,
    pub bbox: Box2I,
    pub do_not_allow_tracks: bool,
    pub do_not_allow_vias: bool,
    pub do_not_allow_pads: bool,
    pub do_not_allow_zone_fills: bool,
    pub do_not_allow_footprints: bool,
    pub is_filled: bool,
}

/// Footprint metadata.
#[derive(Debug, Clone)]
pub struct FootprintMeta {
    pub uuid: String,
    pub reference: String,
    /// `FOOTPRINT::GetFPIDAsString()` (`lib:footprint`), for footprint
    /// selectors containing a `:`.
    pub fpid: String,
    /// `FOOTPRINT::GetPosition()` — `m_pos`, the placement anchor. This is the
    /// coordinate `RC_ITEM::GetJsonViolation` reports for an affected
    /// footprint (`common/rc_item.cpp:200-206`).
    pub position: Vector2I,
    /// `BOARD_ITEM::GetLayer()` — F.Cu / B.Cu for a footprint.
    pub layer: PcbLayerId,
    /// The footprint as the rule engine sees it (`EvalRules( ..., fpA, fpB,
    /// ... )` in `drc_test_provider_courtyard_clearance.cpp` passes the
    /// FOOTPRINT itself, not one of its children).
    pub drc: DrcItem,
    /// Chained courtyard polygons (`FOOTPRINT::GetCourtyard`).
    pub courtyard_front: ShapePolySet,
    pub courtyard_back: ShapePolySet,
    /// `GetFlags() & MALFORMED_COURTYARDS` — set when `ConvertOutlineToPolygon`
    /// FAILED for either courtyard layer (the footprint draws courtyard
    /// graphics, but they do not form a closed outline).
    pub courtyard_malformed: bool,
    /// The `OUTLINE_ERROR_HANDLER` messages the failed rebuild produced, front
    /// layer then back layer — one `DRCE_MALFORMED_COURTYARD` item each.
    pub courtyard_malformed_errors: Vec<String>,
    /// `FOOTPRINT::IsNetTie()`.
    pub is_net_tie: bool,
    pub allow_solder_mask_bridges: bool,
    /// `MapPadNumbersToNetTieGroups()`: pad number → group index (−1 if the
    /// pad is in no group). Pads not in the map are −1.
    pub net_tie_groups: HashMap<String, i32>,
    /// Item ids of this footprint's pads.
    pub pad_items: Vec<usize>,
}

/// A snapshotted board item with its DRC-relevant geometry.
pub struct AdapterItem {
    pub id: usize,
    pub uuid: String,
    pub kind: KicadT,
    pub layer: PcbLayerId,
    pub layer_set: Lset,
    /// Net code for connected items, −1 otherwise.
    pub net_code: i32,
    pub is_connected: bool,
    pub position: Vector2I,
    pub bbox: Box2I,
    pub parent_fp: Option<usize>,
    pub pad: Option<PadMeta>,
    pub via: Option<ViaMeta>,
    /// Index into [`BoardSnapshot::zones`] when this is a zone.
    pub zone_idx: Option<usize>,
    /// Track endpoints (`PCB_TRACK` only; used for DRCE_TRACKS_CROSSING).
    pub track_seg: Option<(Vector2I, Vector2I)>,
    pub track_width: i32,
    pub is_knockout: bool,
    pub has_hole: bool,
    pub hole: Option<ShapeSegment>,
    /// Per-copper-layer effective shapes (pads/vias; layer-dependent).
    pub shapes_by_layer: BTreeMap<PcbLayerId, Rc<Vec<OwnedShape>>>,
    /// Layer-independent effective shape (everything else; also the
    /// `UNDEFINED_LAYER` answer for pads/vias).
    pub default_shapes: Rc<Vec<OwnedShape>>,
    /// Solder-mask margin for tracks/shapes (`GetSolderMaskExpansion`).
    pub solder_mask_margin: i32,
    pub has_solder_mask: bool,
    /// Source poly outline (PCB_SHAPE POLY shapes), for internal
    /// self-clearance tests.
    pub poly_chain: Option<ShapeLineChain>,
    /// Text-only: `GetTextSize().y` (height) and effective stroke pen width,
    /// for the `text_dims` provider. 0 for non-text items.
    pub text_height: i32,
    pub text_pen_width: i32,
    /// Pre-built engine snapshot for `eval_rules`.
    pub drc: DrcItem,
}

impl AdapterItem {
    /// `GetEffectiveShape( aLayer )` (flash-agnostic; callers handle holes).
    pub fn shape(&self, layer: PcbLayerId) -> &Rc<Vec<OwnedShape>> {
        self.shapes_by_layer.get(&layer).unwrap_or(&self.default_shapes)
    }

    pub fn is_track_like(&self) -> bool {
        matches!(self.kind, KicadT::Trace | KicadT::Arc)
    }

    /// `PAD::FlashLayer` / `PCB_VIA::FlashLayer`. NOTE(kicad parity): the
    /// connectivity-driven branch (`ZLO_FORCE_FLASHED` / connected-on-layer)
    /// is not modeled; conditionally-flashed layers resolve to *not flashed*.
    pub fn flash_layer(&self, layer: PcbLayerId) -> bool {
        if layer == PcbLayerId::UndefinedLayer {
            return true;
        }

        if !self.layer_set.test(layer) {
            return false;
        }

        if !layer.is_copper() {
            return true;
        }

        if let Some(pad) = &self.pad {
            if pad.attribute == PadAttrib::Npth && pad.npth_with_no_copper {
                return false;
            }

            return match pad.unconnected_layer_mode {
                UnconnectedLayerMode::KeepAll => true,
                UnconnectedLayerMode::RemoveExceptStartAndEnd
                | UnconnectedLayerMode::StartEndOnly => {
                    Some(layer) == pad.drill_start || Some(layer) == pad.drill_end
                }
                UnconnectedLayerMode::RemoveAll => false,
            };
        }

        if let Some(via) = &self.via {
            return match via.unconnected_layer_mode {
                UnconnectedLayerMode::KeepAll => true,
                UnconnectedLayerMode::RemoveExceptStartAndEnd
                | UnconnectedLayerMode::StartEndOnly => {
                    Some(layer) == via.drill_start || Some(layer) == via.drill_end
                }
                UnconnectedLayerMode::RemoveAll => false,
            };
        }

        true
    }
}

// ---------------------------------------------------------------------------
// Collision helpers (SHAPE::Collide over shape lists)
// ---------------------------------------------------------------------------

/// `SHAPE::Collide( other, clearance, &actual, &pos )` over two sub-shape
/// lists (compound semantics: minimum actual wins, early-out at 0 only when
/// the caller doesn't need the exact minimum — we always compute the min,
/// matching `collideShapes` with `aActual`).
pub fn collide_shape_lists(
    a: &[OwnedShape],
    b: &[OwnedShape],
    clearance: i32,
) -> Option<(i32, Vector2I)> {
    let mut best: Option<(i32, Vector2I)> = None;

    'outer: for sa in a {
        for sb in b {
            let mut actual = 0;
            let mut pos = Vector2I::default();
            if collide_shapes(
                &sa.as_shape_ref(),
                &sb.as_shape_ref(),
                clearance,
                Some(&mut actual),
                Some(&mut pos),
                None,
            ) {
                let actual = actual.max(0);
                if best.map(|(ba, _)| actual < ba).unwrap_or(true) {
                    best = Some((actual, pos));
                }
                if actual <= 0 {
                    break 'outer;
                }
            }
        }
    }

    best
}

/// Boolean-only collide.
pub fn shape_lists_collide(a: &[OwnedShape], b: &[OwnedShape], clearance: i32) -> bool {
    for sa in a {
        for sb in b {
            if collide_shapes(&sa.as_shape_ref(), &sb.as_shape_ref(), clearance, None, None, None)
            {
                return true;
            }
        }
    }
    false
}

/// Collide a shape list against a poly set (zone fill / outline), with
/// min-actual semantics like `DRC_RTREE::QueryColliding( bbox, shape, … )`.
pub fn collide_shapes_with_polyset(
    shapes: &[OwnedShape],
    poly: &ShapePolySet,
    clearance: i32,
) -> Option<(i32, Vector2I)> {
    let mut best: Option<(i32, Vector2I)> = None;

    for s in shapes {
        let mut actual = 0;
        let mut pos = Vector2I::default();
        if collide_polyset_shape(poly, &s.as_shape_ref(), clearance, Some(&mut actual), Some(&mut pos))
        {
            let actual = actual.max(0);
            if best.map(|(ba, _)| actual < ba).unwrap_or(true) {
                best = Some((actual, pos));
            }
            if actual <= 0 {
                break;
            }
        }
    }

    best
}

/// Point-collide a shape list (`SHAPE::Collide( VECTOR2I, clearance )`).
pub fn shapes_collide_point(shapes: &[OwnedShape], point: Vector2I, clearance: i32) -> bool {
    let pt_circle = kicad_math::shape_circle::ShapeCircle::new(point, 0);
    let pt = OwnedShape::Circle(pt_circle);
    for s in shapes {
        if collide_shapes(&s.as_shape_ref(), &pt.as_shape_ref(), clearance, None, None, None) {
            return true;
        }
    }
    false
}

fn shapes_bbox(shapes: &[OwnedShape]) -> Box2I {
    let mut compound = kicad_math::shape_collisions::ShapeCompound::new();
    for s in shapes {
        compound.add_shape(s.clone());
    }
    compound.bbox(0)
}

/// Margin, in IU, by which [`PadPointIndex`] inflates pad shape boxes. Every
/// shape's point-collide region at clearance 0 already lies inside its
/// `BBox( 0 )`; the 1 mm margin only guards against any shape approximation.
const PAD_POINT_INDEX_SLOP: i64 = 1_000_000;

/// Broad phase for "is there a pad at this point" (`BOARD::GetPad( p, layers )`
/// as the track-angle test uses it): an R-tree of every snapshot pad's
/// bounding box over all of its layer shapes, inflated by
/// [`PAD_POINT_INDEX_SLOP`].
///
/// Perf only: the exhaustive form tested every snapshot item for every track
/// junction. [`PadPointIndex::any_pad_at`] applies exactly that per-pad
/// predicate to the candidates whose box contains the point, and a pad
/// outside every box cannot satisfy it (its shapes, on any layer, lie inside
/// the box), so the answer is the same.
pub struct PadPointIndex {
    snapshot: Rc<BoardSnapshot>,
    tree: rstar::RTree<rstar::primitives::GeomWithData<rstar::primitives::Rectangle<[i64; 2]>, usize>>,
}

impl PadPointIndex {
    pub fn new(snapshot: Rc<BoardSnapshot>) -> Self {
        let mut entries = Vec::new();
        for (id, item) in snapshot.items.iter().enumerate().filter(|(_, it)| it.kind == KicadT::Pad) {
            let mut bbox: Option<Box2I> = None;
            for shapes in std::iter::once(&item.default_shapes).chain(item.shapes_by_layer.values()) {
                if shapes.is_empty() {
                    continue;
                }
                let b = shapes_bbox(shapes);
                bbox = Some(match bbox {
                    Some(mut acc) => *acc.merge(&b),
                    None => b,
                });
            }
            // A pad without shapes never collides with a point.
            let Some(b) = bbox else { continue };
            let (l, r) = (b.get_left() as i64, b.get_right() as i64);
            let (t, btm) = (b.get_top() as i64, b.get_bottom() as i64);
            let s = PAD_POINT_INDEX_SLOP;
            let rect = rstar::primitives::Rectangle::from_corners(
                [l.min(r) - s, t.min(btm) - s],
                [l.max(r) + s, t.max(btm) + s],
            );
            entries.push(rstar::primitives::GeomWithData::new(rect, id));
        }
        PadPointIndex { snapshot, tree: rstar::RTree::bulk_load(entries) }
    }

    /// Is there a pad flashed on `layer` whose `layer` shape collides with
    /// `p` (clearance 0)?
    pub fn any_pad_at(&self, p: Vector2I, layer: PcbLayerId) -> bool {
        let point = rstar::AABB::from_point([p.x as i64, p.y as i64]);
        self.tree.locate_in_envelope_intersecting(point).any(|e| {
            let it = &self.snapshot.items[e.data];
            it.kind == KicadT::Pad
                && it.flash_layer(layer)
                && shapes_collide_point(it.shape(layer), p, 0)
        })
    }
}

// ---------------------------------------------------------------------------
// Per-layer R-tree (DRC_RTREE)
// ---------------------------------------------------------------------------

struct RtreeEntry {
    bbox: rstar::AABB<[i64; 2]>,
    item: usize,
}

impl rstar::RTreeObject for RtreeEntry {
    type Envelope = rstar::AABB<[i64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bbox
    }
}

fn to_aabb(b: &Box2I, inflate: i32) -> rstar::AABB<[i64; 2]> {
    rstar::AABB::from_corners(
        [(b.get_left() as i64) - inflate as i64, (b.get_top() as i64) - inflate as i64],
        [(b.get_right() as i64) + inflate as i64, (b.get_bottom() as i64) + inflate as i64],
    )
}

/// `DRC_RTREE`: one rstar tree per layer; entries carry item bounding boxes.
/// (The C++ inserts one entry per sub-shape; entries here are per item, which
/// yields identical query results with slightly larger candidate sets.)
#[derive(Default)]
pub struct DrcRtree {
    trees: HashMap<PcbLayerId, rstar::RTree<RtreeEntry>>,
}

impl DrcRtree {
    pub fn insert(&mut self, layer: PcbLayerId, bbox: &Box2I, item: usize) {
        self.trees
            .entry(layer)
            .or_default()
            .insert(RtreeEntry { bbox: to_aabb(bbox, 0), item });
    }

    /// All item ids inserted on `layer`, in deterministic (sorted) order
    /// (`DRC_RTREE::OnLayer`).
    pub fn items_on_layer(&self, layer: PcbLayerId) -> Vec<usize> {
        let Some(tree) = self.trees.get(&layer) else {
            return Vec::new();
        };
        let mut ids: Vec<usize> = tree.iter().map(|e| e.item).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Candidate item ids whose bbox (inflated by `clearance`) intersects
    /// `bbox` on `layer`, in deterministic (sorted) order.
    pub fn query(&self, layer: PcbLayerId, bbox: &Box2I, clearance: i32) -> Vec<usize> {
        let Some(tree) = self.trees.get(&layer) else {
            return Vec::new();
        };
        let q = to_aabb(bbox, clearance.max(0));
        let mut ids: Vec<usize> =
            tree.locate_in_envelope_intersecting(q).map(|e| e.item).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

// ---------------------------------------------------------------------------
// The snapshot
// ---------------------------------------------------------------------------

pub struct BoardSnapshot {
    pub items: Vec<AdapterItem>,
    pub zones: Vec<ZoneMeta>,
    pub footprints: Vec<FootprintMeta>,
    /// Item ids of non-rule-area copper zones (`m_DRCCopperZones`).
    pub drc_copper_zones: Vec<usize>,
    /// Item ids of all non-rule-area zones (`m_DRCZones`).
    pub drc_zones: Vec<usize>,
    /// `m_DRCCopperZonesByLayer`.
    pub copper_zones_by_layer: BTreeMap<PcbLayerId, Vec<usize>>,
    /// `LSET::AllCuMask( copper_layer_count )`.
    pub board_copper_layers: Lset,
    pub enabled_layers: Lset,
    /// `BOARD_DESIGN_SETTINGS::GetDRCEpsilon()`.
    pub drc_epsilon: i32,
    /// `m_MaxError`.
    pub max_error: i32,
    /// `m_DRCMaxClearance`.
    pub drc_max_clearance: i32,
    /// `m_DRCMaxPhysicalClearance`.
    pub drc_max_physical_clearance: i32,
    /// `m_SolderMaskMinWidth` / `m_SolderMaskToCopperClearance` /
    /// `m_SolderMaskExpansion`.
    pub solder_mask_min_width: i32,
    pub solder_mask_to_copper_clearance: i32,
    pub solder_mask_expansion: i32,
    /// Board-wide `m_AllowSoldermaskBridgesInFPs`.
    pub allow_soldermask_bridges_in_fps: bool,
    /// Per-layer copper item R-tree (`m_CopperItemRTreeCache`).
    pub copper_tree: DrcRtree,
    /// Net code → net name.
    pub net_names: HashMap<i32, String>,
    /// UUID → item id.
    pub item_by_uuid: HashMap<String, usize>,
    /// Footprint UUID → index into [`BoardSnapshot::footprints`].
    ///
    /// Footprints are NOT pushed into `items` (only their pads / fields /
    /// graphics / zones are), so `item_by_uuid` can never resolve a footprint
    /// UUID. The courtyard and footprint-check providers set FOOTPRINT uuids
    /// on their violations (`drcItem->SetItems( fpA, fpB )`), so the report
    /// resolver needs this second map to give those violations a description
    /// and a position at all.
    pub footprint_by_uuid: HashMap<String, usize>,
    /// `m_IntersectsAreaCache` analogue: (zone item id, item id, layer).
    intersects_area_cache: RefCell<HashMap<(usize, usize, PcbLayerId), bool>>,
    /// Deflated rule-area outlines (`m_DeflatedZoneOutlineCache`).
    deflated_outline_cache: RefCell<HashMap<usize, Rc<ShapePolySet>>>,
    /// Triangulated copies of zone fills (perf only; see
    /// [`BoardSnapshot::collision_fill`]).
    fill_triangulation_cache: RefCell<HashMap<(usize, PcbLayerId), Rc<ShapePolySet>>>,
    /// `intersectsArea` argument → zone indices (perf only; see
    /// [`BoardSnapshot::zones_named`]).
    zones_by_arg_cache: RefCell<HashMap<String, Rc<[usize]>>>,
    /// `m_IntersectsCourtyardCache` analogue (+ selector / bbox indexes); see
    /// [`BoardSnapshot::intersects_courtyard_impl`].
    courtyard_cache: CourtyardCache,
    /// Group UUID → (group name, member uuids).
    pub groups: Vec<(String, Vec<String>)>,
    /// Layer → user-visible name (`BOARD::GetLayerName`).
    pub layer_names: HashMap<PcbLayerId, String>,
    /// `FOOTPRINT::GetNetTieCache` per item id.
    pub net_tie_cache: HashMap<usize, BTreeSet<i32>>,
}

impl BoardSnapshot {
    pub fn item(&self, id: usize) -> &AdapterItem {
        &self.items[id]
    }

    /// `BOARD::GetLayerName`.
    pub fn layer_name(&self, layer: PcbLayerId) -> String {
        self.layer_names
            .get(&layer)
            .cloned()
            .unwrap_or_else(|| kicad_pcb::board::standard_layer_name(layer))
    }

    pub fn net_name(&self, code: i32) -> String {
        if code <= 0 {
            return "<no net>".to_string();
        }
        self.net_names.get(&code).cloned().unwrap_or_else(|| "<no net>".to_string())
    }

    pub fn zone_of(&self, item_id: usize) -> Option<&ZoneMeta> {
        self.items[item_id].zone_idx.map(|z| &self.zones[z])
    }

    /// `FOOTPRINT::IsNetTie` etc. for the parent of `item_id`.
    pub fn parent_footprint(&self, item_id: usize) -> Option<&FootprintMeta> {
        self.items[item_id].parent_fp.map(|f| &self.footprints[f])
    }

    /// `DRC_ENGINE::IsNetTieExclusion`.
    pub fn is_net_tie_exclusion(
        &self,
        track_net_code: i32,
        track_layer: PcbLayerId,
        collision_pos: Vector2I,
        colliding_item: usize,
    ) -> bool {
        let Some(fp_idx) = self.items[colliding_item].parent_fp else {
            return false;
        };
        let fp = &self.footprints[fp_idx];

        if !fp.is_net_tie {
            return false;
        }

        for &pad_id in &fp.pad_items {
            let pad_item = &self.items[pad_id];
            let Some(pad) = &pad_item.pad else { continue };

            let in_group = fp.net_tie_groups.get(&pad.number).copied().unwrap_or(-1) >= 0;

            if in_group && pad_item.net_code == track_net_code {
                let shapes = pad_item.shape(track_layer);
                if shapes_collide_point(shapes, collision_pos, self.drc_epsilon) {
                    return true;
                }
            }
        }

        false
    }

    /// The fill of zone `zone_idx` on `layer` with its triangulation cached,
    /// for polygon collides (`collide_shapes_with_polyset` /
    /// `collide_shapes( PolySet, … )`) that run against the same fill many
    /// times.
    ///
    /// NOTE(kicad parity): KiCad's zone fills always carry their triangulation
    /// (`ZONE_FILLER` / the board loader call `CacheTriangulation()`), so
    /// `SHAPE_POLY_SET::Collide` walks cached triangles. The snapshot stores
    /// fills with the triangulation dropped (`clone_drop_triangulation`), and
    /// `collide_polyset_shape` then re-triangulated the whole fill on every
    /// call for rect / polygon shapes — the dominant cost of the clearance and
    /// solder-mask zone tests. Result-identical: `cache_triangulation( false )`
    /// stores exactly the `build_triangulation( false )` triangles that the
    /// uncached path computes per call (same polygon, same order), and every
    /// other collide path ignores the triangulation. Computed once per (zone,
    /// layer) on first use; the snapshot's fills never change (see
    /// [`BoardSnapshot::intersects_courtyard_impl`]).
    pub fn collision_fill(&self, zone_idx: usize, layer: PcbLayerId) -> Option<Rc<ShapePolySet>> {
        let key = (zone_idx, layer);
        if let Some(f) = self.fill_triangulation_cache.borrow().get(&key) {
            return Some(f.clone());
        }
        let mut fill = self.zones.get(zone_idx)?.fills.get(&layer)?.clone_drop_triangulation();
        fill.cache_triangulation(false);
        let fill = Rc::new(fill);
        self.fill_triangulation_cache.borrow_mut().insert(key, fill.clone());
        Some(fill)
    }

    /// Deflated rule-area outline (`getDeflatedZoneOutline`).
    pub fn deflated_zone_outline(&self, zone_idx: usize) -> Rc<ShapePolySet> {
        if let Some(p) = self.deflated_outline_cache.borrow().get(&zone_idx) {
            return p.clone();
        }
        let mut outline = self.zones[zone_idx].outline.clone_drop_triangulation();
        outline.clear_arcs();
        outline.deflate(self.drc_epsilon, CornerStrategy::AllowAcuteCorners, ARC_LOW_DEF);
        let rc = Rc::new(outline);
        self.deflated_outline_cache.borrow_mut().insert(zone_idx, rc.clone());
        rc
    }

    /// `collidesWithArea( item, layer, ctx, area )` from `pcbexpr_functions.cpp`.
    /// `hole_proxy` mirrors the `HOLE_PROXY` flag path.
    fn collides_with_area(
        &self,
        item_id: usize,
        layer: PcbLayerId,
        zone_idx: usize,
        hole_proxy: bool,
        eval_layer: PcbLayerId,
    ) -> bool {
        let item = &self.items[item_id];
        let area = &self.zones[zone_idx];
        let outline = self.deflated_zone_outline(zone_idx);

        if hole_proxy {
            let Some(hole) = &item.hole else { return false };
            match item.kind {
                KicadT::Pad => {
                    return collide_shapes_with_polyset(
                        std::slice::from_ref(&OwnedShape::Segment(hole.clone())),
                        &outline,
                        0,
                    )
                    .is_some();
                }
                KicadT::Via => {
                    let overlap = item.layer_set & area.layer_set;
                    if overlap.count() > 0
                        && (eval_layer == PcbLayerId::UndefinedLayer || overlap.test(eval_layer))
                    {
                        return collide_shapes_with_polyset(
                            std::slice::from_ref(&OwnedShape::Segment(hole.clone())),
                            &outline,
                            0,
                        )
                        .is_some();
                    }
                    return false;
                }
                _ => return false,
            }
        }

        if item.kind == KicadT::Zone {
            // Zone vs rule area: collide the area outline with the zone fill.
            let Some(zmeta) = self.zone_of(item_id) else { return false };
            if !zmeta.is_filled {
                return false;
            }
            if let Some(fill) = zmeta.fills.get(&layer) {
                // SHAPE_POLY_SET vs SHAPE_POLY_SET collide: any outline
                // segment of one within the other / crossing.
                let mut intersection = ShapePolySet::new();
                intersection.boolean_intersection_of(&outline, fill);
                return !intersection.is_empty();
            }
            return false;
        }

        if !area.layer_set.test(layer) {
            return false;
        }

        collide_shapes_with_polyset(item.shape(layer), &outline, 0).is_some()
    }

    /// Indices of the zones an `intersectsArea` argument names (`searchAreas`:
    /// the zone with that UUID when `arg` sniffs as a KIID, else every zone
    /// whose name matches the `arg` wildcard), in board order. Computed by
    /// that scan once per distinct `arg` and memoized — the zone list of an
    /// immutable snapshot cannot change (see
    /// [`BoardSnapshot::intersects_courtyard_impl`]).
    fn zones_named(&self, arg: &str) -> Rc<[usize]> {
        if let Some(found) = self.zones_by_arg_cache.borrow().get(arg) {
            return found.clone();
        }
        let found: Rc<[usize]> = if Kiid::sniff_test(arg) {
            let target = Kiid::from_string(arg).as_string();
            self.zones
                .iter()
                .enumerate()
                .filter(|(_, z)| self.items[z.item_id].uuid == target)
                .map(|(i, _)| i)
                .collect()
        } else {
            self.zones
                .iter()
                .enumerate()
                .filter(|(_, z)| wildcard_match(arg, &z.zone_name))
                .map(|(i, _)| i)
                .collect()
        };
        self.zones_by_arg_cache.borrow_mut().insert(arg.to_string(), found.clone());
        found
    }

    /// `intersectsAreaFunc` core (`searchAreas` + per-layer cache).
    pub fn intersects_area_impl(
        &self,
        item_id: usize,
        hole_proxy: bool,
        arg: &str,
        eval_layer: PcbLayerId,
    ) -> bool {
        let item = &self.items[item_id];
        let item_bbox = item.bbox;

        let zone_indices = self.zones_named(arg);

        for &zi in zone_indices.iter() {
            let area = &self.zones[zi];

            if area.item_id == item_id {
                continue;
            }

            let common = area.layer_set & item.layer_set;
            if common.count() == 0 {
                continue;
            }

            if !area.bbox.intersects(&item_bbox) {
                continue;
            }

            let test_layers: Vec<PcbLayerId> = if eval_layer != PcbLayerId::UndefinedLayer {
                vec![eval_layer]
            } else {
                common.iter().collect()
            };

            for layer in test_layers {
                let key = (zi, item_id, layer);
                // NOTE: the cache key omits hole_proxy, mirroring the C++
                // (PTR_PTR_LAYER cache keyed on the item pointer; the
                // HOLE_PROXY flag flips on the same pointer). We key holes
                // separately to stay correct.
                let key = if hole_proxy { (zi, usize::MAX - item_id, layer) } else { key };

                let cached = self.intersects_area_cache.borrow().get(&key).copied();
                let collides = match cached {
                    Some(v) => v,
                    None => {
                        let v = self.collides_with_area(item_id, layer, zi, hole_proxy, eval_layer);
                        self.intersects_area_cache.borrow_mut().insert(key, v);
                        v
                    }
                };

                if collides {
                    return true;
                }
            }
        }

        false
    }

    /// `intersectsCourtyard` / `intersectsFrontCourtyard` /
    /// `intersectsBackCourtyard` core: does `items[item_id].shape(layer)`
    /// collide with the front (`side == Some(true)`), back (`Some(false)`) or
    /// either (`None`) courtyard of any footprint whose reference matches the
    /// `arg` wildcard, or whose UUID equals `arg`?
    ///
    /// This computes exactly the predicate of the original per-call loop
    /// (scan every footprint with [`wildcard_match`], then
    /// `collide_shapes_with_polyset( shapes, courtyard, 0 )`), with three
    /// result-identical accelerations:
    /// 1. the `arg` → matching-footprint list is computed once per distinct
    ///    `arg` (by that same scan) and reused;
    /// 2. a bounding-box reject skips the polygon collide when the item's
    ///    shapes and the courtyard are separated by more than
    ///    [`COURTYARD_BBOX_SLOP`] (see [`CourtyardCache::could_collide`] for
    ///    why such pairs can never collide);
    /// 3. collide results are memoized per (item, shape layer, footprint,
    ///    side).
    ///
    /// NOTE(kicad parity): KiCad memoizes the same answer on the board:
    /// `intersectsCourtyardFunc` / `intersectsFrontCourtyardFunc` /
    /// `intersectsBackCourtyardFunc` (`pcbexpr_functions.cpp`) consult
    /// `BOARD::m_IntersectsCourtyardCache` / `m_IntersectsFCourtyardCache` /
    /// `m_IntersectsBCourtyardCache` (keyed `PTR_PTR_CACHE_KEY{ footprint,
    /// item }`) before calling `collidesWithCourtyard`, and the board drops
    /// them whenever it changes. A [`BoardSnapshot`] never changes once a
    /// geometry query can run (it is shared as `Rc<BoardSnapshot>` with the
    /// engine's [`SnapshotGeometry`]; `prepare_drc` finishes every mutation
    /// before wrapping it, and the zone filler / router / pcbr only read it),
    /// so — like `intersects_area_cache` — the memo lives as long as the
    /// snapshot. Our key additionally carries the shape layer, since the item
    /// shape tested is `shape(layer)` of the receiver's evaluation layer.
    pub fn intersects_courtyard_impl(
        &self,
        item_id: usize,
        layer: PcbLayerId,
        arg: &str,
        side: Option<bool>,
    ) -> bool {
        let cache = &self.courtyard_cache;
        let footprints = cache.footprints_for(&self.footprints, arg);
        if footprints.is_empty() {
            return false;
        }

        let test_front = side != Some(false);
        let test_back = side != Some(true);
        let shapes = self.items[item_id].shape(layer);
        let courtyard_bboxes = cache.courtyard_bboxes(&self.footprints);
        let mut item_bbox: Option<Option<IBox>> = None;

        for &fp_idx in footprints.iter() {
            let fp = &self.footprints[fp_idx];

            for (back, enabled, courtyard) in
                [(false, test_front, &fp.courtyard_front), (true, test_back, &fp.courtyard_back)]
            {
                if !enabled || courtyard.is_empty() {
                    continue;
                }

                let item_bb = *item_bbox.get_or_insert_with(|| cache.item_bbox(item_id, layer, shapes));
                if !CourtyardCache::could_collide(item_bb, courtyard_bboxes[fp_idx][back as usize]) {
                    continue;
                }

                let key = (item_id, layer, fp_idx, back);
                let cached = cache.collides.borrow().get(&key).copied();
                let collides = match cached {
                    Some(v) => v,
                    None => {
                        let v = collide_shapes_with_polyset(shapes, courtyard, 0).is_some();
                        cache.collides.borrow_mut().insert(key, v);
                        v
                    }
                };

                if collides {
                    return true;
                }
            }
        }

        false
    }
}

/// `(min_x, min_y, max_x, max_y)`, inclusive, in IU.
type IBox = (i64, i64, i64, i64);

/// Bounding-box slack for the courtyard reject, in IU. The polygon collide
/// used by `intersectsCourtyard` (clearance 0) only reports shapes that touch
/// or overlap the courtyard, except that `SHAPE_POLY_SET::Collide( SEG )`
/// treats a segment whose endpoints lie within 1 IU of the outline as
/// contained (`PointInside( p, aAccuracy = 1 )`); 2 IU covers that plus
/// rounding of that distance.
const COURTYARD_BBOX_SLOP: i64 = 2;

/// Memo tables behind [`BoardSnapshot::intersects_courtyard_impl`]. Interior
/// mutability only; nothing here changes an answer, only how fast it is
/// recomputed.
#[derive(Default)]
struct CourtyardCache {
    /// Selector argument → indices of the footprints it names (reference
    /// wildcard or exact UUID, the predicate of the original scan), in
    /// board order.
    footprints_by_arg: RefCell<HashMap<String, Rc<[usize]>>>,
    /// Per footprint: `[front, back]` courtyard vertex bounding boxes (`None`
    /// for a side without vertices).
    courtyard_bboxes: std::cell::OnceCell<Vec<[Option<IBox>; 2]>>,
    /// (item id, shape layer) → bounding box of `item.shape(layer)`, `None`
    /// when no reject is attempted for it (empty list, or an arc — see
    /// [`CourtyardCache::item_bbox`]).
    item_bboxes: RefCell<HashMap<(usize, PcbLayerId), Option<IBox>>>,
    /// (item id, shape layer, footprint index, back side) → collides.
    collides: RefCell<HashMap<(usize, PcbLayerId, usize, bool), bool>>,
}

impl CourtyardCache {
    fn footprints_for(&self, footprints: &[FootprintMeta], arg: &str) -> Rc<[usize]> {
        if let Some(found) = self.footprints_by_arg.borrow().get(arg) {
            return found.clone();
        }
        let found: Rc<[usize]> = footprints
            .iter()
            .enumerate()
            .filter(|(_, fp)| wildcard_match(arg, &fp.reference) || fp.uuid == arg)
            .map(|(i, _)| i)
            .collect();
        self.footprints_by_arg.borrow_mut().insert(arg.to_string(), found.clone());
        found
    }

    fn courtyard_bboxes(&self, footprints: &[FootprintMeta]) -> &[[Option<IBox>; 2]] {
        self.courtyard_bboxes.get_or_init(|| {
            footprints
                .iter()
                .map(|fp| [poly_vertex_bbox(&fp.courtyard_front), poly_vertex_bbox(&fp.courtyard_back)])
                .collect()
        })
    }

    /// Union of per-shape boxes that each cover everything the courtyard
    /// collide (`collide_shapes_with_polyset( shapes, courtyard, 0 )`) can
    /// report for that shape:
    /// * segment / circle: `SHAPE_POLY_SET::Collide( SEG | VECTOR2I,
    ///   width / 2 | radius )` hits only polygon points at a distance below
    ///   `|width / 2|` / `|radius|` (box: endpoints / centre inflated by that)
    ///   or with distance 0 (touching, or contained with 1 IU accuracy —
    ///   [`COURTYARD_BBOX_SLOP`]);
    /// * rect / simple polygon / line chain: the triangle loop of
    ///   `collide_polyset_shape`, whose own exact pre-filter skips every
    ///   courtyard triangle whose box is separated from the shape's
    ///   rect box / vertex box — the boxes used here;
    /// * arc: no such argument (its collide approximates it), so an item
    ///   with an arc (or an empty chain) gets no reject at all (`None`).
    fn item_bbox(&self, item_id: usize, layer: PcbLayerId, shapes: &[OwnedShape]) -> Option<IBox> {
        use kicad_math::shape_line_chain::LineChainBase;

        fn chain_box(c: &dyn LineChainBase) -> Option<IBox> {
            let mut bb: Option<IBox> = None;
            for i in 0..c.get_point_count() {
                let p = c.get_point(i as i32);
                bb = Some(merge_point(bb, p.x as i64, p.y as i64));
            }
            bb
        }

        fn shape_box(s: &OwnedShape) -> Option<IBox> {
            match s {
                OwnedShape::Segment(sg) => {
                    let (a, b) = (sg.get_seg().a, sg.get_seg().b);
                    let h = (sg.get_width() as i64).abs() / 2 + 1;
                    let (x0, x1) = ((a.x as i64).min(b.x as i64), (a.x as i64).max(b.x as i64));
                    let (y0, y1) = ((a.y as i64).min(b.y as i64), (a.y as i64).max(b.y as i64));
                    Some((x0 - h, y0 - h, x1 + h, y1 + h))
                }
                OwnedShape::Circle(c) => {
                    let (o, r) = (c.get_center(), (c.get_radius() as i64).abs());
                    Some((o.x as i64 - r, o.y as i64 - r, o.x as i64 + r, o.y as i64 + r))
                }
                OwnedShape::Rect(r) => {
                    let b = r.bbox(0);
                    let (l, rt) = (b.get_left() as i64, b.get_right() as i64);
                    let (t, bt) = (b.get_top() as i64, b.get_bottom() as i64);
                    Some((l.min(rt), t.min(bt), l.max(rt), t.max(bt)))
                }
                OwnedShape::Simple(sp) => chain_box(sp),
                OwnedShape::LineChain(lc) => chain_box(lc),
                OwnedShape::Arc(_) => None,
            }
        }

        let key = (item_id, layer);
        if let Some(bb) = self.item_bboxes.borrow().get(&key) {
            return *bb;
        }
        let mut bb: Option<IBox> = None;
        for s in shapes {
            let Some(sb) = shape_box(s) else {
                bb = None;
                break;
            };
            bb = Some(match bb {
                None => sb,
                Some(a) => (a.0.min(sb.0), a.1.min(sb.1), a.2.max(sb.2), a.3.max(sb.3)),
            });
        }
        self.item_bboxes.borrow_mut().insert(key, bb);
        bb
    }

    /// `false` only when both boxes are known and separated by more than
    /// [`COURTYARD_BBOX_SLOP`] along some axis.
    fn could_collide(item: Option<IBox>, courtyard: Option<IBox>) -> bool {
        let (Some(a), Some(b)) = (item, courtyard) else { return true };
        let s = COURTYARD_BBOX_SLOP;
        !(a.0 - s > b.2 || b.0 > a.2 + s || a.1 - s > b.3 || b.1 > a.3 + s)
    }
}

/// Bounding box of every vertex of every outline and hole of `poly`.
fn poly_vertex_bbox(poly: &ShapePolySet) -> Option<IBox> {
    let mut bb: Option<IBox> = None;
    for i in 0..poly.outline_count() {
        for chain in poly.polygon(i) {
            for p in chain.cpoints() {
                bb = Some(merge_point(bb, p.x as i64, p.y as i64));
            }
        }
    }
    bb
}

fn merge_point(bb: Option<IBox>, x: i64, y: i64) -> IBox {
    match bb {
        None => (x, y, x, y),
        Some(a) => (a.0.min(x), a.1.min(y), a.2.max(x), a.3.max(y)),
    }
}

// ---------------------------------------------------------------------------
// Snapshot construction
// ---------------------------------------------------------------------------

fn lset_copper(lset: Lset, board_copper: Lset) -> Lset {
    lset & board_copper
}

/// Builder options.
#[derive(Default)]
pub struct SnapshotOptions {
    /// Net → effective netclass name (from [`resolve_netclasses`]).
    pub netclass_by_net: HashMap<String, String>,
    /// Composite netclass name → constituents.
    pub netclass_constituents: HashMap<String, Vec<String>>,
}

impl BoardSnapshot {
    pub fn build(board: &Board, options: &SnapshotOptions) -> BoardSnapshot {
        BoardSnapshot::build_with_settings(board, &board.design_settings, options)
    }

    /// [`BoardSnapshot::build`] with `bds` standing in for
    /// `board.design_settings`: every design-settings read of the build goes
    /// through `bds`, the board supplies everything else. Lets [`prepare_drc`]
    /// overlay the project's rule minimums on a copy of the settings alone
    /// instead of on a copy of the whole board (zone fills included).
    pub fn build_with_settings(
        board: &Board,
        bds: &kicad_pcb::board_design_settings::BoardDesignSettings,
        options: &SnapshotOptions,
    ) -> BoardSnapshot {
        let board_copper = Lset::all_cu_mask(bds.copper_layer_count());

        let mut snap = BoardSnapshot {
            items: Vec::new(),
            zones: Vec::new(),
            footprints: Vec::new(),
            drc_copper_zones: Vec::new(),
            drc_zones: Vec::new(),
            copper_zones_by_layer: BTreeMap::new(),
            board_copper_layers: board_copper,
            enabled_layers: bds.enabled_layers(),
            drc_epsilon: DRC_EPSILON,
            max_error: bds.max_error,
            drc_max_clearance: 0,
            drc_max_physical_clearance: 0,
            solder_mask_min_width: bds.solder_mask_min_width,
            solder_mask_to_copper_clearance: bds.solder_mask_to_copper_clearance,
            solder_mask_expansion: bds.solder_mask_expansion,
            allow_soldermask_bridges_in_fps: bds.allow_soldermask_bridges_in_fps,
            copper_tree: DrcRtree::default(),
            net_names: HashMap::new(),
            item_by_uuid: HashMap::new(),
            footprint_by_uuid: HashMap::new(),
            intersects_area_cache: RefCell::new(HashMap::new()),
            deflated_outline_cache: RefCell::new(HashMap::new()),
            fill_triangulation_cache: RefCell::new(HashMap::new()),
            zones_by_arg_cache: RefCell::new(HashMap::new()),
            courtyard_cache: CourtyardCache::default(),
            groups: Vec::new(),
            layer_names: board
                .layers
                .keys()
                .map(|&l| (l, board.layer_name(l)))
                .collect(),
            net_tie_cache: HashMap::new(),
        };

        for net in board.net_info.iter() {
            snap.net_names.insert(net.net_code, net.net_name.clone());
        }

        // Groups (memberOfGroup support).
        for group in &board.groups {
            snap.groups.push((
                group.name.clone(),
                group.members.iter().map(|k| k.as_string()).collect(),
            ));
        }

        // Tracks / arcs / vias.
        for track in &board.tracks {
            match track {
                TrackItem::Track(t) => {
                    let shapes = track_effective_shape(t).shapes().to_vec();
                    let bbox = shapes_bbox(&shapes);
                    snap.push_item(AdapterItemBuilder {
                        uuid: t.item.uuid.as_string(),
                        kind: KicadT::Trace,
                        layer: t.item.layer,
                        layer_set: Lset::from_layers(&[t.item.layer]),
                        net_code: t.connected.net_code,
                        is_connected: true,
                        position: t.start,
                        bbox,
                        default_shapes: shapes,
                        track_seg: Some((t.start, t.end)),
                        track_width: t.width,
                        solder_mask_margin: t.solder_mask_margin.unwrap_or(0),
                        has_solder_mask: t.has_solder_mask,
                        ..Default::default()
                    });
                }
                TrackItem::Arc(a) => {
                    let shapes = arc_effective_shape(a).shapes().to_vec();
                    let bbox = shapes_bbox(&shapes);
                    snap.push_item(AdapterItemBuilder {
                        uuid: a.track.item.uuid.as_string(),
                        kind: KicadT::Arc,
                        layer: a.track.item.layer,
                        layer_set: Lset::from_layers(&[a.track.item.layer]),
                        net_code: a.track.connected.net_code,
                        is_connected: true,
                        position: a.track.start,
                        bbox,
                        default_shapes: shapes,
                        track_width: a.track.width,
                        solder_mask_margin: a.track.solder_mask_margin.unwrap_or(0),
                        has_solder_mask: a.track.has_solder_mask,
                        ..Default::default()
                    });
                }
                TrackItem::Via(v) => {
                    snap.push_via(v, board_copper, (bds.tent_vias_front, bds.tent_vias_back));
                }
            }
        }

        // Footprints: pads + graphics + zones.
        for fp in &board.footprints {
            let fp_idx = snap.footprints.len();
            let net_tie_groups = map_pad_numbers_to_net_tie_groups(fp);
            snap.footprints.push(FootprintMeta {
                uuid: fp.item.uuid.as_string(),
                reference: fp.reference().to_string(),
                fpid: fp.fpid.format(),
                position: fp.pos,
                layer: fp.item.layer,
                drc: footprint_drc_item(fp),
                courtyard_front: ShapePolySet::new(),
                courtyard_back: ShapePolySet::new(),
                courtyard_malformed: false,
                courtyard_malformed_errors: Vec::new(),
                is_net_tie: !fp.net_tie_pad_groups.is_empty(),
                allow_solder_mask_bridges: fp.allow_solder_mask_bridges(),
                net_tie_groups,
                pad_items: Vec::new(),
            });

            for pad in &fp.pads {
                let id = snap.push_pad(pad, fp, fp_idx, board_copper, bds.solder_mask_expansion);
                snap.footprints[fp_idx].pad_items.push(id);
            }

            for field in &fp.fields {
                snap.push_text(&field.text, Some(fp_idx), KicadT::Field);
            }

            for item in &fp.drawings {
                snap.push_graphic_item(item, Some(fp_idx));
            }

            for zone in &fp.zones {
                snap.push_zone(zone, Some(fp_idx), board_copper);
            }
        }

        // Board drawings.
        for drawing in &board.drawings {
            snap.push_drawing(drawing);
        }

        // Zones.
        for zone in &board.zones {
            snap.push_zone(zone, None, board_copper);
        }

        // Netclass / netname → DrcItem fixups.
        for item in &mut snap.items {
            if item.is_connected {
                let net_name = snap
                    .net_names
                    .get(&item.net_code)
                    .cloned()
                    .unwrap_or_default();
                let effective = options
                    .netclass_by_net
                    .get(&net_name)
                    .cloned()
                    .unwrap_or_else(|| "Default".to_string());
                let mut names = vec![effective.clone()];
                if let Some(parts) = options.netclass_constituents.get(&effective) {
                    names.extend(parts.iter().cloned());
                }
                item.drc.netclass_names = names;
                item.drc.net_name = Some(net_name);
                item.drc.net_code = Some(item.net_code);
            }
        }

        // m_DRCCopperZones / m_DRCZones / by-layer.
        for (zi, zone) in snap.zones.iter().enumerate() {
            if zone.is_rule_area {
                continue;
            }
            snap.drc_zones.push(zone.item_id);
            let zone_copper = zone.layer_set & board_copper;
            if zone_copper.count() > 0 {
                snap.drc_copper_zones.push(zone.item_id);
                for layer in zone_copper.iter() {
                    snap.copper_zones_by_layer.entry(layer).or_default().push(zone.item_id);
                }
            }
            let _ = zi;
        }

        snap.item_by_uuid =
            snap.items.iter().map(|i| (i.uuid.clone(), i.id)).collect();
        snap.footprint_by_uuid = snap
            .footprints
            .iter()
            .enumerate()
            .map(|(idx, fm)| (fm.uuid.clone(), idx))
            .collect();

        snap.build_net_tie_cache();
        snap.build_courtyard_caches();

        snap
    }

    /// `FOOTPRINT::BuildCourtyardCaches` — the per-footprint F.CrtYd / B.CrtYd
    /// polygon caches the courtyard-clearance provider tests. The outline
    /// chaining itself lives in the free function [`chain_courtyard_shapes`] so
    /// callers that hold a `Footprint` (and no snapshot) build the SAME polygon
    /// — see [`footprint_courtyard`].
    fn build_courtyard_caches(&mut self) {
        for fp_idx in 0..self.footprints.len() {
            self.footprints[fp_idx].courtyard_malformed = false;
            self.footprints[fp_idx].courtyard_malformed_errors.clear();

            for (layer, front) in
                [(PcbLayerId::FCrtYd, true), (PcbLayerId::BCrtYd, false)]
            {
                let shapes = self
                    .items
                    .iter()
                    .filter(|item| {
                        item.parent_fp == Some(fp_idx)
                            && item.kind == KicadT::Shape
                            && item.layer_set.test(layer)
                    })
                    .flat_map(|item| item.default_shapes.iter());
                let built = chain_courtyard_shapes_checked(shapes);

                // NOTE(kicad parity): `FOOTPRINT::BuildCourtyardCaches`
                // (`pcbnew/footprint.cpp:3757`/`:3787`) keeps the polygon only
                // when `ConvertOutlineToPolygon` returns TRUE; on false it
                // leaves the cache as built and raises `MALFORMED_F_COURTYARD`
                // / `MALFORMED_B_COURTYARD`, then the courtyard provider
                // re-runs the build with an `OUTLINE_ERROR_HANDLER` to turn
                // each outline error into a `DRCE_MALFORMED_COURTYARD` item.
                // We collect the handler's messages in the same front-then-back
                // order instead of rebuilding.
                if built.malformed {
                    self.footprints[fp_idx].courtyard_malformed = true;
                    for e in &built.errors {
                        self.footprints[fp_idx]
                            .courtyard_malformed_errors
                            .push(e.message.clone());
                    }
                }

                if front {
                    self.footprints[fp_idx].courtyard_front = built.poly;
                } else {
                    self.footprints[fp_idx].courtyard_back = built.poly;
                }
            }
        }
    }

    /// `FOOTPRINT::BuildNetTieCache`: per-item allowed-net sets for net-tie
    /// footprints, copied onto the items' engine snapshots.
    fn build_net_tie_cache(&mut self) {
        let mut cache: HashMap<usize, BTreeSet<i32>> = HashMap::new();

        for fp in &self.footprints {
            if !fp.is_net_tie {
                continue;
            }

            // Copper graphics of this footprint, per enabled copper layer.
            let fp_first_pad = fp.pad_items.first().copied();
            let fp_idx = fp_first_pad.and_then(|p| self.items[p].parent_fp);
            let shapes: Vec<usize> = self
                .items
                .iter()
                .filter(|i| i.kind == KicadT::Shape && i.parent_fp == fp_idx && fp_idx.is_some())
                .map(|i| i.id)
                .collect();

            for (ii, &pad_id) in fp.pad_items.iter().enumerate() {
                let pad_item = &self.items[pad_id];
                let Some(pad) = &pad_item.pad else { continue };
                let group = fp.net_tie_groups.get(&pad.number).copied().unwrap_or(-1);
                if group < 0 {
                    continue;
                }

                let mut has_nettie = false;

                for &other_id in &fp.pad_items[ii + 1..] {
                    let other_item = &self.items[other_id];
                    let Some(other) = &other_item.pad else { continue };
                    let other_group =
                        fp.net_tie_groups.get(&other.number).copied().unwrap_or(-1);
                    if other_group == group {
                        cache.entry(pad_id).or_default().insert(pad_item.net_code);
                        cache.entry(pad_id).or_default().insert(other_item.net_code);
                        cache.entry(other_id).or_default().insert(other_item.net_code);
                        cache.entry(other_id).or_default().insert(pad_item.net_code);
                        has_nettie = true;
                    }
                }

                if !has_nettie {
                    continue;
                }

                // Graphics touching this pad inherit its allowed-net set.
                for &shape_id in &shapes {
                    let shape_item = &self.items[shape_id];
                    for layer in (shape_item.layer_set
                        & self.enabled_layers
                        & Lset::all_cu())
                    .iter()
                    {
                        let pad_shapes = self.items[pad_id].shape(layer).clone();
                        if shape_lists_collide(&pad_shapes, shape_item.shape(layer), 0) {
                            let pad_nets = cache.get(&pad_id).cloned().unwrap_or_default();
                            cache.entry(shape_id).or_default().extend(pad_nets);
                            break;
                        }
                    }
                }
            }
        }

        for (item_id, nets) in &cache {
            self.items[*item_id].drc.net_tie_allowed_nets =
                Some(nets.iter().copied().collect());
        }
        self.net_tie_cache = cache;
    }

    /// Build the copper-item R-tree (`drc_cache_generator.cpp` `addToCopperTree`)
    /// once `drc_max_clearance` has been computed from the engine.
    pub fn build_copper_tree(&mut self) {
        let board_copper = self.board_copper_layers;
        let mut tree = DrcRtree::default();

        for item in &self.items {
            // Zones are kept out of the copper item tree (they're handled by
            // the zone lists), matching the C++ item type list.
            if item.kind == KicadT::Zone {
                continue;
            }

            let mut copper_layers = lset_copper(item.layer_set, board_copper);

            // Special-case pad holes which pierce all the copper layers.
            if item.kind == KicadT::Pad && item.has_hole {
                copper_layers = board_copper;
            }

            for layer in copper_layers.iter() {
                tree.insert(layer, &item.bbox, item.id);
            }
        }

        self.copper_tree = tree;
    }

    fn push_item(&mut self, b: AdapterItemBuilder) -> usize {
        let id = self.items.len();
        let mut drc = DrcItem {
            kicad_type: Some(b.kind),
            layer: Some(b.layer),
            layer_set: b.layer_set,
            net_code: if b.is_connected { Some(b.net_code) } else { None },
            is_connected: b.is_connected,
            on_copper_layer: (b.layer_set & Lset::all_cu()).count() > 0,
            position: Some((b.position.x, b.position.y)),
            uuid: Some(b.uuid.clone()),
            has_hole: b.hole.is_some(),
            width: if b.track_width > 0 { Some(b.track_width) } else { None },
            ..Default::default()
        };

        if let Some(local) = b.local_clearance {
            drc.local_clearance = Some(local);
            drc.local_clearance_source = b.local_clearance_source;
        }

        if let Some(v) = b.clearance_override {
            // NOTE(kicad parity): only valid (non-zero handled in EvalRules)
            // overrides are carried.
            drc.clearance_override = Some(v);
            drc.clearance_override_source = b.clearance_override_source.clone();
        }

        if let Some(fp_idx) = b.parent_fp {
            drc.parent_footprint_uuid = Some(self.footprints[fp_idx].uuid.clone());
        }

        if let Some(pad) = &b.pad {
            drc.pad_kind = Some(match pad.attribute {
                PadAttrib::Pth => PadKind::Pth,
                PadAttrib::Smd => PadKind::Smd,
                PadAttrib::Conn => PadKind::Conn,
                PadAttrib::Npth => PadKind::Npth,
            });
            drc.name = Some(pad.number.clone());
        }

        if let Some(via) = &b.via {
            drc.via_kind = Some(match via.via_type {
                ViaType::Through | ViaType::NotDefined => ViaKind::Through,
                ViaType::Buried => ViaKind::Buried,
                ViaType::Blind => ViaKind::Blind,
                ViaType::Microvia => ViaKind::Micro,
            });
        }

        if b.is_teardrop {
            drc.is_teardrop = true;
            drc.type_override = Some(KicadT::Trace);
        }

        let item = AdapterItem {
            id,
            uuid: b.uuid,
            kind: b.kind,
            layer: b.layer,
            layer_set: b.layer_set,
            net_code: if b.is_connected { b.net_code } else { -1 },
            is_connected: b.is_connected,
            position: b.position,
            bbox: b.bbox,
            parent_fp: b.parent_fp,
            pad: b.pad,
            via: b.via,
            zone_idx: b.zone_idx,
            track_seg: b.track_seg,
            track_width: b.track_width,
            is_knockout: b.is_knockout,
            has_hole: b.hole.is_some(),
            hole: b.hole,
            shapes_by_layer: b
                .shapes_by_layer
                .into_iter()
                .map(|(k, v)| (k, Rc::new(v)))
                .collect(),
            default_shapes: Rc::new(b.default_shapes),
            solder_mask_margin: b.solder_mask_margin,
            has_solder_mask: b.has_solder_mask,
            poly_chain: b.poly_chain,
            text_height: b.text_height,
            text_pen_width: b.text_pen_width,
            drc,
        };
        self.items.push(item);
        id
    }

    fn push_via(&mut self, v: &PcbVia, board_copper: Lset, tent_defaults: (bool, bool)) {
        // PCB_VIA::GetLayerSet: the copper span between drill start/end plus
        // mask layers when not tented; the data model keeps the padstack
        // layer set empty, so reconstruct the copper span.
        let (start, end) = v.layer_pair();
        let mut layer_set = Lset::new();
        if let (Some(s), Some(e)) = (start, end) {
            let stack = board_copper.cu_stack();
            let si = stack.iter().position(|&l| l == s);
            let ei = stack.iter().position(|&l| l == e);
            if let (Some(mut si), Some(mut ei)) = (si, ei) {
                if si > ei {
                    std::mem::swap(&mut si, &mut ei);
                }
                for &l in &stack[si..=ei] {
                    layer_set.set(l);
                }
            }
        }
        if layer_set.is_empty() {
            layer_set = board_copper;
        }

        let mut shapes_by_layer = BTreeMap::new();
        for layer in (layer_set & board_copper).iter() {
            shapes_by_layer.insert(layer, via_effective_shape(v, layer).shapes().to_vec());
        }
        let default_shapes =
            via_effective_shape(v, start.unwrap_or(PcbLayerId::FCu)).shapes().to_vec();
        let bbox = shapes_bbox(&default_shapes);

        let mask_expansion = v.padstack.front_mask_props.solder_mask_margin.unwrap_or(0);
        // PCB_VIA::IsTented: per-via override, else the board tenting default.
        let tent_front = v.padstack.is_tented(PcbLayerId::FMask).unwrap_or(tent_defaults.0);
        let tent_back = v.padstack.is_tented(PcbLayerId::BMask).unwrap_or(tent_defaults.1);

        // PCB_VIA::GetLayerSet adds the mask layers of untented sides.
        if !tent_front && layer_set.test(PcbLayerId::FCu) {
            layer_set.set(PcbLayerId::FMask);
        }
        if !tent_back && layer_set.test(PcbLayerId::BCu) {
            layer_set.set(PcbLayerId::BMask);
        }

        self.push_item(AdapterItemBuilder {
            uuid: v.track.item.uuid.as_string(),
            kind: KicadT::Via,
            layer: start.unwrap_or(PcbLayerId::FCu),
            layer_set,
            net_code: v.track.connected.net_code,
            is_connected: true,
            position: v.track.start,
            bbox,
            default_shapes,
            shapes_by_layer,
            hole: Some(via_hole_shape(v)),
            via: Some(ViaMeta {
                via_type: v.via_type,
                drill: v.drill_value().unwrap_or(0),
                unconnected_layer_mode: v.padstack.unconnected_layer_mode,
                drill_start: start,
                drill_end: end,
                mask_expansion,
                is_tented_front: tent_front,
                is_tented_back: tent_back,
            }),
            ..Default::default()
        });
    }

    fn push_pad(
        &mut self,
        pad: &Pad,
        fp: &Footprint,
        fp_idx: usize,
        board_copper: Lset,
        board_mask_expansion: i32,
    ) -> usize {
        let mut shapes_by_layer = BTreeMap::new();
        for layer in (pad.padstack.layer_set & board_copper).iter() {
            shapes_by_layer.insert(layer, pad_effective_shape(pad, layer).shapes().to_vec());
        }
        let default_shapes = pad_effective_shape(pad, PcbLayerId::FCu).shapes().to_vec();
        let mut bbox = shapes_bbox(&default_shapes);

        let hole = if pad.has_hole() { Some(pad_hole_shape(pad)) } else { None };
        if let Some(h) = &hole {
            bbox.merge(&h.bbox(0));
        }

        // PAD::IsNPTHWithNoCopper.
        let mut npth_no_copper = false;
        if pad.attribute == PadAttrib::Npth {
            let mut has_copper = false;
            for layer in pad.padstack.unique_layers() {
                let shape = pad.padstack.shape(layer);
                let size = pad.padstack.size(layer);
                match shape {
                    PadShape::Circle => {
                        if size.x > pad.padstack.drill.size.x {
                            has_copper = true;
                        }
                    }
                    PadShape::Oval => {
                        if size.x > pad.padstack.drill.size.x
                            || size.y > pad.padstack.drill.size.y
                        {
                            has_copper = true;
                        }
                    }
                    _ => has_copper = true,
                }
            }
            npth_no_copper = !has_copper;
        }

        // PAD::GetSolderMaskExpansion: pad-local margin else footprint else
        // board default.
        let pad_margin = pad.padstack.front_mask_props.solder_mask_margin;
        let margin = pad_margin.or(fp.solder_mask_margin).unwrap_or(board_mask_expansion);

        self.push_item(AdapterItemBuilder {
            uuid: pad.item.uuid.as_string(),
            kind: KicadT::Pad,
            layer: pad.item.layer,
            layer_set: pad.padstack.layer_set,
            net_code: pad.connected.net_code,
            is_connected: true,
            position: pad.pos,
            bbox,
            default_shapes,
            shapes_by_layer,
            hole,
            parent_fp: Some(fp_idx),
            local_clearance: pad.local_clearance(),
            local_clearance_source: "pad",
            clearance_override: pad.local_clearance().or(fp.clearance),
            clearance_override_source: if pad.local_clearance().is_some() {
                "pad".to_string()
            } else {
                format!("footprint {}", fp.reference())
            },
            pad: Some(PadMeta {
                attribute: pad.attribute,
                property: pad.property,
                number: pad.number.clone(),
                drill: pad.padstack.drill.size,
                is_free: false,
                unconnected_layer_mode: pad.padstack.unconnected_layer_mode,
                drill_start: pad.padstack.drill.start.or(Some(PcbLayerId::FCu)),
                drill_end: pad.padstack.drill.end.or(Some(PcbLayerId::BCu)),
                npth_with_no_copper: npth_no_copper,
                mask_expansion: (margin, margin),
            }),
            ..Default::default()
        })
    }

    fn push_graphic_item(&mut self, item: &FootprintGraphicItem, fp_idx: Option<usize>) {
        match item {
            FootprintGraphicItem::Shape(s) => self.push_shape(s, fp_idx),
            FootprintGraphicItem::Text(t) => self.push_text(t, fp_idx, KicadT::Text),
            FootprintGraphicItem::Textbox(tb) => {
                self.push_text(&textbox_as_text(tb), fp_idx, KicadT::TextBox)
            }
            // Dimensions / tables / barcodes / images: not snapshotted (see
            // module docs).
            _ => {}
        }
    }

    fn push_drawing(&mut self, drawing: &BoardDrawingItem) {
        match drawing {
            BoardDrawingItem::Shape(s) => self.push_shape(s, None),
            BoardDrawingItem::Text(t) => self.push_text(t, None, KicadT::Text),
            BoardDrawingItem::Textbox(tb) => {
                self.push_text(&textbox_as_text(tb), None, KicadT::TextBox)
            }
            _ => {}
        }
    }

    fn push_shape(&mut self, s: &PcbShape, fp_idx: Option<usize>) {
        let shapes = pcb_shape_collision_shapes(s);
        if shapes.is_empty() {
            return;
        }
        let bbox = shapes_bbox(&shapes);

        // The raw poly outline / arc, used by the physical-clearance
        // internal-self-clearance test (which runs on the source geometry
        // regardless of fill).
        let poly_chain = (s.shape.shape == kicad_eda::eda_shape::ShapeT::Poly
            && s.shape.poly.outline_count() > 0)
            .then(|| s.shape.poly.outline(0).clone());

        self.push_item(AdapterItemBuilder {
            uuid: s.item.uuid.as_string(),
            kind: KicadT::Shape,
            layer: s.item.layer,
            layer_set: Lset::from_layers(&[s.item.layer]),
            net_code: s.connected.net_code,
            // PCB_SHAPE::IsConnected: only *board-level* copper shapes are
            // connectable; footprint graphics are not.
            is_connected: fp_idx.is_none()
                && (Lset::from_layers(&[s.item.layer]) & Lset::all_cu()).count() > 0,
            position: s.shape.start,
            bbox,
            default_shapes: shapes,
            parent_fp: fp_idx,
            solder_mask_margin: s.solder_mask_margin.unwrap_or(0),
            has_solder_mask: s.has_solder_mask,
            track_width: s.shape.stroke.width.max(0),
            poly_chain,
            ..Default::default()
        });
    }

    fn push_text(&mut self, t: &PcbText, fp_idx: Option<usize>, kind: KicadT) {
        if !t.text.visible {
            return;
        }
        let shapes = text_effective_shapes(t);
        if shapes.is_empty() {
            return;
        }
        let bbox = shapes_bbox(&shapes);
        self.push_item(AdapterItemBuilder {
            uuid: t.item.uuid.as_string(),
            kind,
            layer: t.item.layer,
            layer_set: Lset::from_layers(&[t.item.layer]),
            position: t.text.pos,
            bbox,
            default_shapes: shapes,
            parent_fp: fp_idx,
            is_knockout: t.item.is_knockout,
            // `GetTextSize().y` and `GetEffectiveTextPenWidth()` (default pen 0).
            text_height: t.text.attrs.size.y,
            text_pen_width: t.text.get_effective_text_pen_width(0),
            ..Default::default()
        });
    }

    fn push_zone(&mut self, zone: &Zone, fp_idx: Option<usize>, _board_copper: Lset) {
        let mut fills = BTreeMap::new();
        let mut fill_bboxes = BTreeMap::new();
        for (layer, fill) in &zone.filled_polys_list {
            let mut f = fill.clone_drop_triangulation();
            f.clear_arcs();
            let bb = f.bbox(0);
            fills.insert(*layer, f);
            fill_bboxes.insert(*layer, bb);
        }

        let mut outline = zone.poly.clone_drop_triangulation();
        outline.clear_arcs();
        let mut bbox = outline.bbox(0);
        for bb in fill_bboxes.values() {
            bbox.merge(bb);
        }

        let position = if outline.outline_count() > 0 && outline.outline(0).point_count() > 0 {
            outline.outline(0).cpoints()[0]
        } else {
            Vector2I::new(0, 0)
        };

        let zone_idx = self.zones.len();

        let id = self.push_item(AdapterItemBuilder {
            uuid: zone.item.uuid.as_string(),
            kind: KicadT::Zone,
            layer: zone.layer_set.iter().next().unwrap_or(PcbLayerId::UndefinedLayer),
            layer_set: zone.layer_set,
            net_code: zone.connected.net_code,
            is_connected: !zone.is_rule_area,
            position,
            bbox,
            zone_idx: Some(zone_idx),
            parent_fp: fp_idx,
            is_teardrop: zone.is_teardrop_area(),
            local_clearance: (!zone.is_rule_area).then_some(zone.zone_clearance),
            local_clearance_source: "zone",
            ..Default::default()
        });

        self.zones.push(ZoneMeta {
            item_id: id,
            outline,
            fills,
            fill_bboxes,
            is_rule_area: zone.is_rule_area,
            is_teardrop: zone.is_teardrop_area(),
            priority: zone.priority,
            layer_set: zone.layer_set,
            net_code: zone.connected.net_code,
            zone_name: zone.zone_name.clone(),
            bbox,
            do_not_allow_tracks: zone.do_not_allow_tracks,
            do_not_allow_vias: zone.do_not_allow_vias,
            do_not_allow_pads: zone.do_not_allow_pads,
            do_not_allow_zone_fills: zone.do_not_allow_zone_fills,
            do_not_allow_footprints: zone.do_not_allow_footprints,
            is_filled: zone.is_filled,
        });
    }

    /// Keepout descriptors for `DrcEngine::load_keepout_rules`.
    pub fn keepout_zone_infos(&self) -> Vec<KeepoutZoneInfo> {
        let mut out = Vec::new();
        for zone in &self.zones {
            if !zone.is_rule_area {
                continue;
            }
            let has_keepouts = zone.do_not_allow_tracks
                || zone.do_not_allow_vias
                || zone.do_not_allow_pads
                || zone.do_not_allow_zone_fills
                || zone.do_not_allow_footprints;
            if !has_keepouts {
                continue;
            }
            let item = &self.items[zone.item_id];
            let parent_ref = item
                .parent_fp
                .map(|f| self.footprints[f].reference.clone());
            out.push(KeepoutZoneInfo {
                uuid: item.uuid.clone(),
                name: zone.zone_name.clone(),
                parent_reference: parent_ref,
                layer_set: zone.layer_set,
                do_not_allow_tracks: zone.do_not_allow_tracks,
                do_not_allow_vias: zone.do_not_allow_vias,
                do_not_allow_pads: zone.do_not_allow_pads,
                do_not_allow_zone_fills: zone.do_not_allow_zone_fills,
                do_not_allow_footprints: zone.do_not_allow_footprints,
            });
        }
        out
    }
}

/// `PCB_SHAPE::MakeEffectiveShapes` with fill awareness (the
/// `kicad-connectivity` effective shape treats rect/poly as always filled,
/// which is fine for connectivity overlap but wrong for clearance distances).
pub fn pcb_shape_collision_shapes(s: &PcbShape) -> Vec<OwnedShape> {
    use kicad_eda::eda_shape::ShapeT;

    let width = s.shape.stroke.width.max(0);
    let filled = s.shape.is_filled();
    let mut out: Vec<OwnedShape> = Vec::new();

    fn push_boundary(out: &mut Vec<OwnedShape>, pts: &[Vector2I], closed: bool, width: i32) {
        if pts.len() < 2 {
            return;
        }
        let n = if closed { pts.len() } else { pts.len() - 1 };
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            out.push(OwnedShape::Segment(ShapeSegment::new(a, b, width)));
        }
    }

    match s.shape.shape {
        ShapeT::Segment => {
            out.push(OwnedShape::Segment(ShapeSegment::new(s.shape.start, s.shape.end, width)));
        }
        ShapeT::Circle => {
            let r = s.shape.get_radius();
            let center = s.shape.get_center();
            if filled {
                out.push(OwnedShape::Circle(kicad_math::shape_circle::ShapeCircle::new(
                    center,
                    r + width / 2,
                )));
            } else {
                // `EDA_SHAPE::makeEffectiveShapes` CIRCLE (unfilled):
                //   new SHAPE_ARC( getCenter(), GetEnd(), ANGLE_360, width )
                // i.e. a single full-circle thick arc, NOT a faceted ring. The
                // previous 36-gon fat-segment approximation's round caps over-reach
                // the true circle, producing silk false-positives on sub-micron
                // near-misses (e.g. the R24 silk circle vs the J2 reference text on
                // the trail-cam board reported a phantom silk_overlap). Mirroring
                // the arc exactly makes the analytic `ShapeArc::collide_seg` match
                // KiCad's `SHAPE_ARC::Collide`.
                out.push(OwnedShape::Arc(kicad_math::shape_arc::ShapeArc::from_center_start_angle(
                    center,
                    s.shape.end,
                    kicad_math::eda_angle::ANGLE_360,
                    width,
                )));
            }
        }
        ShapeT::Arc => {
            let mid = s.shape.get_arc_mid();
            out.push(OwnedShape::Arc(kicad_math::shape_arc::ShapeArc::from_three_points(
                s.shape.start,
                mid,
                s.shape.end,
                width,
            )));
        }
        ShapeT::Rectangle => {
            let p0 = s.shape.start;
            let p1 = s.shape.end;
            let corners = [
                Vector2I::new(p0.x, p0.y),
                Vector2I::new(p1.x, p0.y),
                Vector2I::new(p1.x, p1.y),
                Vector2I::new(p0.x, p1.y),
            ];
            if filled {
                let chain = ShapeLineChain::from_points(&corners, true);
                out.push(OwnedShape::Simple(kicad_math::shape_simple::ShapeSimple::from_chain(
                    &chain,
                )));
            }
            if !filled || width > 0 {
                push_boundary(&mut out, &corners, true, width);
            }
        }
        ShapeT::Poly => {
            for oi in 0..s.shape.poly.outline_count() {
                let chain = s.shape.poly.outline(oi);
                let pts = chain.cpoints().to_vec();
                if filled && pts.len() >= 3 {
                    let c = ShapeLineChain::from_points(&pts, true);
                    out.push(OwnedShape::Simple(
                        kicad_math::shape_simple::ShapeSimple::from_chain(&c),
                    ));
                }
                if !filled || width > 0 {
                    push_boundary(&mut out, &pts, true, width);
                }
            }
        }
        _ => {
            // Bezier and friends: degenerate fallback (NOTE(kicad parity):
            // bezier copper shapes are absent from the DRC corpus).
            out.push(OwnedShape::Segment(ShapeSegment::new(s.shape.start, s.shape.end, width)));
        }
    }

    out
}

/// `FOOTPRINT::MapPadNumbersToNetTieGroups`.
pub fn map_pad_numbers_to_net_tie_groups(fp: &Footprint) -> HashMap<String, i32> {
    let mut map = HashMap::new();
    for pad in &fp.pads {
        map.insert(pad.number.clone(), -1);
    }
    for (idx, group) in fp.net_tie_pad_groups.iter().enumerate() {
        for number in group.split(',') {
            let number = number.trim();
            if !number.is_empty() {
                map.insert(number.to_string(), idx as i32);
            }
        }
    }
    map
}

fn textbox_as_text(tb: &kicad_pcb::pcb_textbox::PcbTextbox) -> PcbText {
    PcbText { item: tb.shape.item.clone(), text: tb.text.clone(), render_cache: None }
}

struct AdapterItemBuilder {
    uuid: String,
    kind: KicadT,
    layer: PcbLayerId,
    layer_set: Lset,
    net_code: i32,
    is_connected: bool,
    position: Vector2I,
    bbox: Box2I,
    parent_fp: Option<usize>,
    pad: Option<PadMeta>,
    via: Option<ViaMeta>,
    zone_idx: Option<usize>,
    track_seg: Option<(Vector2I, Vector2I)>,
    track_width: i32,
    is_knockout: bool,
    is_teardrop: bool,
    local_clearance: Option<i32>,
    local_clearance_source: &'static str,
    clearance_override: Option<i32>,
    clearance_override_source: String,
    poly_chain: Option<ShapeLineChain>,
    hole: Option<ShapeSegment>,
    default_shapes: Vec<OwnedShape>,
    shapes_by_layer: BTreeMap<PcbLayerId, Vec<OwnedShape>>,
    solder_mask_margin: i32,
    has_solder_mask: bool,
    text_height: i32,
    text_pen_width: i32,
}

impl Default for AdapterItemBuilder {
    fn default() -> Self {
        AdapterItemBuilder {
            uuid: String::new(),
            kind: KicadT::Shape,
            layer: PcbLayerId::FCu,
            layer_set: Lset::new(),
            net_code: 0,
            is_connected: false,
            position: Vector2I::new(0, 0),
            bbox: Box2I::default(),
            parent_fp: None,
            pad: None,
            via: None,
            zone_idx: None,
            track_seg: None,
            track_width: 0,
            is_knockout: false,
            is_teardrop: false,
            local_clearance: None,
            local_clearance_source: "",
            clearance_override: None,
            clearance_override_source: String::new(),
            poly_chain: None,
            hole: None,
            default_shapes: Vec::new(),
            shapes_by_layer: BTreeMap::new(),
            solder_mask_margin: 0,
            has_solder_mask: false,
            text_height: 0,
            text_pen_width: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// GeometryProvider implementation
// ---------------------------------------------------------------------------

/// The geometry provider installed on the engine, backed by the snapshot.
pub struct SnapshotGeometry {
    pub snapshot: Rc<BoardSnapshot>,
}

impl GeometryProvider for SnapshotGeometry {
    fn intersects_area(&self, item: Option<&DrcItem>, arg: &str) -> bool {
        let Some(item) = item else { return false };
        let Some(uuid) = item.uuid.as_deref() else { return false };
        let Some(&id) = self.snapshot.item_by_uuid.get(uuid) else {
            return false;
        };
        let layer = item.layer.unwrap_or(PcbLayerId::UndefinedLayer);
        // The HOLE_PROXY flag is carried on the snapshot via `is_hole_proxy`.
        self.snapshot.intersects_area_impl(id, item.is_hole_proxy, arg, layer)
    }

    fn enclosed_by_area(&self, item: Option<&DrcItem>, arg: &str) -> bool {
        // Approximation of `enclosedByAreaFunc`: item shape minus the area
        // outline must be empty.
        let Some(item) = item else { return false };
        let Some(uuid) = item.uuid.as_deref() else { return false };
        let Some(&id) = self.snapshot.item_by_uuid.get(uuid) else {
            return false;
        };
        let snap = &self.snapshot;
        let it = &snap.items[id];

        // The KIID sniff / normalisation depends on `arg` only: once per call.
        let kiid_target = Kiid::sniff_test(arg).then(|| Kiid::from_string(arg).as_string());
        for (zi, zone) in snap.zones.iter().enumerate() {
            let zitem = &snap.items[zone.item_id];
            let matches = match &kiid_target {
                Some(target) => zitem.uuid == *target,
                None => wildcard_match(arg, &zone.zone_name),
            };
            if !matches || zone.item_id == id {
                continue;
            }
            if (zone.layer_set & it.layer_set).count() == 0 {
                continue;
            }
            if !zone.bbox.intersects(&it.bbox) {
                continue;
            }

            // Build the item polygon from its effective shapes and subtract
            // the zone outline.
            let layer = it.layer;
            let mut item_poly = ShapePolySet::new();
            for s in it.shape(layer).iter() {
                append_shape_to_polyset(&mut item_poly, s, 0);
            }
            if item_poly.is_empty() {
                continue;
            }
            item_poly.boolean_subtract(&snap.zones[zi].outline);
            if item_poly.is_empty() {
                return true;
            }
        }
        false
    }

    fn intersects_courtyard(
        &self,
        item: Option<&DrcItem>,
        arg: &str,
        side: Option<bool>,
    ) -> bool {
        let Some(item) = item else { return false };
        let Some(uuid) = item.uuid.as_deref() else { return false };
        let Some(&id) = self.snapshot.item_by_uuid.get(uuid) else {
            return false;
        };
        let layer = item.layer.unwrap_or(PcbLayerId::UndefinedLayer);
        self.snapshot.intersects_courtyard_impl(id, layer, arg, side)
    }

    fn member_of_footprint(&self, item: Option<&DrcItem>, arg: &str) -> bool {
        // `item->GetParentFootprint()`: a footprint's own parent is the board,
        // so a FOOTPRINT receiver never matches its own reference.
        let Some(fp_uuid) = item.and_then(|i| i.parent_footprint_uuid.as_deref()) else {
            return false;
        };
        let Some(&fp_idx) = self.snapshot.footprint_by_uuid.get(fp_uuid) else {
            return false;
        };
        test_footprint_selector(&self.snapshot.footprints[fp_idx], arg)
    }

    fn member_of_group(&self, item: Option<&DrcItem>, arg: &str) -> bool {
        let Some(item) = item else { return false };
        let Some(uuid) = item.uuid.as_deref() else { return false };
        for (name, members) in &self.snapshot.groups {
            if wildcard_match(arg, name) && members.iter().any(|m| m == uuid) {
                return true;
            }
        }
        false
    }
}

/// `testFootprintSelector` (`pcbexpr_functions.cpp`): a `${CLASS:name}`
/// directive matches a footprint whose component class contains `name`;
/// otherwise the selector is a `wxString::Matches` wildcard (case-sensitive,
/// `*` / `?`) against the reference, or — when it contains a `:` — against
/// the `lib:footprint` FPID.
pub fn test_footprint_selector(fp: &FootprintMeta, selector: &str) -> bool {
    if selector.is_empty() {
        return false;
    }
    if selector.starts_with('$')
        && selector.ends_with('}')
        && selector.to_uppercase().starts_with("${CLASS:")
    {
        // `aSelector.Mid( 8, aSelector.Length() - 9 )`.
        let name = &selector[8..selector.len() - 1];
        // NOTE(kicad parity): a `${CLASS:…}` selector that does not match is
        // NOT retried as a reference wildcard (the C++ `if / else if` chain).
        return fp.drc.component_class_names.iter().any(|c| c == name);
    }
    if wildcard_match(selector, &fp.reference) {
        return true;
    }
    selector.contains(':') && wildcard_match(selector, &fp.fpid)
}

/// Append a single collision shape to a poly set (the
/// `TransformShapeToPolygon` analogue used by sliver / mask accumulation),
/// unioning it in immediately.
pub fn append_shape_to_polyset(poly: &mut ShapePolySet, shape: &OwnedShape, clearance: i32) {
    shape_to_polysets(shape, clearance, &mut |p| poly.boolean_add(p));
}

/// `TransformShapeToPolygon` proper: append the shape's outline(s) WITHOUT a
/// boolean, leaving overlaps for one `Simplify()` at the end (what the C++
/// accumulation loops do). Unioning item by item into a growing polygon is
/// quadratic on a large board.
pub fn append_shape_outlines(poly: &mut ShapePolySet, shape: &OwnedShape, clearance: i32) {
    shape_to_polysets(shape, clearance, &mut |p| poly.append_set(p));
}

fn shape_to_polysets(shape: &OwnedShape, clearance: i32, sink: &mut dyn FnMut(&ShapePolySet)) {
    match shape {
        OwnedShape::Circle(c) => {
            let r = c.get_radius() + clearance;
            let center = c.get_center();
            let steps = 32;
            let mut pts = Vec::with_capacity(steps);
            for k in 0..steps {
                let ang = (k as f64) * std::f64::consts::TAU / (steps as f64);
                pts.push(Vector2I::new(
                    center.x + ((r as f64) * ang.cos()).round() as i32,
                    center.y + ((r as f64) * ang.sin()).round() as i32,
                ));
            }
            let chain = ShapeLineChain::from_points(&pts, true);
            sink(&polyset_from_chain(&chain));
        }
        OwnedShape::Segment(s) => {
            let seg = s.get_seg();
            let w = s.get_width() / 2 + clearance;
            sink(&segment_hull(seg.a, seg.b, w));
        }
        OwnedShape::Arc(a) => {
            // Approximate the arc with its polyline and hull each segment.
            let pts = a.convert_to_polyline(ARC_LOW_DEF, None);
            let w = a.get_width() / 2 + clearance;
            for pair in pts.windows(2) {
                sink(&segment_hull(pair[0], pair[1], w));
            }
        }
        OwnedShape::Simple(s) => {
            let mut p = polyset_from_chain(s.vertices());
            if clearance > 0 {
                p.inflate(clearance, CornerStrategy::RoundAllCorners, ARC_LOW_DEF, false);
            }
            sink(&p);
        }
        OwnedShape::LineChain(c) => {
            if c.is_closed() {
                sink(&polyset_from_chain(c));
            } else {
                for i in 0..c.segment_count() {
                    let seg = c.segment(i);
                    sink(&segment_hull(seg.a, seg.b, clearance.max(1)));
                }
            }
        }
        OwnedShape::Rect(r) => {
            let bb = r.bbox(clearance);
            let pts = [
                Vector2I::new(bb.get_left(), bb.get_top()),
                Vector2I::new(bb.get_right(), bb.get_top()),
                Vector2I::new(bb.get_right(), bb.get_bottom()),
                Vector2I::new(bb.get_left(), bb.get_bottom()),
            ];
            let chain = ShapeLineChain::from_points(&pts, true);
            sink(&polyset_from_chain(&chain));
        }
    }
}

fn polyset_from_chain(chain: &ShapeLineChain) -> ShapePolySet {
    let mut closed = chain.clone();
    closed.set_closed(true);
    let mut p = ShapePolySet::new();
    p.add_outline(&closed);
    p
}

/// Octagonal hull of a fat segment (KiCad `TransformOvalToPolygon`
/// approximation; 16-gon ends).
fn segment_hull(a: Vector2I, b: Vector2I, half_width: i32) -> ShapePolySet {
    let mut out = ShapePolySet::new();
    if half_width <= 0 {
        if a != b {
            // Degenerate: zero-width line; skip (no copper).
        }
        return out;
    }

    let dir = Vector2I::new(b.x - a.x, b.y - a.y);
    let len = ((dir.x as f64).hypot(dir.y as f64)).max(1e-9);
    let (ux, uy) = (dir.x as f64 / len, dir.y as f64 / len);
    let r = half_width as f64;

    let steps = 8;
    let mut pts: Vec<Vector2I> = Vec::with_capacity(2 * (steps + 1));

    // Semi-circle around b (from +90° to -90° relative to dir).
    let base_angle = uy.atan2(ux);
    for k in 0..=steps {
        let ang = base_angle + std::f64::consts::FRAC_PI_2
            - (k as f64) * std::f64::consts::PI / steps as f64;
        pts.push(Vector2I::new(
            b.x + (r * ang.cos()).round() as i32,
            b.y + (r * ang.sin()).round() as i32,
        ));
    }
    // Semi-circle around a.
    for k in 0..=steps {
        let ang = base_angle - std::f64::consts::FRAC_PI_2
            - (k as f64) * std::f64::consts::PI / steps as f64;
        pts.push(Vector2I::new(
            a.x + (r * ang.cos()).round() as i32,
            a.y + (r * ang.sin()).round() as i32,
        ));
    }

    let chain = ShapeLineChain::from_points(&pts, true);
    out.add_outline(&chain);
    out
}

// ---------------------------------------------------------------------------
// Engine assembly helper
// ---------------------------------------------------------------------------

/// Compute `QueryWorstConstraint` over the compiled rules (max of min values).
pub fn worst_constraint_min(
    engine: &DrcEngine,
    constraint_type: crate::drc_rule::DrcConstraintType,
    unconditional_only: bool,
) -> Option<i32> {
    let mut worst = None;
    for rule in engine.rules() {
        if unconditional_only && rule.condition.as_ref().map(|c| !c.expression().is_empty()).unwrap_or(false)
        {
            continue;
        }
        for c in &rule.constraints {
            if c.constraint_type == constraint_type && c.value.has_min() {
                let v = c.value.min();
                if worst.map(|w| v > w).unwrap_or(true) {
                    worst = Some(v);
                }
            }
        }
    }
    worst
}

// ---------------------------------------------------------------------------
// One-stop DRC assembly (the host-side glue `DRC_TOOL` / `kicad-cli` perform)
// ---------------------------------------------------------------------------

/// Everything a provider run needs: the compiled engine, the board snapshot
/// (with geometry provider installed) and the mutable run state.
pub struct PreparedDrc {
    pub engine: DrcEngine,
    pub snapshot: Rc<BoardSnapshot>,
    pub state: Rc<RefCell<RunState>>,
    /// Project DRC exclusions as (settings_key, uuid list).
    pub exclusions: Vec<(String, Vec<String>)>,
}

/// Assemble the DRC engine + snapshot for a loaded board: implicit rules
/// (board setup / netclass / keepout), optional custom rules, project
/// severities, the geometry provider, `m_DRCMaxClearance` /
/// `m_DRCMaxPhysicalClearance`, and the copper item R-tree.
///
/// `project_json` is the parsed `.kicad_pro` document (or `None`);
/// `dru_text` the `.kicad_dru` rules source (or `None`).
/// Apply the `.kicad_pro` `board.design_settings.rules.*` values onto the
/// board design settings (the C++ loads `BOARD_DESIGN_SETTINGS` from the
/// project JSON; the `.kicad_pcb` `(setup …)` block doesn't carry the DRC
/// minimums).
pub fn apply_project_design_settings(
    bds: &mut kicad_pcb::board_design_settings::BoardDesignSettings,
    project_json: &serde_json::Value,
) {
    let rules = project_json.pointer("/board/design_settings/rules");
    let Some(rules) = rules.and_then(|v| v.as_object()) else { return };

    let mm = |key: &str| -> Option<i32> {
        rules.get(key).and_then(|v| v.as_f64()).map(|mm| (mm * 1e6).round() as i32)
    };

    if let Some(v) = mm("min_clearance") {
        bds.min_clearance = v;
    }
    if let Some(v) = mm("min_connection") {
        bds.min_conn = v;
    }
    if let Some(v) = mm("min_copper_edge_clearance") {
        bds.copper_edge_clearance = v;
    }
    if let Some(v) = mm("min_hole_clearance") {
        bds.hole_clearance = v;
    }
    if let Some(v) = mm("min_hole_to_hole") {
        bds.hole_to_hole_min = v;
    }
    if let Some(v) = mm("min_microvia_diameter") {
        bds.micro_vias_min_size = v;
    }
    if let Some(v) = mm("min_microvia_drill") {
        bds.micro_vias_min_drill = v;
    }
    if let Some(v) = mm("min_silk_clearance") {
        bds.silk_clearance = v;
    }
    if let Some(v) = mm("min_text_height") {
        bds.min_silk_text_height = v;
    }
    if let Some(v) = mm("min_text_thickness") {
        bds.min_silk_text_thickness = v;
    }
    if let Some(v) = mm("min_through_hole_diameter") {
        bds.min_through_drill = v;
    }
    if let Some(v) = mm("min_track_width") {
        bds.track_min_width = v;
    }
    if let Some(v) = mm("min_via_annular_width") {
        bds.vias_min_annular_width = v;
    }
    if let Some(v) = mm("min_via_diameter") {
        bds.vias_min_size = v;
    }
    if let Some(v) = rules.get("min_resolved_spokes").and_then(|v| v.as_i64()) {
        bds.min_resolved_spokes = v as i32;
    }

    // solder_mask_clearance / solder_mask_min_width live under
    // board.design_settings directly in newer files; keep the pcb (setup)
    // values when absent.
    if let Some(v) = project_json
        .pointer("/board/design_settings/rules/solder_mask_clearance")
        .and_then(|v| v.as_f64())
    {
        bds.solder_mask_expansion = (v * 1e6).round() as i32;
    }
    if let Some(v) = project_json
        .pointer("/board/design_settings/rules/solder_mask_min_width")
        .and_then(|v| v.as_f64())
    {
        bds.solder_mask_min_width = (v * 1e6).round() as i32;
    }
}

pub fn prepare_drc(
    board: &Board,
    project_json: Option<&serde_json::Value>,
    dru_text: Option<&str>,
    report_all_track_errors: bool,
) -> Result<PreparedDrc, Vec<String>> {
    // The project file carries the design-settings rule minimums. They are
    // overlaid on a copy of the design settings alone: everything below reads
    // the settings through `bds` (the snapshot via `build_with_settings`) and
    // the board itself only for its items, so cloning the whole board — zone
    // fills included — just to change its settings is unnecessary.
    let bds_storage;
    let bds = if let Some(doc) = project_json {
        let mut settings = board.design_settings.clone();
        apply_project_design_settings(&mut settings, doc);
        bds_storage = settings;
        &bds_storage
    } else {
        &board.design_settings
    };

    // Net classes from the project file.
    let mut options = SnapshotOptions::default();
    let mut netclass_infos: Vec<NetClassInfo> = Vec::new();

    if let Some(doc) = project_json {
        let mut net_settings =
            kicad_settings::net_settings::NetSettings::new("net_settings");
        let mut parent = kicad_settings::json_settings::JsonSettings::new(
            "project",
            kicad_settings::SettingsLoc::Project,
            3,
        );
        parent.internals_mut().set_doc(doc.clone());
        net_settings.load_from_parent(&parent);

        let net_names: Vec<String> =
            board.net_info.iter().map(|n| n.net_name.clone()).collect();
        let resolved = resolve_netclasses(&net_settings, &net_names);
        netclass_infos = resolved.infos;
        options.netclass_by_net = resolved.by_net;
        options.netclass_constituents = resolved.constituents;
    } else {
        netclass_infos.push(NetClassInfo {
            name: "Default".to_string(),
            clearance: Some(bds.min_clearance),
            ..Default::default()
        });
    }

    let mut snapshot = BoardSnapshot::build_with_settings(board, bds, &options);

    // Engine assembly: implicit rules, then netclass, then keepouts, then the
    // custom rules file (later rules win — `DRC_ENGINE::InitEngine` order).
    let mut engine = DrcEngine::new();
    engine.load_implicit_rules(bds);
    engine.load_netclass_rules(bds, &netclass_infos);
    engine.load_keepout_rules(&snapshot.keepout_zone_infos());

    if let Some(text) = dru_text {
        let mut parser = crate::drc_rule_parser::DrcRulesParser::new(text, "rules");
        let mut reporter = crate::drc_rule_parser::Reporter::default();
        match parser.parse(&mut reporter) {
            Ok(rules) => {
                // NOTE(kicad parity): `DRC_ENGINE::loadRules` parses with the
                // engine's log reporter, which is null outside the rule editor,
                // so any `reportError` throws and `InitEngine` aborts the run.
                // The parser here always records into a reporter; promote its
                // errors back to a hard failure so a broken rule file is never
                // silently treated as an empty one.
                let errors = reporter.error_messages();
                if !errors.is_empty() {
                    return Err(errors);
                }
                for rule in rules {
                    engine.add_rule(rule);
                }
            }
            Err(e) => return Err(vec![format!("rules: {e}")]),
        }
    }

    engine.compile_rules()?;

    // m_DRCMaxClearance (`BOARD::GetMaxClearanceValue` + cache generator).
    //
    // KiCad parity: `GetMaxClearanceValue` starts from
    // `GetBiggestClearanceValue`, whose seed is the *bare*
    // `std::max( m_MinClearance, m_HoleClearance )` (board_design_settings.cpp:
    // GetBiggestClearanceValue) BEFORE it folds in the worst-constraint maxima.
    // The port previously omitted that seed, so a board whose only clearance
    // floor is `m_MinClearance` (no netclass / rule carrying it) computed
    // drc_max_clearance == 0, the copper-clearance provider short-circuited
    // ("No Clearance constraints found. Tests not run."), and the board minimum
    // clearance was never enforced. Seeding it here mirrors KiCad and lets the
    // existing EvalRules floor (`min_clearance`) actually fire.
    let mut largest = bds
        .min_clearance
        .max(bds.hole_clearance)
        .max(worst_constraint_min(&engine, crate::drc_rule::DrcConstraintType::Clearance, false).unwrap_or(0))
        .max(
            worst_constraint_min(
                &engine,
                crate::drc_rule::DrcConstraintType::HoleClearance,
                false,
            )
            .unwrap_or(0),
        );
    for zone in &board.zones {
        largest = largest.max(zone.zone_clearance);
    }
    snapshot.drc_max_clearance = largest.min(i32::MAX / 3);

    // m_DRCMaxPhysicalClearance (`drc_cache_generator.cpp`): unconditional
    // constraints first; conditional ones only when user-defined physical
    // rules exist (barcodes are not modeled).
    let phys = worst_constraint_min(
        &engine,
        crate::drc_rule::DrcConstraintType::PhysicalClearance,
        true,
    )
    .unwrap_or(0)
    .max(
        worst_constraint_min(
            &engine,
            crate::drc_rule::DrcConstraintType::PhysicalHoleClearance,
            true,
        )
        .unwrap_or(0),
    );
    let mut phys = phys;
    if phys <= 0 {
        let conditional = worst_constraint_min(
            &engine,
            crate::drc_rule::DrcConstraintType::PhysicalClearance,
            false,
        )
        .unwrap_or(0)
        .max(
            worst_constraint_min(
                &engine,
                crate::drc_rule::DrcConstraintType::PhysicalHoleClearance,
                false,
            )
            .unwrap_or(0),
        );
        let has_user_physical = engine.rules().iter().any(|rule| {
            !rule.is_implicit()
                && rule.constraints.iter().any(|c| {
                    matches!(
                        c.constraint_type,
                        crate::drc_rule::DrcConstraintType::PhysicalClearance
                            | crate::drc_rule::DrcConstraintType::PhysicalHoleClearance
                    )
                })
        });
        if conditional > 0 && has_user_physical {
            phys = conditional;
        }
    }
    snapshot.drc_max_physical_clearance = phys.min(i32::MAX / 3);

    snapshot.build_copper_tree();

    let snapshot = Rc::new(snapshot);
    engine.set_geometry_provider(Rc::new(SnapshotGeometry { snapshot: snapshot.clone() }));

    let mut severities = default_severities();
    let mut exclusions = Vec::new();
    if let Some(doc) = project_json {
        apply_project_severities(&mut severities, doc);
        exclusions = project_exclusions(doc);
    }

    let state = Rc::new(RefCell::new(RunState::new(severities, report_all_track_errors)));

    Ok(PreparedDrc { engine, snapshot, state, exclusions })
}

// ---------------------------------------------------------------------------
// Tier A provider input builders
// ---------------------------------------------------------------------------
//
// The dimensional / text providers (`drc_test_provider_{track_width,
// track_segment_length,via_diameter,hole_size,annular_width,track_angle,
// text_dims,text_mirroring,misc}.cpp`) consume owned per-item input vectors
// rather than the geometry snapshot. They are constructible from pure board
// geometry: this section ports each provider's `Run()` board iteration into a
// builder that emits the corresponding input vector, reusing the snapshot's
// pre-built `DrcItem`s (so netclass / type / via-kind resolution matches the
// clearance family) keyed by item UUID.

use crate::providers::annular_width::{
    PadAnnularInput, PadLayerInput, ViaAnnularInput, ViaLayerInput,
};
use crate::providers::hole_size::{PadHoleInput, ViaHoleInput};
use crate::providers::misc::DisabledLayerItemInput;
use crate::providers::text_dims::TextInput;
use crate::providers::text_mirroring::TextMirrorInput;
use crate::providers::track_angle::AngleTrackInput;
use crate::providers::track_segment_length::SegmentInput;
use crate::providers::track_width::TrackInput;
use crate::providers::via_diameter::ViaInput;

/// All Tier A provider input vectors, built from one board + snapshot pass.
#[derive(Default)]
pub struct TierAInputs {
    pub tracks: Vec<TrackInput>,
    pub segments: Vec<SegmentInput>,
    pub vias_diameter: Vec<ViaInput>,
    pub pad_holes: Vec<PadHoleInput>,
    pub via_holes: Vec<ViaHoleInput>,
    pub via_annular: Vec<ViaAnnularInput>,
    pub pad_annular: Vec<PadAnnularInput>,
    pub texts: Vec<TextInput>,
    pub text_mirror: Vec<TextMirrorInput>,
    pub angle_tracks: Vec<AngleTrackInput>,
    pub disabled_layer_items: Vec<DisabledLayerItemInput>,
}

/// `LSET( { F_Cu, F_SilkS, F_Mask, F_Fab } )` / `{ B_*, ... }` — the text
/// layers `text_mirroring` and `text_dims` iterate (`forEachGeometryItem`).
fn is_text_mirror_layer(layer: PcbLayerId) -> bool {
    matches!(
        layer,
        PcbLayerId::FCu
            | PcbLayerId::FSilkS
            | PcbLayerId::FMask
            | PcbLayerId::FFab
            | PcbLayerId::BCu
            | PcbLayerId::BSilkS
            | PcbLayerId::BMask
            | PcbLayerId::BFab
    )
}

/// `getPadAnnulusPts` fast-path eligibility (`calcEffort`): zero offset on the
/// layer plus a simple shape (circle / oval / rect / roundrect, or a chamfered
/// rect with ratio ≤ 0.30).
fn pad_fast_path_eligible(pad: &Pad, layer: PcbLayerId) -> bool {
    if pad.padstack.copper_layer(layer).shape.offset != Vector2I::new(0, 0) {
        return false;
    }
    match pad.padstack.shape(layer) {
        PadShape::Circle | PadShape::Oval | PadShape::Rectangle | PadShape::Roundrect => true,
        PadShape::ChamferedRect => {
            pad.padstack.copper_layer(layer).shape.chamfered_rect_ratio <= 0.30
        }
        _ => false,
    }
}

/// `PCB_TRACK::GetLength()` (straight Euclidean length).
fn track_seg_length(start: Vector2I, end: Vector2I) -> i32 {
    let dx = (end.x - start.x) as f64;
    let dy = (end.y - start.y) as f64;
    dx.hypot(dy).round() as i32
}

/// `PCB_ARC::GetLength()` (arc length through the three points).
fn arc_length(start: Vector2I, mid: Vector2I, end: Vector2I, width: i32) -> i32 {
    let arc = kicad_math::shape_arc::ShapeArc::from_three_points(start, mid, end, width.max(0));
    arc.get_length().round() as i32
}

impl BoardSnapshot {
    fn drc_for_uuid(&self, uuid: &str) -> DrcItem {
        self.item_by_uuid
            .get(uuid)
            .map(|&id| self.items[id].drc.clone())
            .unwrap_or_default()
    }
}

/// Build every Tier A provider's input vector from the board + the geometry
/// snapshot (ports the `Run()` board iteration of each dimensional/text
/// provider; geometry comes from the board, constraint context from the
/// snapshot's `DrcItem`s).
pub fn build_tier_a_inputs(board: &Board, snapshot: &BoardSnapshot) -> TierAInputs {
    let mut out = TierAInputs::default();

    // --- tracks / arcs / vias (board->Tracks()) --------------------------
    for track in &board.tracks {
        match track {
            TrackItem::Track(t) => {
                let uuid = t.item.uuid.as_string();
                let item = snapshot.drc_for_uuid(&uuid);
                out.tracks.push(TrackInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    layer: t.item.layer,
                    width: t.width,
                });
                out.segments.push(SegmentInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    layer: t.item.layer,
                    length: track_seg_length(t.start, t.end),
                });
                out.angle_tracks.push(AngleTrackInput {
                    item,
                    uuid,
                    layer: t.item.layer,
                    start: t.start,
                    end: t.end,
                    connected: Vec::new(),
                });
            }
            TrackItem::Arc(a) => {
                let uuid = a.track.item.uuid.as_string();
                let item = snapshot.drc_for_uuid(&uuid);
                out.tracks.push(TrackInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    layer: a.track.item.layer,
                    width: a.track.width,
                });
                out.segments.push(SegmentInput {
                    item,
                    uuid,
                    layer: a.track.item.layer,
                    length: arc_length(a.track.start, a.mid, a.track.end, a.track.width),
                });
            }
            TrackItem::Via(v) => {
                let uuid = v.track.item.uuid.as_string();
                let item = snapshot.drc_for_uuid(&uuid);
                let drill = v.drill_value().unwrap_or(0);
                let via_kind = match v.via_type {
                    ViaType::Microvia => ViaKind::Micro,
                    ViaType::Blind => ViaKind::Blind,
                    ViaType::Buried => ViaKind::Buried,
                    ViaType::Through | ViaType::NotDefined => ViaKind::Through,
                };

                // via_diameter: GetWidth(ALL_LAYERS).
                out.vias_diameter.push(ViaInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    width: v.width(kicad_pcb::padstack::ALL_LAYERS),
                });

                // hole_size: GetDrillValue().
                out.via_holes.push(ViaHoleInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    drill,
                    via_kind,
                });

                // annular_width: per unique padstack layer, ptA/ptB from
                // (drill/2, width(layer)/2).
                let layers: Vec<ViaLayerInput> = v
                    .padstack
                    .unique_layers()
                    .into_iter()
                    .map(|layer| ViaLayerInput { layer, width: v.width(layer) })
                    .collect();
                out.via_annular.push(ViaAnnularInput {
                    item,
                    uuid,
                    position: v.track.start,
                    drill,
                    layers,
                });
            }
        }
    }

    // track_angle connectivity: two straight traces are "connected" when they
    // share an endpoint (the C++ `connectivity->GetConnectedTracks`). Index by
    // endpoint so the per-track neighbour list mirrors the connectivity set.
    {
        let mut by_point: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (idx, t) in out.angle_tracks.iter().enumerate() {
            by_point.entry((t.start.x, t.start.y)).or_default().push(idx);
            by_point.entry((t.end.x, t.end.y)).or_default().push(idx);
        }
        let neighbours: Vec<Vec<usize>> = out
            .angle_tracks
            .iter()
            .enumerate()
            .map(|(idx, t)| {
                let mut set: BTreeSet<usize> = BTreeSet::new();
                for key in [(t.start.x, t.start.y), (t.end.x, t.end.y)] {
                    if let Some(list) = by_point.get(&key) {
                        for &other in list {
                            if other != idx {
                                set.insert(other);
                            }
                        }
                    }
                }
                set.into_iter().collect()
            })
            .collect();
        for (idx, n) in neighbours.into_iter().enumerate() {
            out.angle_tracks[idx].connected = n;
        }
    }

    // --- pads (footprint->Pads()) ----------------------------------------
    for fp in &board.footprints {
        for pad in &fp.pads {
            let uuid = pad.item.uuid.as_string();
            let item = snapshot.drc_for_uuid(&uuid);

            // hole_size: every pad with a drill (holeMinor==0 skip is in the
            // provider).
            if pad.has_hole() {
                out.pad_holes.push(PadHoleInput {
                    item: item.clone(),
                    uuid: uuid.clone(),
                    drill_x: pad.padstack.drill.size.x,
                    drill_y: pad.padstack.drill.size.y,
                });
            }

            // annular_width: PTH pads with a hole only.
            if pad.has_hole() && pad.attribute == PadAttrib::Pth {
                let layers: Vec<PadLayerInput> = pad
                    .padstack
                    .unique_layers()
                    .into_iter()
                    .filter(|l| l.is_copper() || *l == kicad_pcb::padstack::ALL_LAYERS)
                    .map(|layer| {
                        let size = pad.padstack.size(layer);
                        let eligible = pad_fast_path_eligible(pad, layer);
                        let zero_offset =
                            pad.padstack.copper_layer(layer).shape.offset == Vector2I::new(0, 0);
                        PadLayerInput {
                            layer,
                            zero_offset,
                            fast_path_eligible: eligible,
                            size_x: size.x,
                            size_y: size.y,
                            drill_x: pad.padstack.drill.size.x,
                            drill_y: pad.padstack.drill.size.y,
                            // The slow path (custom shapes / same-number copper
                            // aggregation) is a documented host-supplied gap; we
                            // only emit the fast-path points.
                            slow_path_points: None,
                        }
                    })
                    .collect();
                out.pad_annular.push(PadAnnularInput {
                    item,
                    uuid,
                    position: pad.pos,
                    orientation_deg: pad.padstack.orientation.as_degrees(),
                    layers,
                });
            }
        }
    }

    // --- texts (forEachGeometryItem over field/text/textbox) -------------
    // text_dims iterates all-layers; text_mirroring only the top/bottom text
    // layers. Build both from the snapshot's text items (fields/texts/boxes).
    for item in &snapshot.items {
        if !matches!(item.kind, KicadT::Field | KicadT::Text | KicadT::TextBox) {
            continue;
        }
        let drc = item.drc.clone();
        // The snapshot only pushes *visible* texts (`push_text` early-outs on
        // !visible), so `visible` is always true here.
        out.texts.push(TextInput {
            item: drc,
            uuid: item.uuid.clone(),
            layer: item.layer,
            visible: true,
            height: text_height_iu(snapshot, item),
            pen_width: text_pen_width_iu(snapshot, item),
            is_outline_font: false,
            outline_font_collapsed: None,
        });
    }

    // text_mirroring needs the mirror flag + layer enabled/visible; pull from
    // the raw board texts (the snapshot doesn't carry the mirror flag).
    let mut push_mirror = |t: &PcbText| {
        if !is_text_mirror_layer(t.item.layer) {
            return;
        }
        let layer = t.item.layer;
        out.text_mirror.push(TextMirrorInput {
            uuid: t.item.uuid.as_string(),
            layer,
            mirrored: t.text.attrs.mirrored,
            visible: t.text.visible,
            layer_enabled: board.design_settings.is_layer_enabled(layer),
            layer_visible: board
                .layers
                .get(&layer)
                .map(|l| l.visible)
                .unwrap_or(true),
        });
    };
    for fp in &board.footprints {
        for field in &fp.fields {
            push_mirror(&field.text);
        }
        for d in &fp.drawings {
            match d {
                FootprintGraphicItem::Text(t) => push_mirror(t),
                FootprintGraphicItem::Textbox(tb) => push_mirror(&textbox_as_text(tb)),
                _ => {}
            }
        }
    }
    for d in &board.drawings {
        match d {
            BoardDrawingItem::Text(t) => push_mirror(t),
            BoardDrawingItem::Textbox(tb) => push_mirror(&textbox_as_text(tb)),
            _ => {}
        }
    }

    // --- misc::testDisabledLayers (forEachGeometryItem over basic items) --
    for item in &snapshot.items {
        match item.kind {
            KicadT::Pad => {
                out.disabled_layer_items.push(DisabledLayerItemInput {
                    item: item.drc.clone(),
                    uuid: item.uuid.clone(),
                    layer: Some(item.layer),
                    via_layer_pair: None,
                    layer_set: item.layer_set,
                    layer_name: standard_layer_name_fn,
                });
            }
            KicadT::Via => {
                let pair = item
                    .via
                    .as_ref()
                    .and_then(|v| match (v.drill_start, v.drill_end) {
                        (Some(s), Some(e)) => Some((s, e)),
                        _ => None,
                    });
                out.disabled_layer_items.push(DisabledLayerItemInput {
                    item: item.drc.clone(),
                    uuid: item.uuid.clone(),
                    layer: Some(item.layer),
                    via_layer_pair: pair,
                    layer_set: item.layer_set,
                    layer_name: standard_layer_name_fn,
                });
            }
            KicadT::Zone => { /* footprint zones get top/bottom/inner — skipped */ }
            KicadT::Trace | KicadT::Arc | KicadT::Shape | KicadT::Text | KicadT::Field
            | KicadT::TextBox => {
                out.disabled_layer_items.push(DisabledLayerItemInput {
                    item: item.drc.clone(),
                    uuid: item.uuid.clone(),
                    layer: Some(item.layer),
                    via_layer_pair: None,
                    layer_set: item.layer_set,
                    layer_name: standard_layer_name_fn,
                });
            }
            _ => {}
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Tier B provider input builders
// ---------------------------------------------------------------------------
//
// Tier B is the providers whose inputs need a model helper ported or reuse
// existing snapshot geometry (vs. Tier A's pure per-item board geometry):
//
//   * `footprint_checks`  — ports `FOOTPRINT::CheckFootprintAttributes /
//     CheckPads / CheckNetTies / CheckNetTiePadGroups` (the host collects their
//     callback findings into `Vec<FootprintFinding>`);
//   * `courtyard_clearance` — reuses the snapshot's chained courtyard polygons
//     (`FootprintMeta::courtyard_{front,back}`) for the missing/malformed
//     branches and the host-computed poly-vs-poly overlap / hole-in-courtyard
//     results;
//   * `matched_length` / `diff_pair_coupling` — rule-driven; the constraints
//     come from the engine's matched-length / diff-pair rules (no-ops when no
//     such rule exists).
//
// `zone_connections` (`STARVED_THERMAL`) needs the zone filler's
// inheritance-aware resolution + refilled fill geometry, which lives in
// `kicad-zone-filler` (a *downstream* crate of `kicad-drc` — it cannot be a
// dependency here without a cycle). Its `ZoneConnectionsInput` is therefore
// supplied by the host (`pcbr`) via `DrcRunOptions::zone_connections`.

use crate::providers::courtyard_clearance::{
    FootprintCourtyard, HoleInCourtyardResult, OverlapResult,
};
use crate::providers::footprint_checks::FootprintFinding;

/// `FP_THROUGH_HOLE` / `FP_SMD` (`footprint.h`).
const FP_THROUGH_HOLE: i32 = 0x0001;
const FP_SMD: i32 = 0x0002;
/// `min_drill_size` (`pad.cpp`, `doCheckPad`): 4 IU.
const PAD_MIN_DRILL_SIZE: i32 = 4;

/// All Tier B provider input vectors, built from one board + snapshot pass
/// (less `zone_connections`, which is host-supplied).
#[derive(Default)]
pub struct TierBInputs {
    /// `footprint_checks` findings (`FOOTPRINT::Check*` callbacks).
    pub footprint_findings: Vec<FootprintFinding>,
    /// `courtyard_clearance` per-footprint courtyard state (UUID-sorted).
    pub courtyards: Vec<FootprintCourtyard>,
    /// `courtyard_clearance` host-computed overlap results.
    pub courtyard_overlaps: Vec<OverlapResult>,
    /// `courtyard_clearance` host-computed hole-in-courtyard results.
    pub courtyard_holes: Vec<HoleInCourtyardResult>,
    /// `matched_length` / `diff_pair_coupling` rule-driven constraints. Empty
    /// when the engine carries no such user rule (the common case).
    pub matched_length_rules: Vec<MatchedLengthRule>,
    pub diff_pair_rules: Vec<DiffPairRule>,
}

/// A resolved matched-length / skew / via-count rule (one engine `DRC_RULE`
/// carrying a `LENGTH` / `SKEW` / `VIA_COUNT` constraint). On this board the set
/// is empty (no such rule), so the provider is a wired no-op.
#[derive(Debug, Clone)]
pub struct MatchedLengthRule {
    pub rule_name: String,
    pub length: Option<MinOptMax<i32>>,
    pub skew: Option<MinOptMax<i32>>,
    pub via_count: Option<MinOptMax<i32>>,
}

/// A resolved diff-pair rule (a `DRC_RULE` carrying `DIFF_PAIR_GAP` /
/// `MAX_UNCOUPLED`). Empty on this board.
#[derive(Debug, Clone)]
pub struct DiffPairRule {
    pub rule_name: String,
    pub gap: Option<MinOptMax<i32>>,
    pub max_uncoupled: Option<MinOptMax<i32>>,
}

use kicad_core::minoptmax::MinOptMax;
use kicad_pcb::padstack::PadDrillShape;

/// Build every Tier B provider input vector from the board + snapshot + engine.
/// The footprint findings port the C++ `FOOTPRINT::Check*` helper bodies; the
/// courtyard inputs reuse the snapshot's chained courtyard polygons; the
/// matched-length / diff-pair rules are extracted from the engine.
pub fn build_tier_b_inputs(
    board: &Board,
    snapshot: &BoardSnapshot,
    engine: &DrcEngine,
) -> TierBInputs {
    let mut out = TierBInputs::default();

    // --- footprint_checks findings ---------------------------------------
    for fp in &board.footprints {
        collect_footprint_findings(fp, snapshot, &mut out.footprint_findings);
    }

    // --- courtyard_clearance ---------------------------------------------
    build_courtyard_inputs(board, snapshot, &mut out);

    // --- matched_length / diff_pair_coupling rules -----------------------
    build_rule_driven_inputs(engine, &mut out);

    out
}

/// Port of the `DRC_TEST_PROVIDER_FOOTPRINT_CHECKS::Run()` per-footprint
/// helper invocation: run `CheckFootprintAttributes`, `CheckPads`, and (for
/// net-tie footprints) `CheckNetTies` / `CheckNetTiePadGroups`, collecting each
/// callback into a [`FootprintFinding`] with the exact DRCE code / item list /
/// message the C++ produces.
fn collect_footprint_findings(
    fp: &Footprint,
    snapshot: &BoardSnapshot,
    out: &mut Vec<FootprintFinding>,
) {
    let fp_uuid = fp.item.uuid.as_string();

    // a) CheckFootprintAttributes → DRCE_FOOTPRINT_TYPE_MISMATCH.
    if let Some(msg) = check_footprint_attributes(fp) {
        out.push(FootprintFinding {
            code: DrcCode::FootprintTypeMismatch,
            items: vec![fp_uuid.clone()],
            message: Some(msg),
            rule_name: None,
            layer: fp.item.layer,
        });
    }

    // b) CheckPads → per-pad DRCE_PADSTACK / DRCE_PADSTACK_INVALID /
    //    DRCE_PAD_TH_WITH_NO_HOLE.
    for pad in &fp.pads {
        let pad_uuid = pad.item.uuid.as_string();
        check_pad(pad, snapshot, &pad_uuid, out);
    }

    // c/d) Net-tie checks only for net-tie footprints
    // (`FOOTPRINT::IsNetTie()` == `!m_netTiePadGroups.empty()`).
    if !fp.net_tie_pad_groups.is_empty() {
        check_net_tie_pad_groups(fp, &fp_uuid, out);
        // CheckNetTies (the copper-outline shorting analysis) needs the
        // footprint copper-graphic polygonisation + per-layer collision the
        // host does not yet assemble; the net-tie *group* validation above is
        // the pure-logic half. Documented in COVERAGE.md.
    }
}

/// `FOOTPRINT::GetLikelyAttribute()` (`footprint.cpp:1607`).
fn footprint_likely_attribute(fp: &Footprint) -> i32 {
    let mut smd_count = 0;
    let mut tht_count = 0;

    for pad in &fp.pads {
        match pad.property {
            PadProp::FiducialGlbl
            | PadProp::FiducialLocal
            | PadProp::Heatsink
            | PadProp::Castellated
            | PadProp::Mechanical => continue,
            PadProp::None | PadProp::Bga | PadProp::Testpoint | PadProp::Pressfit => {}
        }

        match pad.attribute {
            PadAttrib::Pth => tht_count += 1,
            PadAttrib::Smd
                if pad_is_on_copper_layer(pad) => {
                    smd_count += 1;
                }
            _ => {}
        }
    }

    if tht_count > 0 {
        FP_THROUGH_HOLE
    } else if smd_count > 0 {
        FP_SMD
    } else {
        0
    }
}

/// `FOOTPRINT::GetTypeName()` (`footprint.cpp:1661`) — reads the *stored*
/// attribute flags (SMD checked first).
fn footprint_type_name(fp: &Footprint) -> &'static str {
    if fp.attributes & FP_SMD == FP_SMD {
        "SMD"
    } else if fp.attributes & FP_THROUGH_HOLE == FP_THROUGH_HOLE {
        "Through hole"
    } else {
        "Other"
    }
}

/// `FOOTPRINT::CheckFootprintAttributes` (`footprint.cpp:3975`). Returns the
/// error-detail string (the `(expected …; actual …)` message) or `None`.
fn check_footprint_attributes(fp: &Footprint) -> Option<String> {
    let likely_attr = footprint_likely_attribute(fp) & (FP_SMD | FP_THROUGH_HOLE);
    let set_attr = fp.attributes & (FP_SMD | FP_THROUGH_HOLE);

    if set_attr != 0 && likely_attr != 0 && set_attr != likely_attr {
        let actual = footprint_type_name(fp);
        match likely_attr {
            FP_THROUGH_HOLE => Some(format!("(expected 'Through hole'; actual '{actual}')")),
            FP_SMD => Some(format!("(expected 'SMD'; actual '{actual}')")),
            _ => None,
        }
    } else {
        None
    }
}

/// `PAD::IsOnCopperLayer()` (`pad.cpp:1595`) — the NPTH zero-annulus branch +
/// the copper-layer-set test.
fn pad_is_on_copper_layer(pad: &Pad) -> bool {
    if pad.attribute == PadAttrib::Npth {
        let mut has_annular_ring = true;
        for layer in pad.padstack.unique_layers() {
            let cl = pad.padstack.copper_layer(layer);
            let size = pad.padstack.size(layer);
            let drill = pad.padstack.drill.size;
            match pad.padstack.shape(layer) {
                PadShape::Circle => {
                    if cl.shape.offset == Vector2I::new(0, 0) && size.x <= drill.x {
                        has_annular_ring = false;
                    }
                }
                PadShape::Oval
                    if cl.shape.offset == Vector2I::new(0, 0)
                        && size.x <= drill.x
                        && size.y <= drill.y
                    => {
                        has_annular_ring = false;
                    }
                _ => {}
            }
        }
        if !has_annular_ring {
            return false;
        }
    }
    !(pad.padstack.layer_set & Lset::all_cu()).is_empty()
}

/// `PAD::GetPrincipalLayer()` (`pad.cpp:421`).
fn pad_principal_layer(pad: &Pad) -> PcbLayerId {
    if pad.attribute == PadAttrib::Smd
        || pad.attribute == PadAttrib::Conn
        || pad.padstack.layer_set.is_empty()
    {
        pad.item.layer
    } else {
        pad.padstack.layer_set.iter().next().unwrap_or(pad.item.layer)
    }
}

/// `PAD::CheckPad` + `PAD::doCheckPad` (`pad.cpp:2865`/`2980`): the subset of
/// the padstack/attribute checks reachable from production boards. Emits each
/// `aErrorHandler` call as a [`FootprintFinding`] (code = `DRCE_PADSTACK` /
/// `DRCE_PADSTACK_INVALID` / `DRCE_PAD_TH_WITH_NO_HOLE`), with the marker layer
/// = `GetPrincipalLayer()` and items = [pad] (the C++ provider lambda).
///
/// For a NORMAL-mode padstack (every production pad here) `ForEachUniqueLayer`
/// calls `doCheckPad` exactly once with `ALL_LAYERS`, so each check fires at
/// most once per pad.
fn check_pad(pad: &Pad, snapshot: &BoardSnapshot, pad_uuid: &str, out: &mut Vec<FootprintFinding>) {
    let layer = pad_principal_layer(pad);
    let push = |out: &mut Vec<FootprintFinding>, code: DrcCode, msg: Option<String>| {
        out.push(FootprintFinding {
            code,
            items: vec![pad_uuid.to_string()],
            message: msg,
            rule_name: None,
            layer,
        });
    };

    let drill = pad.padstack.drill.size;
    let drill_shape = pad.padstack.drill.shape;

    // --- doCheckPad (per unique layer; NORMAL mode → once) ---------------
    for pl5 in pad.padstack.unique_layers() {
        do_check_pad(pad, pl5, snapshot, pad_uuid, layer, out);
    }

    // --- CheckPad: no-outer-copper-layer warning -------------------------
    let mask = pad.padstack.layer_set;
    if !mask.test(PcbLayerId::FCu)
        && !mask.test(PcbLayerId::BCu)
        && (drill.x != 0 || drill.y != 0)
        && pad.attribute != PadAttrib::Npth
    {
        push(
            out,
            DrcCode::Padstack,
            Some(
                "(plated through holes normally have a copper pad on at least one outer layer)"
                    .to_string(),
            ),
        );
    }

    // --- CheckPad: property warnings (DRCE_PADSTACK) ---------------------
    match pad.property {
        PadProp::FiducialGlbl | PadProp::FiducialLocal => {
            if pad.attribute == PadAttrib::Npth {
                push(out, DrcCode::Padstack, Some("('fiducial' pads are normally plated)".to_string()));
            }
        }
        PadProp::Testpoint => {
            if pad.attribute == PadAttrib::Npth {
                push(out, DrcCode::Padstack, Some("('testpoint' pads are normally plated)".to_string()));
            }
        }
        PadProp::Heatsink => {
            if pad.attribute == PadAttrib::Npth {
                push(out, DrcCode::Padstack, Some("('heatsink' pads are normally plated)".to_string()));
            }
        }
        PadProp::Castellated => {
            if pad.attribute != PadAttrib::Pth {
                push(out, DrcCode::Padstack, Some("('castellated' pads are normally PTH)".to_string()));
            }
        }
        PadProp::Bga => {
            if pad.attribute != PadAttrib::Smd {
                push(out, DrcCode::Padstack, Some("('BGA' property is for SMD pads)".to_string()));
            }
        }
        PadProp::Mechanical => {
            if pad.attribute != PadAttrib::Pth {
                push(out, DrcCode::Padstack, Some("('mechanical' pads are normally PTH)".to_string()));
            }
        }
        PadProp::Pressfit => {
            if pad.attribute != PadAttrib::Pth || !pad.has_hole() {
                push(
                    out,
                    DrcCode::Padstack,
                    Some("('press-fit' pads are normally PTH with round holes)".to_string()),
                );
            }
        }
        PadProp::None => {}
    }

    // --- CheckPad: attribute switch -------------------------------------
    match pad.attribute {
        PadAttrib::Npth | PadAttrib::Pth => {
            if drill.x <= 0 || (drill.y <= 0 && drill_shape == PadDrillShape::Oblong) {
                push(out, DrcCode::PadThWithNoHole, None);
            }
        }
        PadAttrib::Smd | PadAttrib::Conn => {
            if drill.x > 0 || drill.y > 0 {
                push(out, DrcCode::PadstackInvalid, Some("(SMD pad has a hole)".to_string()));
            }
            if mask.test(PcbLayerId::FCu) && mask.test(PcbLayerId::BCu) {
                push(
                    out,
                    DrcCode::Padstack,
                    Some("(SMD pad has copper on both sides of the board)".to_string()),
                );
            }
        }
    }
}

/// `PAD::doCheckPad` (`pad.cpp:2980`), the copper-vs-hole portion that fires on
/// production boards: the min-drill-size guard (`DRCE_PADSTACK_INVALID`) and
/// the PTH "leaves no copper" / NPTH "hole not inside pad" check
/// (`DRCE_PADSTACK`).
fn do_check_pad(
    pad: &Pad,
    layer: PcbLayerId,
    snapshot: &BoardSnapshot,
    pad_uuid: &str,
    marker_layer: PcbLayerId,
    out: &mut Vec<FootprintFinding>,
) {
    let push = |out: &mut Vec<FootprintFinding>, code: DrcCode, msg: Option<String>| {
        out.push(FootprintFinding {
            code,
            items: vec![pad_uuid.to_string()],
            message: msg,
            rule_name: None,
            layer: marker_layer,
        });
    };

    // Gate: `IsOnCopperLayer() && GetDrillSize().x > 0`.
    if !pad_is_on_copper_layer(pad) || pad.padstack.drill.size.x <= 0 {
        return;
    }

    let drill = pad.padstack.drill.size;
    if drill.x <= PAD_MIN_DRILL_SIZE || drill.y <= PAD_MIN_DRILL_SIZE {
        push(
            out,
            DrcCode::PadstackInvalid,
            Some(format!(
                "(PTH pad hole size must be larger than {})",
                crate::providers::message_text_from_value(PAD_MIN_DRILL_SIZE)
            )),
        );
    }

    // Build the pad copper outline (ERROR_INSIDE → inscribed) and hole outline
    // (ERROR_OUTSIDE → circumscribed) and subtract.
    let Some((pad_poly, hole_poly)) = pad_copper_and_hole_polys(pad, layer, snapshot) else {
        return;
    };

    if pad.attribute == PadAttrib::Pth {
        let mut copper = pad_poly.clone();
        copper.boolean_subtract(&hole_poly);
        if copper.is_empty() {
            push(out, DrcCode::Padstack, Some("(PTH pad hole leaves no copper)".to_string()));
        }
        // The `aForPadProperties` "(not fully inside copper)" branch is gated
        // off in DRC (the provider passes false), so it never fires here.
    } else {
        // NPTH: hole centre must be inside the copper area.
        if !pad_poly.collide_point(pad.pos, 0, None, None) {
            push(out, DrcCode::Padstack, Some("(pad hole not inside pad shape)".to_string()));
        }
    }
}

/// Build the pad copper polygon (`TransformShapeToPolygon(.., ERROR_INSIDE)`)
/// and the effective-hole polygon (`TransformOvalToPolygon(.., ERROR_OUTSIDE)`)
/// for the "leaves no copper" subtraction. The pad copper comes from the
/// snapshot's per-layer effective copper shapes; the hole from the snapshot's
/// effective hole segment. The inside/outside error bias is reproduced by
/// deflating the copper and inflating the hole by `max_error`, so an exactly
/// equal copper/hole extent (size == drill) subtracts to empty as the C++ does.
fn pad_copper_and_hole_polys(
    pad: &Pad,
    layer: PcbLayerId,
    snapshot: &BoardSnapshot,
) -> Option<(ShapePolySet, ShapePolySet)> {
    let item_id = *snapshot.item_by_uuid.get(&pad.item.uuid.as_string())?;
    let item = snapshot.item(item_id);
    let max_error = snapshot.max_error.max(1);

    // Pad copper polygon: union the effective copper sub-shapes, deflated by
    // max_error (ERROR_INSIDE).
    let shapes = item.shape(layer);
    let mut pad_poly = shapes_to_polyset(shapes, -max_error);
    if pad_poly.outline_count() == 0 {
        return None;
    }
    pad_poly.simplify();

    // Hole polygon: the effective hole segment hull, inflated by max_error
    // (ERROR_OUTSIDE).
    let hole = item.hole.as_ref()?;
    let half = hole.get_width() / 2 + max_error;
    let hole_poly = segment_hull(hole.get_seg().a, hole.get_seg().b, half);

    Some((pad_poly, hole_poly))
}

/// Convert a list of effective sub-shapes to a `ShapePolySet`, biasing each by
/// `inflate` IU (negative deflates — ERROR_INSIDE; positive inflates —
/// ERROR_OUTSIDE). Circles/segments become hulls; rects/line-chains become
/// their (optionally offset) outline.
fn shapes_to_polyset(shapes: &[OwnedShape], inflate: i32) -> ShapePolySet {
    let mut out = ShapePolySet::new();
    for s in shapes {
        match s {
            OwnedShape::Circle(c) => {
                let r = (c.get_radius() + inflate).max(1);
                // A circle is a zero-length segment hull of radius r.
                let hull = segment_hull(c.get_center(), c.get_center(), r);
                if hull.outline_count() > 0 {
                    out.add_outline(hull.outline(0));
                }
            }
            OwnedShape::Segment(sg) => {
                let half = (sg.get_width() / 2 + inflate).max(1);
                let hull = segment_hull(sg.get_seg().a, sg.get_seg().b, half);
                if hull.outline_count() > 0 {
                    out.add_outline(hull.outline(0));
                }
            }
            OwnedShape::Rect(r) => {
                let p0 = r.get_position();
                let sz = r.get_size();
                let chain = ShapeLineChain::from_points(
                    &[
                        Vector2I::new(p0.x - inflate, p0.y - inflate),
                        Vector2I::new(p0.x + sz.x + inflate, p0.y - inflate),
                        Vector2I::new(p0.x + sz.x + inflate, p0.y + sz.y + inflate),
                        Vector2I::new(p0.x - inflate, p0.y + sz.y + inflate),
                    ],
                    true,
                );
                out.add_outline(&chain);
            }
            OwnedShape::LineChain(lc) => {
                if lc.point_count() >= 3 {
                    out.add_outline(lc);
                }
            }
            OwnedShape::Simple(sp) => {
                let lc = sp.vertices();
                if lc.point_count() >= 3 {
                    out.add_outline(lc);
                }
            }
            OwnedShape::Arc(_) => {}
        }
    }
    out
}

/// `FOOTPRINT::CheckNetTiePadGroups` (`footprint.cpp:4198`): validate the
/// net-tie pad-group membership. Emits `DRCE_FOOTPRINT` (the generic footprint
/// code) for an unknown pad number or a pad in more than one group. Iterates
/// the `MapPadNumbersToNetTieGroups()` map (BTree-ordered for determinism).
fn check_net_tie_pad_groups(fp: &Footprint, fp_uuid: &str, out: &mut Vec<FootprintFinding>) {
    let map = map_pad_numbers_to_net_tie_groups(fp);
    let mut pad_numbers: BTreeMap<String, i32> = BTreeMap::new();
    for (pad_number, group) in &map {
        pad_numbers.insert(pad_number.clone(), *group);
    }

    let mut seen: BTreeSet<String> = BTreeSet::new();
    for pad_number in pad_numbers.keys() {
        match fp.find_pad_by_number(pad_number) {
            None => out.push(FootprintFinding {
                code: DrcCode::Footprint,
                items: vec![fp_uuid.to_string()],
                message: Some(format!(
                    "(net-tie pad group contains unknown pad number {pad_number})"
                )),
                rule_name: None,
                layer: fp.item.layer,
            }),
            Some(pad) => {
                if !seen.insert(pad.number.clone()) {
                    out.push(FootprintFinding {
                        code: DrcCode::Footprint,
                        items: vec![fp_uuid.to_string()],
                        message: Some(format!(
                            "(pad {pad_number} appears in more than one net-tie pad group)"
                        )),
                        rule_name: None,
                        layer: fp.item.layer,
                    });
                }
            }
        }
    }
}

/// The `DrcItem` view of a FOOTPRINT itself.
///
/// `drc_test_provider_courtyard_clearance.cpp` calls
/// `EvalRules( COURTYARD_CLEARANCE_CONSTRAINT, fpA, fpB, F_Cu )` with the
/// FOOTPRINTs, so the rule engine must see a real footprint here — before this
/// existed the adapter looked the footprint up in `item_by_uuid` (which only
/// holds the footprint's *children*) and silently fell back to
/// `DrcItem::default()`, whose `kicad_type` is `None`, so `A.Type ==
/// 'Footprint'` / `A.Reference == ...` conditions could never match.
///
/// NOTE(kicad parity): `FOOTPRINT` does not override `GetLayerSet()`, so the
/// C++ layer set is `BOARD_ITEM::GetLayerSet()` = `LSET( { m_layer } )` — the
/// single F.Cu / B.Cu placement layer, NOT the union of the children's layers.
/// `FOOTPRINT` is not a `BOARD_CONNECTED_ITEM`, so it carries no net, no
/// netclass and no clearance override of its own.
fn footprint_drc_item(fp: &Footprint) -> DrcItem {
    DrcItem {
        kicad_type: Some(KicadT::Footprint),
        layer: Some(fp.item.layer),
        layer_set: Lset::from_layers(&[fp.item.layer]),
        position: Some((fp.pos.x, fp.pos.y)),
        orientation: Some(fp.orientation.as_degrees()),
        reference: Some(fp.reference().to_string()),
        uuid: Some(fp.item.uuid.as_string()),
        on_copper_layer: (Lset::from_layers(&[fp.item.layer]) & Lset::all_cu()).count() > 0,
        ..Default::default()
    }
}

/// Build the courtyard_clearance inputs from the snapshot's per-footprint
/// chained courtyard polygons. The footprints are UUID-sorted (matching the
/// C++ deterministic pairwise loop), and the front-front / back-back overlaps
/// are computed by poly-vs-poly collision.
fn build_courtyard_inputs(board: &Board, snapshot: &BoardSnapshot, out: &mut TierBInputs) {
    // `FOOTPRINT::AllowMissingCourtyard()` per footprint UUID.
    let allow_missing: HashMap<String, bool> = board
        .footprints
        .iter()
        .map(|fp| (fp.item.uuid.as_string(), fp.allow_missing_courtyard()))
        .collect();

    // Build the per-footprint courtyard state, UUID-sorted.
    let mut fps: Vec<(usize, FootprintCourtyard)> = snapshot
        .footprints
        .iter()
        .enumerate()
        .map(|(idx, fm)| {
            (
                idx,
                FootprintCourtyard {
                    // The FOOTPRINT itself, as `EvalRules( ..., fpA, fpB, ...)`
                    // sees it. (Footprints are not in `item_by_uuid`.)
                    item: fm.drc.clone(),
                    uuid: fm.uuid.clone(),
                    front_outline_count: fm.courtyard_front.outline_count(),
                    back_outline_count: fm.courtyard_back.outline_count(),
                    // `GetFlags() & MALFORMED_COURTYARDS` + the
                    // `OUTLINE_ERROR_HANDLER` messages, from
                    // `build_courtyard_caches`.
                    malformed: fm.courtyard_malformed,
                    allow_missing: allow_missing
                        .get(&fm.uuid)
                        .copied()
                        .unwrap_or(false),
                    malformed_errors: fm.courtyard_malformed_errors.clone(),
                },
            )
        })
        .collect();
    fps.sort_by(|a, b| a.1.uuid.cmp(&b.1.uuid));

    // Map snapshot footprint index → sorted index for the overlap layer geom.
    let mut snap_idx_of_sorted: Vec<usize> = Vec::with_capacity(fps.len());
    out.courtyards = Vec::with_capacity(fps.len());
    for (snap_idx, fc) in fps {
        snap_idx_of_sorted.push(snap_idx);
        out.courtyards.push(fc);
    }

    // Front-front then back-back overlaps over the UUID-sorted pairs.
    for ii in 0..out.courtyards.len() {
        for jj in (ii + 1)..out.courtyards.len() {
            let fm_a = &snapshot.footprints[snap_idx_of_sorted[ii]];
            let fm_b = &snapshot.footprints[snap_idx_of_sorted[jj]];
            for (front, copper_layer) in
                [(true, PcbLayerId::FCu), (false, PcbLayerId::BCu)]
            {
                let (ca, cb) = if front {
                    (&fm_a.courtyard_front, &fm_b.courtyard_front)
                } else {
                    (&fm_a.courtyard_back, &fm_b.courtyard_back)
                };
                if ca.outline_count() == 0 || cb.outline_count() == 0 {
                    continue;
                }
                if let Some(actual) = polysets_collide(ca, cb) {
                    out.courtyard_overlaps.push(OverlapResult {
                        fp_a: ii,
                        fp_b: jj,
                        copper_layer,
                        collides: true,
                        actual,
                    });
                }
            }
        }
    }
    // Hole-in-courtyard: no corpus coverage on this board; the C++ PTH/NPTH
    // overlap needs the per-footprint hole-vs-other-courtyard sweep, left as a
    // documented gap (COVERAGE.md). out.courtyard_holes stays empty.
}

/// `ConvertOutlineToPolygon` for a courtyard: turn the collision shapes of one
/// footprint's F.CrtYd (or B.CrtYd) graphics into a polygon set. Closed shapes
/// (circle / rect / closed chain / simple poly) become outlines directly; open
/// segments and polylined arcs are chained end-to-end by endpoint proximity
/// within the default chaining epsilon (0.01 mm) and closed.
///
/// This is the ONE courtyard-outline builder: the DRC snapshot's
/// `build_courtyard_caches` feeds it the snapshot items' shapes, and
/// [`footprint_courtyard`] feeds it a bare `Footprint`'s graphics, so a caller
/// with no snapshot tests exactly the polygon DRC tests.
pub fn chain_courtyard_shapes<'a>(
    shapes: impl Iterator<Item = &'a OwnedShape>,
) -> ShapePolySet {
    chain_courtyard_shapes_checked(shapes).poly
}

/// One `OUTLINE_ERROR_HANDLER` call: `( msg, shapeA, shapeB, pt )` minus the
/// two `PCB_SHAPE*` (the snapshot does not keep per-shape identity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourtyardOutlineError {
    /// The C++ handler's `msg`, verbatim (`DRC_ITEM::SetErrorDetail`).
    pub message: String,
    /// The handler's `pt` — where the outline fails to close.
    pub at: Vector2I,
}

/// The result of building one courtyard layer's outline: the polygon plus
/// whether `ConvertOutlineToPolygon` would have returned **false**, and the
/// outline errors it would have reported through its `OUTLINE_ERROR_HANDLER`.
#[derive(Debug, Clone, Default)]
pub struct CourtyardOutline {
    pub poly: ShapePolySet,
    /// `!ConvertOutlineToPolygon(...)` → `MALFORMED_{F,B}_COURTYARD`.
    pub malformed: bool,
    pub errors: Vec<CourtyardOutlineError>,
}

/// [`chain_courtyard_shapes`] that also reports FAILURE.
///
/// NOTE(kicad parity): `ConvertOutlineToPolygon`
/// (`pcbnew/convert_shape_list_to_polygon.cpp`, corpus commit
/// `87de73b20bb971b71dcf7f67d54867249acbeb98`) distinguishes two outcomes that
/// this port used to collapse into one:
///
/// * an empty shape list → `doConvertOutlineToPolygon` returns **true** with an
///   empty polygon (`if( aShapeList.size() == 0 ) return true;`, :810), so
///   `BuildCourtyardCaches` leaves `OutlineCount() == 0` and the provider
///   reports `DRCE_MISSING_COURTYARD`;
/// * a shape list that does not chain into a closed contour → the
///   "Ensure all contours are closed" loop returns **false** (:1035-1040)
///   after calling the error handler with `_( "(not a closed shape)" )` at the
///   two open ends of the contour (:1027-1031), so `BuildCourtyardCaches` sets
///   `MALFORMED_{F,B}_COURTYARD` (`pcbnew/footprint.cpp:3784`) and the provider
///   reports one `DRCE_MALFORMED_COURTYARD` per handler call.
///
/// Before this, the chaining loop below silently dropped an unclosed chain and
/// returned an empty polyset, so a footprint with a BROKEN courtyard was
/// reported as one with NO courtyard — two problems with completely different
/// fixes (repair the library symbol vs. draw a courtyard at all).
///
/// Coverage note: the C++ also fails on self-intersecting outlines
/// (`checkSelfIntersections`, :1070) and on null/very small shapes; those
/// remain unported (see `COVERAGE.md`), so `malformed` here means specifically
/// "the courtyard graphics do not close".
pub fn chain_courtyard_shapes_checked<'a>(
    shapes: impl Iterator<Item = &'a OwnedShape>,
) -> CourtyardOutline {
    let mut malformed = false;
    let mut errors: Vec<CourtyardOutlineError> = Vec::new();
    let mut poly = ShapePolySet::new();
    let mut segs: Vec<(Vector2I, Vector2I)> = Vec::new();

    for shape in shapes {
        match shape {
            OwnedShape::Segment(seg) => {
                segs.push((seg.get_seg().a, seg.get_seg().b));
            }
            OwnedShape::Arc(arc) => {
                let pts = arc.convert_to_polyline(COURTYARD_MAX_ERROR, None);
                for pair in pts.windows(2) {
                    segs.push((pair[0], pair[1]));
                }
            }
            OwnedShape::Circle(_) => {
                append_shape_to_polyset(&mut poly, shape, 0);
            }
            OwnedShape::Simple(simple) => {
                let mut chain = simple.vertices().clone();
                chain.set_closed(true);
                let mut p = ShapePolySet::new();
                p.add_outline(&chain);
                poly.boolean_add(&p);
            }
            OwnedShape::LineChain(chain) => {
                if chain.is_closed() {
                    let mut p = ShapePolySet::new();
                    p.add_outline(chain);
                    poly.boolean_add(&p);
                } else {
                    for i in 0..chain.segment_count() {
                        let seg = chain.segment(i);
                        segs.push((seg.a, seg.b));
                    }
                }
            }
            OwnedShape::Rect(_) => {
                append_shape_to_polyset(&mut poly, shape, 0);
            }
        }
    }

    // Greedy endpoint chaining of the open segments.
    let close = |a: Vector2I, b: Vector2I| -> bool {
        let dx = (a.x - b.x) as i64;
        let dy = (a.y - b.y) as i64;
        dx * dx + dy * dy <= COURTYARD_CHAINING_EPSILON * COURTYARD_CHAINING_EPSILON
    };

    while !segs.is_empty() {
        let (first, second) = segs.swap_remove(0);
        let mut start = first;
        let mut end = second;
        let mut pts = std::collections::VecDeque::from(vec![start, end]);

        // Forward: `extendChain( true )`.
        loop {
            if close(end, start) && pts.len() > 2 {
                break;
            }
            let next = segs.iter().position(|&(a, b)| close(a, end) || close(b, end));
            let Some(idx) = next else { break };
            let (a, b) = segs.swap_remove(idx);
            end = if close(a, end) { b } else { a };
            pts.push_back(end);
        }

        // NOTE(kicad parity): `doConvertOutlineToPolygon`
        // (`pcbnew/convert_shape_list_to_polygon.cpp:922-925`) walks the chain
        // in BOTH directions —
        //
        // ```cpp
        // extendChain( true );
        //
        // if( !closed )
        //     extendChain( false );
        // ```
        //
        // — because the first shape it happens to pick may sit in the MIDDLE
        // of the run. Without the backward pass a single open courtyard run
        // picked up mid-way splits into two contours, each reported as its own
        // outline error.
        if !close(end, start) {
            loop {
                let next = segs.iter().position(|&(a, b)| close(a, start) || close(b, start));
                let Some(idx) = next else { break };
                let (a, b) = segs.swap_remove(idx);
                start = if close(a, start) { b } else { a };
                pts.push_front(start);
                if close(end, start) {
                    break;
                }
            }
        }

        let mut pts: Vec<Vector2I> = pts.into_iter().collect();

        if pts.len() >= 3 && close(*pts.last().unwrap(), pts[0]) {
            pts.pop();
            let chain = ShapeLineChain::from_points(&pts, true);
            let mut p = ShapePolySet::new();
            p.add_outline(&chain);
            poly.boolean_add(&p);
        } else {
            // The contour never closed. C++:
            //
            // ```cpp
            // report_gap( currContour.CPoint( 0 ) );
            // report_gap( currContour.CLastPoint() );
            // ...
            // for( const SHAPE_LINE_CHAIN& contour : contours )
            //     if( !contour.IsClosed() )
            //         return false;
            // ```
            //
            // 9.0.2 — the oracle binary — is simpler and is what the
            // per-board expectations in `COVERAGE.md` were taken against:
            //
            // ```cpp
            // else                    // encountered discontinuity
            // {
            //     if( aErrorHandler )
            //         (*aErrorHandler)( _( "(not a closed shape)" ), graphic,
            //                           nullptr, prevPt );
            //     break;
            // }
            // ```
            //
            // i.e. ONE call per open run, at the dead end it walked into. We
            // follow 9.0.2 here: one error per unclosed contour, at its last
            // point. master's `report_gap` pair (both open ends, deduplicated
            // by the two nearest PCB_SHAPEs from a kd-tree) needs per-shape
            // identity the snapshot does not keep — see COVERAGE.md.
            malformed = true;
            let err = CourtyardOutlineError {
                message: "(not a closed shape)".to_string(),
                at: *pts.last().unwrap(),
            };
            if !errors.contains(&err) {
                errors.push(err);
            }
        }
    }

    // `FOOTPRINT::BuildCourtyardCaches` (`pcbnew/footprint.cpp:3765`, and the
    // identical back-layer arm at :3792), verbatim:
    //
    // ```cpp
    // // Touching courtyards, or courtyards -at- the clearance distance are legal.
    // // Use maxError here because that is the allowed deviation when transforming
    // // arcs/circles to polygons.
    // m_courtyard_cache->front.Inflate( -maxError, CORNER_STRATEGY::CHAMFER_ACUTE_CORNERS,
    //                                   maxError );
    // ```
    //
    // NOTE(kicad parity): this shrink is NOT cosmetic — it is what makes
    // *touching* courtyards legal. Arc/circle polygonization is allowed to
    // deviate outwards by up to `maxError`, so without it a curved courtyard
    // (an HC49 crystal's two 180° end arcs, say) bulges past its true outline
    // and collides with a neighbour that is really `maxError`-and-a-bit away.
    // That produced a false `courtyards_overlap` between footprints whose real
    // courtyards are 0.010 mm apart.
    poly.inflate(
        -COURTYARD_MAX_ERROR,
        CornerStrategy::ChamferAcuteCorners,
        COURTYARD_MAX_ERROR,
        false,
    );

    CourtyardOutline { poly, malformed, errors }
}

/// One footprint's courtyard polygon (`front` = F.CrtYd, else B.CrtYd), in
/// BOARD coordinates, built exactly as the DRC snapshot builds it — the same
/// graphics → collision-shape conversion and the same
/// [`chain_courtyard_shapes`] outline chaining. Empty when the footprint draws
/// no courtyard on that side (which DRC reports as `missing_courtyard`).
///
/// Exposed so a placement/reporting tool can test the REAL courtyard geometry
/// (a T- or L-shaped module courtyard is nothing like its bounding box) without
/// building a whole `BoardSnapshot`. Pair it with [`polysets_collide`] for the
/// same collision predicate `courtyard_clearance` uses.
pub fn footprint_courtyard(fp: &Footprint, front: bool) -> ShapePolySet {
    let layer = if front { PcbLayerId::FCrtYd } else { PcbLayerId::BCrtYd };
    let shapes: Vec<OwnedShape> = fp
        .drawings
        .iter()
        .filter_map(|g| match g {
            FootprintGraphicItem::Shape(s) if s.item.layer == layer => {
                Some(pcb_shape_collision_shapes(s))
            }
            _ => None,
        })
        .flatten()
        .collect();
    chain_courtyard_shapes(shapes.iter())
}

/// Poly-vs-poly overlap test (the `kicad-math` poly-vs-poly primitive is not
/// yet exposed): two polysets collide if either has a vertex inside the other,
/// or an edge of one crosses the other's boundary. Returns the measured
/// distance (`0` for an interior hit) or `None` if disjoint.
pub fn polysets_collide(a: &ShapePolySet, b: &ShapePolySet) -> Option<i32> {
    // Vertex-of-A inside B (full containment / interior overlap).
    for oi in 0..a.outline_count() {
        let outline = a.outline(oi);
        for vi in 0..outline.point_count() {
            let p = outline.cpoint(vi);
            if b.collide_point(p, 0, None, None) {
                return Some(0);
            }
        }
    }
    // Vertex-of-B inside A.
    for oi in 0..b.outline_count() {
        let outline = b.outline(oi);
        for vi in 0..outline.point_count() {
            let p = outline.cpoint(vi);
            if a.collide_point(p, 0, None, None) {
                return Some(0);
            }
        }
    }
    // Edge crossing: any segment of A's outline colliding B's boundary.
    for oi in 0..a.outline_count() {
        let outline = a.outline(oi);
        for si in 0..outline.segment_count() {
            let seg = outline.segment(si);
            if b.collide_seg(&seg, 0, None, None) {
                return Some(0);
            }
        }
    }
    None
}

/// Extract the matched-length / diff-pair rules from the engine. A rule
/// contributes a [`MatchedLengthRule`] / [`DiffPairRule`] when it carries a
/// `LENGTH` / `SKEW` / `VIA_COUNT` (resp. `DIFF_PAIR_GAP` / `MAX_UNCOUPLED`)
/// constraint. On boards with no such user rule both lists stay empty.
fn build_rule_driven_inputs(engine: &DrcEngine, out: &mut TierBInputs) {
    use crate::drc_rule::DrcConstraintType as Ct;

    for rule in engine.rules() {
        let mut ml = MatchedLengthRule {
            rule_name: rule.name.clone(),
            length: None,
            skew: None,
            via_count: None,
        };
        let mut dp = DiffPairRule {
            rule_name: rule.name.clone(),
            gap: None,
            max_uncoupled: None,
        };
        for c in &rule.constraints {
            match c.constraint_type {
                Ct::Length => ml.length = Some(c.value),
                Ct::Skew => ml.skew = Some(c.value),
                Ct::ViaCount => ml.via_count = Some(c.value),
                Ct::DiffPairGap => dp.gap = Some(c.value),
                Ct::MaxUncoupled => dp.max_uncoupled = Some(c.value),
                _ => {}
            }
        }
        if ml.length.is_some() || ml.skew.is_some() || ml.via_count.is_some() {
            out.matched_length_rules.push(ml);
        }
        if dp.gap.is_some() || dp.max_uncoupled.is_some() {
            out.diff_pair_rules.push(dp);
        }
    }
}

// ---------------------------------------------------------------------------
// Tier C inputs (silk_clearance broad phase + connection_width datasets)
// ---------------------------------------------------------------------------

use crate::providers::connection_width::NetLayerPolys;
use crate::providers::silk_clearance::SilkCandidate;

/// One per-(net, layer) connection-width work unit: the fractured copper
/// outlines plus the identity (`net_code`, `layer`) the host needs to run the
/// midpoint hit-test confirmation.
pub struct ConnWidthDataset {
    pub net_code: i32,
    pub layer: PcbLayerId,
    pub polys: NetLayerPolys,
}

/// All Tier C provider inputs, built from one board + snapshot + engine pass.
#[derive(Default)]
pub struct TierCInputs {
    /// `silk_clearance` candidate pairs (two-rtree broad phase output).
    pub silk_candidates: Vec<SilkCandidate>,
    /// `m_SolderMaskMinWidth <= 0` → individual mask items are checked.
    pub check_individual_mask_items: bool,
    /// `connection_width` per-(net,layer) fractured copper outlines.
    pub conn_datasets: Vec<ConnWidthDataset>,
    /// Distinct `CONNECTION_WIDTH_CONSTRAINT` min widths (`QueryDistinctConstraints`).
    pub conn_distinct_min_widths: Vec<i32>,
    /// `2 * (DRCEpsilon + maxError + extraClearance)` per the C++.
    pub conn_epsilon: i32,
}

/// The silk layer (`.first`) of each of the C++ provider's 18 `LAYER_PAIR`s,
/// paired with the target layer (`.second`).
const SILK_LAYER_PAIRS: [(PcbLayerId, PcbLayerId); 18] = [
    (PcbLayerId::FSilkS, PcbLayerId::FSilkS),
    (PcbLayerId::FSilkS, PcbLayerId::FMask),
    (PcbLayerId::FSilkS, PcbLayerId::FAdhes),
    (PcbLayerId::FSilkS, PcbLayerId::FPaste),
    (PcbLayerId::FSilkS, PcbLayerId::FCrtYd),
    (PcbLayerId::FSilkS, PcbLayerId::FFab),
    (PcbLayerId::FSilkS, PcbLayerId::FCu),
    (PcbLayerId::FSilkS, PcbLayerId::EdgeCuts),
    (PcbLayerId::FSilkS, PcbLayerId::Margin),
    (PcbLayerId::BSilkS, PcbLayerId::BSilkS),
    (PcbLayerId::BSilkS, PcbLayerId::BMask),
    (PcbLayerId::BSilkS, PcbLayerId::BAdhes),
    (PcbLayerId::BSilkS, PcbLayerId::BPaste),
    (PcbLayerId::BSilkS, PcbLayerId::BCrtYd),
    (PcbLayerId::BSilkS, PcbLayerId::BFab),
    (PcbLayerId::BSilkS, PcbLayerId::BCu),
    (PcbLayerId::BSilkS, PcbLayerId::EdgeCuts),
    (PcbLayerId::BSilkS, PcbLayerId::Margin),
];

/// `isInvisibleText` (`drc_test_provider.cpp`): a footprint reference/value
/// field that is not visible. We only snapshot visible texts (`push_text`
/// early-outs on `!visible`), so any snapshotted text item is visible — this
/// mirrors the C++ guard but is a no-op on the snapshot's contents.
fn is_invisible_text(_item: &AdapterItem) -> bool {
    false
}

/// `BOARD_ITEM::IsTented( aSide )` for the *target* item against the silk side
/// `aSide` (`aLayers.first` in the C++). Only pads/vias can be tented; graphics
/// return `false`. A pad/via is tented on a side when that side carries solder
/// mask (`has_solder_mask` / not flagged for an opening).
fn target_is_tented(item: &AdapterItem, silk_side: PcbLayerId) -> bool {
    match (&item.via, &item.pad) {
        (Some(via), _) => {
            if silk_side.is_front() {
                via.is_tented_front
            } else {
                via.is_tented_back
            }
        }
        (_, Some(_pad)) => {
            // PAD::IsTented maps the silk side to the mask side; a pad is tented
            // there when it has no mask opening on that side. Our pad mask
            // shapes are always present (mask layer membership is implicit), so
            // a pad participates in the mask check via its copper shape; the
            // tented branch (hole substitution) only fires for vias on this
            // board. Treat pads as not tented (use their effective shape).
            false
        }
        _ => false,
    }
}

/// Build the Tier C provider inputs: the silk-clearance two-rtree broad phase
/// (mirroring `drc_test_provider_silk_clearance.cpp`) and the connection-width
/// per-(net,layer) fractured copper datasets (mirroring
/// `drc_test_provider_connection_width.cpp`).
pub fn build_tier_c_inputs(
    board: &Board,
    snapshot: &BoardSnapshot,
    engine: &DrcEngine,
) -> TierCInputs {
    let mut out = TierCInputs {
        check_individual_mask_items: board.design_settings.solder_mask_min_width <= 0,
        ..Default::default()
    };

    build_silk_candidates(snapshot, &mut out);
    build_connection_width_inputs(board, snapshot, engine, &mut out);

    out
}

/// `DRC_TEST_PROVIDER_SILK_CLEARANCE::Run` broad phase: two `DRC_RTREE`s (silk
/// features, target features) walked over the 18 `LAYER_PAIR`s. For every
/// broad-phase pair we emit one [`SilkCandidate`] per (silk sub-shape, target
/// sub-shape) so the provider's per-candidate decision logic runs unchanged.
///
/// Naming follows the C++ visitor: `refItem` = silk item (`aRefTree`/silkTree
/// on `aLayers.first`), `testItem` = target item (self/targetTree on
/// `aLayers.second`). The Rust provider's `cand.ref_item` is therefore the silk
/// item and `cand.test_item` the target item, preserving the C++ `EvalRules`
/// argument order, the same-layer UUID swap and the collision order.
fn build_silk_candidates(snapshot: &BoardSnapshot, out: &mut TierCInputs) {
    let silk_layers = Lset::from_layers(&[PcbLayerId::FSilkS, PcbLayerId::BSilkS]);
    let target_layers = Lset::front_mask()
        | Lset::back_mask()
        | Lset::from_layers(&[PcbLayerId::EdgeCuts, PcbLayerId::Margin]);

    // Build the two broad-phase R-trees. A rule-area zone never participates
    // (it has no physical silk/mask/copper), matching the C++ `isRuleArea`
    // guard. Insert per (item, layer) using the item's bbox; the narrow phase
    // re-tests the exact sub-shapes.
    let mut silk_tree = DrcRtree::default();
    let mut target_tree = DrcRtree::default();

    for item in &snapshot.items {
        if is_rule_area(snapshot, item) {
            continue;
        }
        for layer in [PcbLayerId::FSilkS, PcbLayerId::BSilkS] {
            if silk_layers.test(layer) && item.layer_set.test(layer) {
                silk_tree.insert(layer, &item.bbox, item.id);
            }
        }
        for layer in (item.layer_set & target_layers).iter() {
            target_tree.insert(layer, &item.bbox, item.id);
        }
    }

    // One shared copy of each participating item's rule-engine view and uuid.
    let mut shared_items: HashMap<usize, (Rc<DrcItem>, Rc<str>)> = HashMap::new();
    let mut shared = |id: usize| -> (Rc<DrcItem>, Rc<str>) {
        shared_items
            .entry(id)
            .or_insert_with(|| {
                let it = &snapshot.items[id];
                (Rc::new(it.drc.clone()), Rc::from(it.uuid.as_str()))
            })
            .clone()
    };

    // Per layer pair, query target candidates for each silk item bbox.
    for (silk_layer, target_layer) in SILK_LAYER_PAIRS {
        let same_layer = silk_layer == target_layer;

        // Silk items present on this silk layer.
        let silk_ids = silk_tree.items_on_layer(silk_layer);

        for &silk_id in &silk_ids {
            let silk_item = &snapshot.items[silk_id];

            if is_invisible_text(silk_item) {
                continue;
            }

            // Broad-phase: target items whose bbox intersects the silk bbox.
            let cand_ids = target_tree.query(target_layer, &silk_item.bbox, 0);

            for &target_id in &cand_ids {
                // QueryCollidingPairs skips same-parent pairs (`aItemToTest->parent
                // == refItem->parent`).
                if target_id == silk_id {
                    continue;
                }
                let target_item = &snapshot.items[target_id];

                if is_invisible_text(target_item) {
                    continue;
                }

                // Graphics-in-same-footprint skip (both PCB_SHAPE, same parent
                // footprint — also covers two board graphics, both `None`).
                if silk_item.kind == KicadT::Shape
                    && target_item.kind == KicadT::Shape
                    && silk_item.parent_fp == target_item.parent_fp
                {
                    continue;
                }

                // Effective silk shape(s) on the silk layer.
                let silk_shapes = silk_item.shape(silk_layer).clone();

                // Tented target (pad/via): substitute the hole shape, or skip
                // when the target is tented with no hole. `aLayers.first` is the
                // silk layer.
                // Effective target shape(s) on the target layer (or the
                // substituted hole).
                let target_shapes: Rc<Vec<OwnedShape>> =
                    if target_is_tented(target_item, silk_layer) {
                        match &target_item.hole {
                            Some(h) => Rc::new(vec![OwnedShape::Segment(h.clone())]),
                            None => continue,
                        }
                    } else {
                        target_item.shape(target_layer).clone()
                    };

                if silk_shapes.is_empty() || target_shapes.is_empty() {
                    continue;
                }
                let (silk_drc, silk_uuid) = shared(silk_id);
                let (target_drc, target_uuid) = shared(target_id);
                out.silk_candidates.push(SilkCandidate {
                    ref_item: silk_drc,
                    ref_uuid: silk_uuid,
                    ref_shapes: silk_shapes,
                    test_item: target_drc,
                    test_uuid: target_uuid,
                    test_shapes: target_shapes,
                    layer: target_layer,
                    same_layer,
                });
            }
        }
    }
}

/// `ZONE::GetIsRuleArea` for a snapshotted item.
fn is_rule_area(snapshot: &BoardSnapshot, item: &AdapterItem) -> bool {
    item.zone_idx.map(|z| snapshot.zones[z].is_rule_area).unwrap_or(false)
}

/// `DRC_TEST_PROVIDER_CONNECTION_WIDTH::Run` data gathering: for each
/// `(net, layer)` collect all flashing copper (tracks/arcs/vias/pads/zone
/// fills), merge into a `SHAPE_POLY_SET`, `Fracture()`, and keep the outlines.
/// Also resolve the distinct min-widths and the doubled epsilon.
fn build_connection_width_inputs(
    board: &Board,
    snapshot: &BoardSnapshot,
    engine: &DrcEngine,
    out: &mut TierCInputs,
) {
    let bds = &board.design_settings;
    let board_copper = snapshot.board_copper_layers;

    // epsilon = DRCEpsilon + maxError + extraClearance, doubled.
    // `ADVANCED_CFG::m_ExtraClearance` default is 0.002 mm (2000 IU); we fold
    // it into the maxError-derived slack.
    const EXTRA_CLEARANCE_IU: i32 = 2_000;
    let mut epsilon = snapshot.drc_epsilon + snapshot.max_error + EXTRA_CLEARANCE_IU;
    epsilon *= 2;
    out.conn_epsilon = epsilon;

    // Distinct CONNECTION_WIDTH_CONSTRAINT min widths (QueryDistinctConstraints).
    let mut widths: BTreeSet<i32> = BTreeSet::new();
    for rule in engine.rules() {
        for c in &rule.constraints {
            if c.constraint_type == crate::drc_rule::DrcConstraintType::ConnectionWidth {
                widths.insert(c.value.min());
            }
        }
    }
    // Board-setup default (load_implicit_rules adds `min_conn`); ensure it is
    // represented even if no rule carries it.
    if widths.is_empty() {
        widths.insert(bds.min_conn);
    }
    out.conn_distinct_min_widths = widths.into_iter().collect();

    // NOTE(kicad parity): the C++ builds every (net, layer) polygon set, but
    // only `min_checker` reads them, and a `min_checker` task is submitted only
    // for a width with `minWidth - epsilon > 0`. When no width passes that test
    // (e.g. no connection-width rule and a zero board minimum) the provider
    // reports nothing whatever the copper is, so the gather / merge / fracture
    // below is skipped. Output-neutral; the provider applies the same test.
    if out.conn_distinct_min_widths.iter().all(|&w| w - epsilon <= 0) {
        return;
    }

    // Gather copper per (netcode, layer). Mirrors the C++ item collection:
    // zones (non-rule-area, on layer), tracks/arcs (on layer), vias/pads
    // (flashing the layer).
    let mut dataset: BTreeMap<(i32, PcbLayerId), Vec<usize>> = BTreeMap::new();

    for layer in board_copper.iter() {
        for item in &snapshot.items {
            match item.kind {
                KicadT::Zone => {
                    let Some(zmeta) = snapshot.zone_of(item.id) else { continue };
                    if zmeta.is_rule_area || !item.layer_set.test(layer) {
                        continue;
                    }
                    dataset.entry((item.net_code, layer)).or_default().push(item.id);
                }
                KicadT::Trace | KicadT::Arc => {
                    if item.layer_set.test(layer) {
                        dataset.entry((item.net_code, layer)).or_default().push(item.id);
                    }
                }
                KicadT::Via | KicadT::Pad
                    if item.flash_layer(layer) => {
                        dataset.entry((item.net_code, layer)).or_default().push(item.id);
                    }
                _ => {}
            }
        }
    }

    // For each (net, layer): merge all copper into one poly set, fracture, keep
    // the outlines.
    for ((net_code, layer), item_ids) in dataset {
        let mut poly = ShapePolySet::new();

        for &id in &item_ids {
            let item = &snapshot.items[id];
            if item.kind == KicadT::Zone {
                if let Some(zmeta) = snapshot.zone_of(id) {
                    if let Some(fill) = zmeta.fills.get(&layer) {
                        poly.boolean_add(fill);
                    }
                }
            } else {
                for shape in item.shape(layer).iter() {
                    append_shape_to_polyset(&mut poly, shape, 0);
                }
            }
        }

        poly.fracture(true);

        let mut outlines = Vec::with_capacity(poly.outline_count() as usize);
        for ii in 0..poly.outline_count() {
            outlines.push(poly.outline(ii).clone());
        }

        if outlines.is_empty() {
            continue;
        }

        out.conn_datasets.push(ConnWidthDataset {
            net_code,
            layer,
            polys: NetLayerPolys { outlines },
        });
    }
}

/// `BOARD::GetLayerName` fallback as a plain `fn` pointer (the disabled-layer
/// input carries a `fn(PcbLayerId) -> String`).
fn standard_layer_name_fn(layer: PcbLayerId) -> String {
    kicad_pcb::board::standard_layer_name(layer)
}

/// `EDA_TEXT::GetTextSize().y` for a snapshotted text item.
fn text_height_iu(snapshot: &BoardSnapshot, item: &AdapterItem) -> i32 {
    let _ = snapshot;
    item.text_height
}

/// `EDA_TEXT::GetEffectiveTextPenWidth()` for a snapshotted text item.
fn text_pen_width_iu(snapshot: &BoardSnapshot, item: &AdapterItem) -> i32 {
    let _ = snapshot;
    item.text_pen_width
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_match_basics() {
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("net*", "net1"));
        assert!(!wildcard_match("net*", "anet"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(wildcard_match("exact", "exact"));
        assert!(!wildcard_match("exact", "exact2"));
        assert!(wildcard_match("", ""));
        assert!(!wildcard_match("", "a"));
        assert!(wildcard_match("**", ""));
        assert!(!wildcard_match("?", ""));
        assert!(wildcard_match("?", "é"));
        assert!(wildcard_match("U*?", "U5"));
        assert!(!wildcard_match("U*?", "U"));
        assert!(wildcard_match("*a*b*c", "xxaxbxxbc"));
        assert!(!wildcard_match("*a*b*c", "xxaxbxxb"));
        assert!(!wildcard_match("u5", "U5"));
        assert!(wildcard_match("Ω?*", "Ωµ"));
    }

    /// The original (pre-perf) recursive matcher, kept as the oracle for the
    /// non-allocating [`wildcard_match`].
    mod wildcard_reference {
        pub fn wildcard_match_recursive(pattern: &str, text: &str) -> bool {
            fn rec(p: &[char], t: &[char]) -> bool {
                match (p.first(), t.first()) {
                    (None, None) => true,
                    (Some('*'), _) => {
                        rec(&p[1..], t) || (!t.is_empty() && rec(p, &t[1..]))
                    }
                    (Some('?'), Some(_)) => rec(&p[1..], &t[1..]),
                    (Some(pc), Some(tc)) if pc == tc => rec(&p[1..], &t[1..]),
                    _ => false,
                }
            }
            let p: Vec<char> = pattern.chars().collect();
            let t: Vec<char> = text.chars().collect();
            rec(&p, &t)
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(4096))]

        /// Small alphabets (incl. multi-byte chars and literal `*` / `?` in the
        /// text) so that matches, near-misses and backtracking all occur.
        #[test]
        fn wildcard_match_agrees_with_recursive_reference(
            pattern in "[ab*?é€😀U5]{0,8}",
            text in "[ab*?é€😀U5]{0,10}",
        ) {
            proptest::prop_assert_eq!(
                wildcard_match(&pattern, &text),
                wildcard_reference::wildcard_match_recursive(&pattern, &text),
                "pattern {:?} text {:?}", pattern, text
            );
        }

        /// Text derived from the pattern (so most cases are matches).
        #[test]
        fn wildcard_match_agrees_on_pattern_derived_text(
            pattern in "[aé*?😀]{0,8}",
            fill in "[aé😀b]{0,3}",
        ) {
            let text: String = pattern
                .chars()
                .map(|c| match c {
                    '*' => fill.clone(),
                    '?' => "é".to_string(),
                    c => c.to_string(),
                })
                .collect();
            proptest::prop_assert_eq!(
                wildcard_match(&pattern, &text),
                wildcard_reference::wildcard_match_recursive(&pattern, &text)
            );
        }
    }

    #[test]
    fn segment_hull_is_closed_polygon() {
        let hull = segment_hull(Vector2I::new(0, 0), Vector2I::new(1_000_000, 0), 100_000);
        assert_eq!(hull.outline_count(), 1);
        assert!(hull.outline(0).point_count() >= 8);
    }

    /// A minimal inline board (one thin track + one 0.5/0.3 mm via) drives the
    /// Tier A input builder: the geometry it pulls (track width/length, via
    /// diameter/drill/per-layer width/annulus) must match the source.
    #[test]
    fn tier_a_inputs_from_inline_board() {
        // 1 mm-long, 0.15 mm-wide track on F.Cu and a through via (size 0.5 mm,
        // drill 0.3 mm → 0.1 mm annulus).
        const PCB: &str = r#"
(kicad_pcb (version 20240108) (generator test)
  (general (thickness 1.6))
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
  )
  (net 0 "")
  (segment (start 10 10) (end 11 10) (width 0.15) (layer "F.Cu") (net 0)
    (uuid "00000000-0000-0000-0000-000000000001"))
  (via (at 20 20) (size 0.5) (drill 0.3) (layers "F.Cu" "B.Cu") (net 0)
    (uuid "00000000-0000-0000-0000-000000000002"))
)
"#;
        let board =
            kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(PCB.as_bytes(), "inline")
                .expect("parse inline board");

        let options = SnapshotOptions::default();
        let snapshot = BoardSnapshot::build(&board, &options);
        let inputs = build_tier_a_inputs(&board, &snapshot);

        // track_width / segment_length: one entry, the source width/length.
        assert_eq!(inputs.tracks.len(), 1);
        assert_eq!(inputs.tracks[0].width, 150_000); // 0.15 mm
        assert_eq!(inputs.segments.len(), 1);
        assert_eq!(inputs.segments[0].length, 1_000_000); // 1 mm

        // via_diameter / hole_size / annular: one via, geometry read.
        assert_eq!(inputs.vias_diameter.len(), 1);
        assert_eq!(inputs.vias_diameter[0].width, 500_000); // 0.5 mm
        assert_eq!(inputs.via_holes.len(), 1);
        assert_eq!(inputs.via_holes[0].drill, 300_000); // 0.3 mm
        assert_eq!(inputs.via_holes[0].via_kind, crate::item::ViaKind::Through);

        assert_eq!(inputs.via_annular.len(), 1);
        let va = &inputs.via_annular[0];
        assert_eq!(va.drill, 300_000);
        assert!(!va.layers.is_empty());
        assert!(va.layers.iter().all(|l| l.width == 500_000));

        // The disabled-layer-item vector includes the track + via (basic items).
        assert!(inputs.disabled_layer_items.len() >= 2);
    }

    /// `build_tier_b_inputs` ports `PAD::doCheckPad`: a PTH pad whose copper
    /// shape equals its drill (no annulus) yields a `DRCE_PADSTACK` finding with
    /// the exact "leaves no copper" message; a PTH pad with copper > drill does
    /// not.
    #[test]
    fn tier_b_footprint_checks_pth_no_copper() {
        // A footprint with two PTH pads: pad "1" 1mm/1mm (no copper) and pad
        // "2" 1.5mm/0.8mm (has annulus).
        const PCB: &str = r#"
(kicad_pcb (version 20240108) (generator test)
  (general (thickness 1.6))
  (layers
    (0 "F.Cu" signal)
    (31 "B.Cu" signal)
  )
  (net 0 "")
  (footprint "test:fp" (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-0000000000f0")
    (at 10 10)
    (attr through_hole)
    (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 1)
      (layers "*.Cu" "*.Mask") (net 0 "")
      (uuid "00000000-0000-0000-0000-000000000a01"))
    (pad "2" thru_hole circle (at 5 0) (size 1.5 1.5) (drill 0.8)
      (layers "*.Cu" "*.Mask") (net 0 "")
      (uuid "00000000-0000-0000-0000-000000000a02"))
  )
)
"#;
        let board =
            kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(PCB.as_bytes(), "inline")
                .expect("parse inline board");
        let prepared = prepare_drc(&board, None, None, true).expect("prepare_drc");
        let inputs = build_tier_b_inputs(&board, &prepared.snapshot, &prepared.engine);

        let no_copper: Vec<_> = inputs
            .footprint_findings
            .iter()
            .filter(|f| f.code == DrcCode::Padstack)
            .filter(|f| {
                f.message.as_deref().is_some_and(|m| m.contains("leaves no copper"))
            })
            .collect();
        assert_eq!(
            no_copper.len(),
            1,
            "exactly pad 1 (size==drill) flags 'leaves no copper'; all findings: {:?}",
            inputs
                .footprint_findings
                .iter()
                .map(|f| (f.code, f.message.clone()))
                .collect::<Vec<_>>()
        );
        // The finding points at pad 1 (the zero-annulus pad).
        assert_eq!(no_copper[0].items, vec![
            "00000000-0000-0000-0000-000000000a01".to_string()
        ]);
        // The well-formed pad 2 is not flagged.
        assert!(
            !inputs.footprint_findings.iter().any(|f| {
                f.items.contains(&"00000000-0000-0000-0000-000000000a02".to_string())
                    && f.message.as_deref().is_some_and(|m| m.contains("leaves no copper"))
            }),
            "pad 2 (size>drill) has a copper annulus and is not flagged"
        );
    }

    /// The matched-length / diff-pair rule extractor groups a user rule's
    /// constraints into the right buckets.
    #[test]
    fn tier_b_rule_extraction_buckets_constraints() {
        use crate::drc_rule::{DrcConstraint, DrcConstraintType, DrcRule};
        use kicad_core::minoptmax::MinOptMax;

        let mut engine = DrcEngine::new();
        let mut rule = DrcRule::with_name("len_rule");
        let mut c = DrcConstraint::new(DrcConstraintType::Length);
        let mut v = MinOptMax::new();
        v.set_min(1_000_000);
        v.set_max(2_000_000);
        c.value = v;
        rule.constraints.push(c);
        engine.add_rule(rule);

        let mut dp_rule = DrcRule::with_name("dp_rule");
        let mut g = DrcConstraint::new(DrcConstraintType::DiffPairGap);
        let mut gv = MinOptMax::new();
        gv.set_min(100_000);
        g.value = gv;
        dp_rule.constraints.push(g);
        engine.add_rule(dp_rule);

        let mut out = TierBInputs::default();
        build_rule_driven_inputs(&engine, &mut out);

        assert_eq!(out.matched_length_rules.len(), 1);
        assert_eq!(out.matched_length_rules[0].rule_name, "len_rule");
        assert!(out.matched_length_rules[0].length.is_some());
        assert!(out.matched_length_rules[0].skew.is_none());

        assert_eq!(out.diff_pair_rules.len(), 1);
        assert_eq!(out.diff_pair_rules[0].rule_name, "dp_rule");
        assert!(out.diff_pair_rules[0].gap.is_some());
    }
}
