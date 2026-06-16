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

        for (code, _, _) in DRCE_TABLE {
            let severity = severities.get(code).copied().unwrap_or(Severity::Error);
            let limit = if severity == Severity::Ignore {
                0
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
        self.violations.push(ViolationRecord { item, position, layer, severity });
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

/// Wildcard match (`wxString::Matches`): `*` and `?` globbing.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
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

    out.infos.push(to_info("Default", &default));

    let classes = net_settings.netclasses.get();
    for (name, nc) in classes.iter() {
        out.infos.push(to_info(name, nc));
    }

    // net → matching classes, ordered by priority then name (C++ sorts the
    // constituent set by priority).
    let mut composites: BTreeSet<Vec<String>> = BTreeSet::new();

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
            1 => matched[0].1.clone(),
            _ => {
                let names: Vec<String> = matched.iter().map(|(_, n)| n.clone()).collect();
                composites.insert(names.clone());
                names.join(",")
            }
        };

        out.by_net.insert(net.clone(), effective);
    }

    // Composite classes: first-defined value wins along the priority order.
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
    /// Chained courtyard polygons (`FOOTPRINT::GetCourtyard`).
    pub courtyard_front: ShapePolySet,
    pub courtyard_back: ShapePolySet,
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
    /// `m_IntersectsAreaCache` analogue: (zone item id, item id, layer).
    intersects_area_cache: RefCell<HashMap<(usize, usize, PcbLayerId), bool>>,
    /// Deflated rule-area outlines (`m_DeflatedZoneOutlineCache`).
    deflated_outline_cache: RefCell<HashMap<usize, Rc<ShapePolySet>>>,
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

        let zone_indices: Vec<usize> = if Kiid::sniff_test(arg) {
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

        for zi in zone_indices {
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
        let bds = &board.design_settings;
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
            intersects_area_cache: RefCell::new(HashMap::new()),
            deflated_outline_cache: RefCell::new(HashMap::new()),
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
                courtyard_front: ShapePolySet::new(),
                courtyard_back: ShapePolySet::new(),
                is_net_tie: !fp.net_tie_pad_groups.is_empty(),
                allow_solder_mask_bridges: fp.allow_solder_mask_bridges,
                net_tie_groups,
                pad_items: Vec::new(),
            });

            for pad in &fp.pads {
                let id = snap.push_pad(pad, fp_idx, board_copper, board);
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

        snap.build_net_tie_cache();
        snap.build_courtyard_caches();

        snap
    }

    /// `FOOTPRINT::BuildCourtyardCaches` (simplified `ConvertOutlineToPolygon`:
    /// closed shapes become outlines directly, open segments/arcs are chained
    /// by endpoint proximity within the default chaining epsilon).
    fn build_courtyard_caches(&mut self) {
        const CHAIN_EPS: i64 = 10_000; // 0.01 mm

        for fp_idx in 0..self.footprints.len() {
            for (layer, front) in
                [(PcbLayerId::FCrtYd, true), (PcbLayerId::BCrtYd, false)]
            {
                let mut poly = ShapePolySet::new();
                let mut segs: Vec<(Vector2I, Vector2I)> = Vec::new();

                for item in &self.items {
                    if item.parent_fp != Some(fp_idx)
                        || item.kind != KicadT::Shape
                        || !item.layer_set.test(layer)
                    {
                        continue;
                    }

                    for shape in item.default_shapes.iter() {
                        match shape {
                            OwnedShape::Segment(seg) => {
                                segs.push((seg.get_seg().a, seg.get_seg().b));
                            }
                            OwnedShape::Arc(arc) => {
                                let pts = arc.convert_to_polyline(ARC_LOW_DEF, None);
                                for pair in pts.windows(2) {
                                    segs.push((pair[0], pair[1]));
                                }
                            }
                            OwnedShape::Circle(c) => {
                                append_shape_to_polyset(&mut poly, shape, 0);
                                let _ = c;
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
                }

                // Greedy endpoint chaining of the open segments.
                let close = |a: Vector2I, b: Vector2I| -> bool {
                    let dx = (a.x - b.x) as i64;
                    let dy = (a.y - b.y) as i64;
                    dx * dx + dy * dy <= CHAIN_EPS * CHAIN_EPS
                };

                while !segs.is_empty() {
                    let (start, mut end) = segs.swap_remove(0);
                    let mut pts = vec![start, end];

                    loop {
                        if close(end, start) && pts.len() > 2 {
                            break;
                        }
                        let next = segs.iter().position(|&(a, b)| close(a, end) || close(b, end));
                        let Some(idx) = next else { break };
                        let (a, b) = segs.swap_remove(idx);
                        end = if close(a, end) { b } else { a };
                        pts.push(end);
                    }

                    if pts.len() >= 3 && close(*pts.last().unwrap(), pts[0]) {
                        pts.pop();
                        let chain = ShapeLineChain::from_points(&pts, true);
                        let mut p = ShapePolySet::new();
                        p.add_outline(&chain);
                        poly.boolean_add(&p);
                    }
                }

                if front {
                    self.footprints[fp_idx].courtyard_front = poly;
                } else {
                    self.footprints[fp_idx].courtyard_back = poly;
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
        fp_idx: usize,
        board_copper: Lset,
        board: &Board,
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
        let fp = &board.footprints[fp_idx];
        let pad_margin = pad.padstack.front_mask_props.solder_mask_margin;
        let margin = pad_margin
            .or(fp.solder_mask_margin)
            .unwrap_or(board.design_settings.solder_mask_expansion);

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
                // Ring: fat segments around the circumference.
                let steps = 36;
                let mut pts = Vec::with_capacity(steps);
                for k in 0..steps {
                    let ang = (k as f64) * std::f64::consts::TAU / steps as f64;
                    pts.push(Vector2I::new(
                        center.x + ((r as f64) * ang.cos()).round() as i32,
                        center.y + ((r as f64) * ang.sin()).round() as i32,
                    ));
                }
                push_boundary(&mut out, &pts, true, width);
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
    PcbText { item: tb.shape.item.clone(), text: tb.text.clone() }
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

        for (zi, zone) in snap.zones.iter().enumerate() {
            let zitem = &snap.items[zone.item_id];
            let matches = if Kiid::sniff_test(arg) {
                zitem.uuid == Kiid::from_string(arg).as_string()
            } else {
                wildcard_match(arg, &zone.zone_name)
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
        let snap = &self.snapshot;
        let layer = item.layer.unwrap_or(PcbLayerId::UndefinedLayer);
        let shapes = snap.items[id].shape(layer);

        for fp in &snap.footprints {
            let matches = wildcard_match(arg, &fp.reference) || fp.uuid == arg;
            if !matches {
                continue;
            }

            let test_front = side != Some(false);
            let test_back = side != Some(true);

            if test_front
                && !fp.courtyard_front.is_empty()
                && collide_shapes_with_polyset(shapes, &fp.courtyard_front, 0).is_some()
            {
                return true;
            }
            if test_back
                && !fp.courtyard_back.is_empty()
                && collide_shapes_with_polyset(shapes, &fp.courtyard_back, 0).is_some()
            {
                return true;
            }
        }
        false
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

/// Append a single collision shape to a poly set (the
/// `TransformShapeToPolygon` analogue used by sliver / mask accumulation).
pub fn append_shape_to_polyset(poly: &mut ShapePolySet, shape: &OwnedShape, clearance: i32) {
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
            poly.boolean_add(&polyset_from_chain(&chain));
        }
        OwnedShape::Segment(s) => {
            let seg = s.get_seg();
            let w = s.get_width() / 2 + clearance;
            poly.boolean_add(&segment_hull(seg.a, seg.b, w));
        }
        OwnedShape::Arc(a) => {
            // Approximate the arc with its polyline and hull each segment.
            let pts = a.convert_to_polyline(ARC_LOW_DEF, None);
            let w = a.get_width() / 2 + clearance;
            for pair in pts.windows(2) {
                poly.boolean_add(&segment_hull(pair[0], pair[1], w));
            }
        }
        OwnedShape::Simple(s) => {
            let mut p = polyset_from_chain(s.vertices());
            if clearance > 0 {
                p.inflate(clearance, CornerStrategy::RoundAllCorners, ARC_LOW_DEF, false);
            }
            poly.boolean_add(&p);
        }
        OwnedShape::LineChain(c) => {
            if c.is_closed() {
                poly.boolean_add(&polyset_from_chain(c));
            } else {
                for i in 0..c.segment_count() {
                    let seg = c.segment(i);
                    poly.boolean_add(&segment_hull(seg.a, seg.b, clearance.max(1)));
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
            poly.boolean_add(&polyset_from_chain(&chain));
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
    // The project file carries the design-settings rule minimums.
    let board_storage;
    let board = if let Some(doc) = project_json {
        let mut b = board.clone();
        apply_project_design_settings(&mut b.design_settings, doc);
        board_storage = b;
        &board_storage
    } else {
        board
    };
    let bds = &board.design_settings;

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

    let mut snapshot = BoardSnapshot::build(board, &options);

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
                for rule in rules {
                    engine.add_rule(rule);
                }
            }
            Err(e) => return Err(vec![format!("{e:?}")]),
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
    }

    #[test]
    fn segment_hull_is_closed_polygon() {
        let hull = segment_hull(Vector2I::new(0, 0), Vector2I::new(1_000_000, 0), 100_000);
        assert_eq!(hull.outline_count(), 1);
        assert!(hull.outline(0).point_count() >= 8);
    }
}
