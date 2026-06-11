//! Port of the zone outline smoothing from `pcbnew/zone.cpp`:
//! `ZONE::GetInteractingZones`, `ZONE::BuildSmoothedPoly`,
//! `ZONE::TransformSmoothedOutlineToPolygon` and the small helpers they rely
//! on (`ZONE::HigherPriority`, `ZONE::SameNet`).

use kicad_math::box2::Box2I;
use kicad_math::shape::Shape;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::zone::Zone;
use kicad_pcb::zone_settings::{SMOOTHING_CHAMFER, SMOOTHING_FILLET};

use crate::convert_shapes::ErrorLoc;

/// Identifies a zone on the board: either a board-level zone or a footprint
/// zone (`forEachBoardAndFootprintZone` iterates both).
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum ZoneId {
    Board(usize),
    Footprint(usize, usize),
}

/// Resolve a [`ZoneId`] against the board.
pub fn zone_ref(board: &Board, id: ZoneId) -> &Zone {
    match id {
        ZoneId::Board(i) => &board.zones[i],
        ZoneId::Footprint(f, z) => &board.footprints[f].zones[z],
    }
}

pub fn zone_mut(board: &mut Board, id: ZoneId) -> &mut Zone {
    match id {
        ZoneId::Board(i) => &mut board.zones[i],
        ZoneId::Footprint(f, z) => &mut board.footprints[f].zones[z],
    }
}

/// All zones in `forEachBoardAndFootprintZone` order (board zones first, then
/// footprint zones).
pub fn all_zone_ids(board: &Board) -> Vec<ZoneId> {
    let mut ids: Vec<ZoneId> = (0..board.zones.len()).map(ZoneId::Board).collect();
    for (f, fp) in board.footprints.iter().enumerate() {
        for z in 0..fp.zones.len() {
            ids.push(ZoneId::Footprint(f, z));
        }
    }
    ids
}

/// `ZONE::GetNumCorners` (`m_Poly->TotalVertices()`).
pub fn zone_num_corners(zone: &Zone) -> i32 {
    zone.poly.total_vertices()
}

/// `ZONE::GetBoundingBox` (`m_Poly->BBox()`; the board-level cache is an
/// optimization only).
pub fn zone_bounding_box(zone: &Zone) -> Box2I {
    zone.poly.bbox(0)
}

/// `ZONE::HigherPriority` (zone.cpp:471).
pub fn higher_priority(a: &Zone, b: &Zone) -> bool {
    // Teardrops are always higher priority than regular zones, so if one zone
    // is a teardrop and the other is not, then return higher priority as the
    // teardrop
    if a.is_teardrop_area() != b.is_teardrop_area() {
        return (a.teardrop_type as i32) > (b.teardrop_type as i32);
    }

    if a.priority != b.priority {
        return a.priority > b.priority;
    }

    a.item.uuid > b.item.uuid
}

/// `ZONE::SameNet`.
pub fn same_net(a: &Zone, b: &Zone) -> bool {
    a.connected.net_code == b.connected.net_code
}

/// `ZONE::GetInteractingZones` (zone.cpp:1495).
///
/// NOTE(kicad parity): the C++ iterates `GetBoard()->Zones()` only — footprint
/// zones are NOT considered interacting (same in this port).  `zone_id`
/// identifies `zone` so it can be skipped (`candidate == this`).
fn get_interacting_zones(
    board: &Board,
    zone: &Zone,
    zone_id: Option<usize>,
    layer: PcbLayerId,
    same_net_colliding: &mut Vec<usize>,
    other_net_intersecting: &mut Vec<usize>,
) {
    let epsilon = kicad_core::base_units::PCB_IU_SCALE.mm_to_iu(0.001);
    let mut bbox = zone_bounding_box(zone);
    bbox.inflate(epsilon);

    for (idx, candidate) in board.zones.iter().enumerate() {
        if Some(idx) == zone_id {
            continue;
        }

        if !candidate.layer_set.test(layer) {
            continue;
        }

        if candidate.is_rule_area || candidate.is_teardrop_area() {
            continue;
        }

        if !zone_bounding_box(candidate).intersects(&bbox) {
            continue;
        }

        if candidate.connected.net_code == zone.connected.net_code {
            // m_Poly->Collide( candidate->m_Poly ): SHAPE_POLY_SET vs
            // SHAPE_POLY_SET collision with zero clearance.
            if polysets_collide(&zone.poly, &candidate.poly) {
                same_net_colliding.push(idx);
            }
        } else {
            other_net_intersecting.push(idx);
        }
    }
}

