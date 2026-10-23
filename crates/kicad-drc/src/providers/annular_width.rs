//! Port of `drc_test_provider_annular_width.cpp`.
//!
//! Via / PTH-pad annular ring width test. Emits `DRCE_ANNULAR_WIDTH`. The
//! constraint is resolved per padstack layer.
//!
//! ## Scope of this port
//! * **Vias** — fully ported: per unique padstack layer, `ptA`/`ptB` are taken
//!   from `(drill/2, width(layer)/2)` exactly as the C++.
//! * **Pads** — the common fast path is ported: a PTH pad with zero offset and
//!   a simple shape (circle / oval / rect / roundrect / chamfered-rect with
//!   ratio ≤ 0.30) yields `ptA`/`ptB` from the (size − drill)/2 annulus,
//!   rotated by the pad orientation. The general slow path
//!   (`SHAPE_POLY_SET::NearestPoints` for custom shapes or same-pad-number
//!   copper aggregation) is driven by a host-supplied pre-computed annulus when
//!   the pad is not fast-path eligible (`PadLayerInput::slow_path_points`). See
//!   COVERAGE.md.

use kicad_math::vector2d::Vector2I;
use kicad_pcb::layer_ids::PcbLayerId;

use crate::drc_item::{DrcCode, DrcItem as DrcViolation};
use crate::drc_rule::{DrcConstraint, DrcConstraintType};
use crate::item::DrcItem;
use crate::test_provider::{DrcTestContext, DrcTestProvider};

use super::{format_msg_distance, severity_is_ignore};

/// Per-unique-layer via input.
#[derive(Debug, Clone)]
pub struct ViaLayerInput {
    pub layer: PcbLayerId,
    /// `GetWidth(layer)`, IU.
    pub width: i32,
}

/// Input snapshot for one via.
#[derive(Debug, Clone)]
pub struct ViaAnnularInput {
    pub item: DrcItem,
    pub uuid: String,
    pub position: Vector2I,
    /// `GetDrillValue()`, IU.
    pub drill: i32,
    /// One entry per unique padstack layer.
    pub layers: Vec<ViaLayerInput>,
}

/// Per-unique-layer pad input.
#[derive(Debug, Clone)]
pub struct PadLayerInput {
    pub layer: PcbLayerId,
    /// `GetOffset(layer) == (0,0)`.
    pub zero_offset: bool,
    /// Whether the fast path applies on this layer (zero offset & a simple
    /// shape, with the chamfered-rect ratio test already applied).
    pub fast_path_eligible: bool,
    /// Pad copper size on this layer (`GetSizeX/Y(layer)`), IU.
    pub size_x: i32,
    pub size_y: i32,
    /// Pad drill (`GetDrillSizeX/Y`), IU.
    pub drill_x: i32,
    pub drill_y: i32,
    /// Pre-computed (ptA, ptB) for the slow path (custom shapes / same-number
    /// pad aggregation), supplied by the host when `!fast_path_eligible`.
    pub slow_path_points: Option<(Vector2I, Vector2I)>,
}

/// Input snapshot for one PTH pad with a hole.
#[derive(Debug, Clone)]
pub struct PadAnnularInput {
    pub item: DrcItem,
    pub uuid: String,
    pub position: Vector2I,
    /// `GetOrientation()` in degrees.
    pub orientation_deg: f64,
    pub layers: Vec<PadLayerInput>,
}

/// `DRC_TEST_PROVIDER_ANNULAR_WIDTH`.
pub struct AnnularWidthProvider {
    vias: Vec<ViaAnnularInput>,
    pads: Vec<PadAnnularInput>,
}

impl AnnularWidthProvider {
    pub fn new(vias: Vec<ViaAnnularInput>, pads: Vec<PadAnnularInput>) -> Self {
        AnnularWidthProvider { vias, pads }
    }
}