/// `SHAPE_POLY_SET::Collide( SHAPE*, 0 )` for two polysets: solid regions
/// touch (edge crossing or full containment either way).
pub fn polysets_collide(a: &ShapePolySet, b: &ShapePolySet) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if !a.bbox(0).intersects(&b.bbox(0)) {
        return false;
    }
    // Edge crossings / containment via segment collision both ways.
    for seg in b.iterate_segments_with_holes() {
        if a.collide_seg(&seg, 0, None, None) {
            return true;
        }
    }
    for seg in a.iterate_segments_with_holes() {
        if b.collide_seg(&seg, 0, None, None) {
            return true;
        }
    }
    false
}

/// Result of [`build_smoothed_poly`].
pub struct SmoothedPoly {
    /// `aSmoothedPoly`.
    pub smoothed: ShapePolySet,
    /// `aSmoothedPolyWithApron` (when requested).
    pub with_apron: Option<ShapePolySet>,
}

/// `ZONE::BuildSmoothedPoly` (zone.cpp:1530).
///
/// `board` supplies the interacting zones and `m_ZoneKeepExternalFillets`;
/// `board_outline` is the (validated) board outline or `None`.  `zone_id` is
/// `Some(board zone index)` for board zones, `None` for footprint zones.
pub fn build_smoothed_poly(
    board: &Board,
    zone: &Zone,
    zone_id: Option<usize>,
    layer: PcbLayerId,
    board_outline: Option<&ShapePolySet>,
    want_apron: bool,
) -> Option<SmoothedPoly> {
    if zone_num_corners(zone) <= 2 {
        // malformed zone. polygon calculations will not like it ...
        return None;
    }

    let max_error = board.design_settings.max_error;

    // Processing of arc shapes in zones is not yet supported because Clipper
    // can't do boolean operations on them.  The poly outline must be converted
    // to segments first.
    let mut flattened = zone.poly.clone_drop_triangulation();
    flattened.clear_arcs();

    if zone.is_rule_area {
        // We like keepouts just the way they are....
        return Some(SmoothedPoly { smoothed: flattened, with_apron: None });
    }

    let keep_external_fillets = board.design_settings.zone_keep_external_fillets;
    let mut smooth_requested = zone.corner_smoothing_type == SMOOTHING_CHAMFER
        || zone.corner_smoothing_type == SMOOTHING_FILLET;

    if zone.is_teardrop_area() {
        // We use teardrop shapes with no smoothing; these shapes are already
        // optimized
        smooth_requested = false;
    }

    let smooth = |poly: &mut ShapePolySet| {
        if !smooth_requested {
            return;
        }

        match zone.corner_smoothing_type {
            SMOOTHING_CHAMFER => {
                *poly = poly.chamfer(zone.corner_radius as i32);
            }
            SMOOTHING_FILLET => {
                *poly = poly.fillet(zone.corner_radius as i32, max_error);
            }
            _ => {}
        }
    };

    let mut smoothed = flattened.clone_drop_triangulation();

    // Should external fillets (that is, those applied to concave corners) be
    // kept?  While it seems safer to never have copper extend outside the zone
    // outline, 5.1.x and prior did indeed fill them so we leave the mode
    // available.
    let mut with_fillets = ShapePolySet::new();
    let use_fillet_extents = keep_external_fillets && smooth_requested;

    if use_fillet_extents {
        with_fillets = flattened.clone_drop_triangulation();
        smooth(&mut with_fillets);
        with_fillets.boolean_add(&flattened);
    }

    // maxExtents == &withFillets when keeping external fillets, else
    // &flattened.
    let max_extents: &ShapePolySet = if use_fillet_extents { &with_fillets } else { &flattened };

    // We now add in the areas of any same-net, intersecting zones.  This keeps
    // us from smoothing corners at an intersection (which often produces
    // undesired divots between the intersecting zones -- see #2752).
    //
    // After smoothing, we'll subtract back out everything outside of our zone.
    let mut same_net_colliding: Vec<usize> = Vec::new();
    let mut diff_net_intersecting: Vec<usize> = Vec::new();
    get_interacting_zones(
        board,
        zone,
        zone_id,
        layer,
        &mut same_net_colliding,
        &mut diff_net_intersecting,
    );

    for &same_idx in &same_net_colliding {
        let same_net_zone = &board.zones[same_idx];
        let same_net_bbox = zone_bounding_box(same_net_zone);

        let mut same_net_poly = same_net_zone.poly.clone_drop_triangulation();
        same_net_poly.clear_arcs();

        let mut diff_net_poly = ShapePolySet::new();

        // Of course there's always a wrinkle.  The same-net intersecting zone
        // *might* get knocked out along the border by a higher-priority,
        // different-net zone.  #12797
        for &diff_idx in &diff_net_intersecting {
            let diff_net_zone = &board.zones[diff_idx];

            if higher_priority(diff_net_zone, same_net_zone)
                && zone_bounding_box(diff_net_zone).intersects(&same_net_bbox)
            {
                let mut diff_net_outline = diff_net_zone.poly.clone_drop_triangulation();
                diff_net_outline.clear_arcs();
                diff_net_poly.boolean_add(&diff_net_outline);
            }
        }

        // Second wrinkle.  After unioning the higher priority, different net
        // zones together, we need to check to see if they completely enclose
        // our zone.  If they do, then we need to treat the enclosed zone as
        // isolated, not connected to the outer zone.  #13915
        let mut isolated = false;

        if diff_net_poly.outline_count() > 0 {
            let mut this_poly = zone.poly.clone_drop_triangulation();
            this_poly.clear_arcs();

            this_poly.boolean_subtract(&diff_net_poly);
            isolated = this_poly.outline_count() == 0;
        }

        if !isolated {
            smoothed.boolean_add(&same_net_poly);
        }
    }

    if let Some(outline) = board_outline {
        let mut board_outline = outline.clone_drop_triangulation();
        board_outline.clear_arcs();
        smoothed.boolean_intersection(&board_outline);
    }

    let with_same_net_intersecting_zones = smoothed.clone_drop_triangulation();

    smooth(&mut smoothed);

    let with_apron = if want_apron {
        // The same-net intersecting-zone code above makes sure the
        // corner-smoothing algorithm doesn't produce divots.  But the
        // min-thickness algorithm applied in fillCopperZone() is *also* going
        // to perform a deflate/inflate cycle, again leading to divots.  So we
        // pre-inflate the contour by the min-thickness within the
        // same-net-intersecting-zones envelope.
        let mut poly = max_extents.clone_drop_triangulation();
        poly.inflate(zone.zone_min_thickness, CornerStrategy::RoundAllCorners, max_error, false);

        if !keep_external_fillets {
            poly.boolean_intersection(&with_same_net_intersecting_zones);
        }

        let mut apron = smoothed.clone_drop_triangulation();
        apron.boolean_intersection(&poly);
        Some(apron)
    } else {
        None
    };

    smoothed.boolean_intersection(max_extents);

    Some(SmoothedPoly { smoothed, with_apron })
}

/// `ZONE::TransformSmoothedOutlineToPolygon` (zone.cpp:1708).
#[allow(clippy::too_many_arguments)]
pub fn transform_smoothed_outline_to_polygon(
    board: &Board,
    zone: &Zone,
    zone_id: Option<usize>,
    buffer: &mut ShapePolySet,
    clearance: i32,
    max_error: i32,
    error_loc: ErrorLoc,
    board_outline: Option<&ShapePolySet>,
) {
    // TODO(C++ TODO): using GetFirstLayer() means it only works for
    // single-layer zones....
    let first_layer = zone.layer_set.iter().next().unwrap_or(PcbLayerId::FCu);

    let Some(result) =
        build_smoothed_poly(board, zone, zone_id, first_layer, board_outline, false)
    else {
        return;
    };
    let mut polybuffer = result.smoothed;

    // Calculate the polygon with clearance
    // holes are linked to the main outline, so only one polygon is created.
    if clearance != 0 {
        let mut clearance = clearance;
        if error_loc == ErrorLoc::Outside {
            clearance += max_error;
        }
        polybuffer.inflate(clearance, CornerStrategy::RoundAllCorners, max_error, false);
    }

    polybuffer.fracture(true);
    buffer.append_set(&polybuffer);
}