impl DrcTestProvider for AnnularWidthProvider {
    fn name(&self) -> &str {
        "annular_width"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        // NOTE(kicad parity): `DRC_TEST_PROVIDER_ANNULAR_WIDTH::Run`'s
        // `HasRulesForConstraintType( ANNULAR_WIDTH_CONSTRAINT )` early-out
        // ("No annular width constraints found. Tests not run."). Without such
        // a rule `EvalRules` returns a null constraint (no min/max), so the
        // loops could not report anything anyway.
        if !ctx.engine.has_rules_for_constraint_type(DrcConstraintType::AnnularWidth) {
            return true;
        }

        for via in &self.vias {
            for layer in &via.layers {
                let constraint = ctx.engine.eval_rules(
                    DrcConstraintType::AnnularWidth,
                    Some(&via.item),
                    None,
                    layer.layer,
                );
                let pt_a = Vector2I::new(via.position.x - via.drill / 2, via.position.y);
                let pt_b = Vector2I::new(via.position.x - layer.width / 2, via.position.y);
                check_constraint(ctx, &constraint, &via.uuid, pt_a, pt_b);
            }
        }

        for pad in &self.pads {
            for layer in &pad.layers {
                let constraint = ctx.engine.eval_rules(
                    DrcConstraintType::AnnularWidth,
                    Some(&pad.item),
                    None,
                    layer.layer,
                );

                if let Some((pt_a, pt_b)) = pad_annulus_points(pad, layer) {
                    check_constraint(ctx, &constraint, &pad.uuid, pt_a, pt_b);
                }
            }
        }
        true
    }
}

/// `getPadAnnulusPts` fast path: zero-offset simple shape. Returns the
/// annulus endpoints (narrow side), rotated by the pad orientation. The
/// same-number-pad aggregation slow path is delegated to the host via
/// `slow_path_points`.
fn pad_annulus_points(pad: &PadAnnularInput, layer: &PadLayerInput) -> Option<(Vector2I, Vector2I)> {
    if layer.fast_path_eligible && layer.zero_offset {
        let x_dist = ((layer.size_x - layer.drill_x) as f64 / 2.0).round() as i32;
        let y_dist = ((layer.size_y - layer.drill_y) as f64 / 2.0).round() as i32;

        let (mut pt_a, mut pt_b) = if y_dist < x_dist {
            (
                Vector2I::new(pad.position.x, pad.position.y - layer.drill_y / 2),
                Vector2I::new(pad.position.x, pad.position.y - layer.size_y / 2),
            )
        } else {
            (
                Vector2I::new(pad.position.x - layer.drill_x / 2, pad.position.y),
                Vector2I::new(pad.position.x - layer.size_x / 2, pad.position.y),
            )
        };

        rotate_point(&mut pt_a, pad.position, pad.orientation_deg);
        rotate_point(&mut pt_b, pad.position, pad.orientation_deg);
        Some((pt_a, pt_b))
    } else {
        layer.slow_path_points
    }
}

/// `RotatePoint( pt, centre, angle )` (degrees), mirroring KiCad's clockwise
/// screen-coordinate convention.
fn rotate_point(pt: &mut Vector2I, centre: Vector2I, angle_deg: f64) {
    if angle_deg == 0.0 {
        return;
    }
    let rad = angle_deg.to_radians();
    let (s, c) = (rad.sin(), rad.cos());
    let dx = (pt.x - centre.x) as f64;
    let dy = (pt.y - centre.y) as f64;
    let rx = dx * c + dy * s;
    let ry = -dx * s + dy * c;
    pt.x = centre.x + rx.round() as i32;
    pt.y = centre.y + ry.round() as i32;
}

/// `checkConstraint`: compare the annulus width `|ptA-ptB|` against min/max.
fn check_constraint(
    ctx: &mut DrcTestContext,
    constraint: &DrcConstraint,
    uuid: &str,
    pt_a: Vector2I,
    pt_b: Vector2I,
) {
    if severity_is_ignore(constraint.severity()) {
        return;
    }

    let width = (pt_a - pt_b).euclidean_norm();
    let value = constraint.value();
    let mut fail_min = false;
    let mut fail_max = false;
    let mut v_min = 0;
    let mut v_max = 0;

    if value.has_min() {
        v_min = value.min();
        fail_min = width < v_min;
    }
    if value.has_max() {
        v_max = value.max();
        fail_max = width > v_max;
    }

    if !fail_min && !fail_max {
        return;
    }

    let mut drc = DrcViolation::create(DrcCode::AnnularWidth);
    // NOTE(kicad parity): the C++ sets the min detail then overwrites with max
    // when both fail (the if-blocks run sequentially), so max wins the message.
    if fail_min {
        drc.error_message = format_msg_distance(
            "({} min annular width {}; actual {})",
            &constraint.name(),
            v_min,
            width,
        );
    }
    if fail_max {
        drc.error_message = format_msg_distance(
            "({} max annular width {}; actual {})",
            &constraint.name(),
            v_max,
            width,
        );
    }

    drc.set_items(vec![uuid.to_string()]);
    super::set_violating_rule(&mut drc, constraint);
    ctx.report_violation(drc);
}
