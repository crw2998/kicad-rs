//! Port of `pcbnew/convert_shape_list_to_polygon.cpp` — building the board
//! outline polygon set from the `Edge_Cuts` graphic shapes — plus the
//! `BOARD::GetBoardPolygonOutlines` wrapper from `pcbnew/board.cpp:3324`
//! used by the zone filler.
//!
//! Ported entry points:
//! * [`board_polygon_outlines`] — `BOARD::GetBoardPolygonOutlines( aOutlines,
//!   true )` (`board.cpp:3324`) as called by `ZONE_FILLER::Fill`
//!   (`aIncludeNPTHAsOutlines = false`, `aAllowUseArcsInPolygons = false`,
//!   null error handler) including the final `aOutlines.Simplify()`.
//! * [`build_board_polygon_outlines`] — `BuildBoardPolygonOutlines`
//!   (`convert_shape_list_to_polygon.cpp:1318`).
//! * [`convert_outline_to_polygon`] — `ConvertOutlineToPolygon`
//!   (`convert_shape_list_to_polygon.cpp:1074`).
//!
//! NOTE(kicad parity): all `OUTLINE_ERROR_HANDLER` plumbing is omitted; every
//! caller relevant to the zone filler passes a null handler, and the handler
//! never influences the produced vertices (only the user-visible messages and
//! one early-out that requires a non-null handler).  The `shapeOwners` map of
//! the C++ exists purely to feed that error reporting and is omitted too.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use kicad_connectivity::effective_shape::pad_effective_shape;
use kicad_core::base_units::PCB_IU_SCALE;
use kicad_drc::board_adapter::append_shape_to_polyset;
use kicad_eda::eda_shape::ShapeT;
use kicad_math::box2::Box2I;
use kicad_math::eda_angle::{ANGLE_180, ANGLE_360, ANGLE_90};
use kicad_math::seg::Seg;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_line_chain::{Intersection, ShapeLineChain};
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::vector2d::{lexicographical_compare, Vector2I};
use kicad_pcb::board::{Board, BoardDrawingItem, TrackItem};
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pad::Pad;
use kicad_pcb::pcb_shape::PcbShape;

/// `BOARD::GetBoardPolygonOutlines( aOutlines, true )` (`board.cpp:3324`).
///
/// The zone filler calls the C++ with `aErrorHandler = nullptr`,
/// `aAllowUseArcsInPolygons = false` and `aIncludeNPTHAsOutlines = false`, so
/// the NPTH knock-out pass is not ported.  The final `aOutlines.Simplify()`
/// (`board.cpp:3359`) is applied here.
pub fn board_polygon_outlines(board: &Board, outlines: &mut ShapePolySet) -> bool {
    // max dist from one endPt to next startPt: use the current value
    let chaining_epsilon = board.outlines_chaining_epsilon;

    let success = build_board_polygon_outlines(
        board,
        outlines,
        board.design_settings.max_error,
        chaining_epsilon,
        true,  // aInferOutlineIfNecessary
        false, // aAllowUseArcsInPolygons
    );

    // Make polygon strictly simple to avoid issues (especially in 3D viewer)
    outlines.simplify();

    success
}

/// `BuildBoardPolygonOutlines` (`convert_shape_list_to_polygon.cpp:1318`).
pub fn build_board_polygon_outlines(
    board: &Board,
    outlines: &mut ShapePolySet,
    error_max: i32,
    chaining_epsilon: i32,
    infer_outline_if_necessary: bool,
    allow_use_arcs_in_polygons: bool,
) -> bool {
    // `PCB_TYPE_COLLECTOR::Collect( aBoard, { PCB_SHAPE_T } )`: BOARD::Visit
    // iterates footprints first (each footprint's drawings in order), then
    // the board drawings (`board.cpp:2458`, `footprint.cpp:2649`).
    let mut items: Vec<&PcbShape> = Vec::new();
    let mut fp_ranges: Vec<(usize, usize)> = Vec::new();

    for fp in &board.footprints {
        let begin = items.len();

        for drawing in &fp.drawings {
            if let FootprintGraphicItem::Shape(shape) = drawing {
                items.push(shape);
            }
        }

        fp_ranges.push((begin, items.len()));
    }

    for drawing in &board.drawings {
        if let BoardDrawingItem::Shape(shape) = drawing {
            items.push(shape);
        }
    }

    // SKIP_STRUCT flags, modelled as a set of indices into `items`; the
    // SCOPED_FLAGS_CLEANER is implicit (the set dies with this call).
    let mut skip: HashSet<usize> = HashSet::new();

    let mut fp_holes = ShapePolySet::new();
    let mut success = false;

    for (fi, fp) in board.footprints.iter().enumerate() {
        let (begin, end) = fp_ranges[fi];

        let fp_seg_list: Vec<usize> = (begin..end)
            .filter(|&i| items[i].item.layer == PcbLayerId::EdgeCuts)
            .collect();

        if !fp_seg_list.is_empty() {
            let mut fp_outlines = ShapePolySet::new();
            success = do_convert_outline_to_polygon(
                &items,
                &fp_seg_list,
                &mut fp_outlines,
                error_max,
                chaining_epsilon,
                false, // aAllowDisjoint
                allow_use_arcs_in_polygons,
                &mut skip,
            );

            // Test to see if we should make holes or outlines.  Holes are
            // made if the footprint has copper outside of a single, closed
            // outline.  If there are multiple outlines, we assume that the
            // footprint edges represent holes as we do not support multiple
            // boards.  Similarly, if any of the footprint pads are located
            // outside of the edges, then the edges are holes
            if success && (is_copper_outside(fp, &fp_outlines) || fp_outlines.outline_count() > 1)
            {
                fp_holes.append_set(&fp_outlines);
            } else {
                // If it wasn't a closed area, or wasn't a hole, the we want
                // to keep the fpSegs in contention for the board outline
                // builds.
                for i in begin..end {
                    skip.remove(&i);
                }
            }
        }
    }

    // Make a working copy of aSegList, because the list is modified during
    // calculations
    let seg_list: Vec<usize> = (0..items.len())
        .filter(|i| !skip.contains(i))
        .filter(|&i| items[i].item.layer == PcbLayerId::EdgeCuts)
        .collect();

    if !seg_list.is_empty() {
        success = do_convert_outline_to_polygon(
            &items,
            &seg_list,
            outlines,
            error_max,
            chaining_epsilon,
            true, // aAllowDisjoint
            allow_use_arcs_in_polygons,
            &mut skip,
        );
    }

    if (!success || outlines.outline_count() == 0) && infer_outline_if_necessary {
        // Couldn't create a valid polygon outline.  Use the board edge cuts
        // bounding box to create a rectangular outline, or, failing that,
        // the bounding box of the items on the board.
        let mut bbbox = board_edges_bounding_box(board, error_max);

        // If null area, uses the global bounding box.
        if bbbox.get_width() == 0 || bbbox.get_height() == 0 {
            bbbox = compute_bounding_box_physical(board, error_max);
        }

        // Ensure non null area. If happen, gives a minimal size.
        if bbbox.get_width() == 0 || bbbox.get_height() == 0 {
            bbbox.inflate(PCB_IU_SCALE.mm_to_iu(1.0));
        }

        outlines.remove_all_contours();
        outlines.new_outline();

        outlines.append(bbbox.get_origin());
        outlines.append(Vector2I::new(bbbox.get_origin().x, bbbox.get_end().y));
        outlines.append(bbbox.get_end());
        outlines.append(Vector2I::new(bbbox.get_end().x, bbbox.get_origin().y));
    }

    if allow_use_arcs_in_polygons {
        for ii in 0..fp_holes.outline_count() {
            let hole_pt = fp_holes.outline(ii).cpoint(0);

            for jj in 0..outlines.outline_count() {
                if outlines.outline(jj).point_inside_chain(hole_pt, 0, false) {
                    let hole = fp_holes.outline(ii).clone();
                    outlines.add_hole(&hole, jj);
                    break;
                }
            }
        }
    } else {
        fp_holes.simplify();
        outlines.boolean_subtract(&fp_holes);
    }

    success
}

/// `ConvertOutlineToPolygon` (`convert_shape_list_to_polygon.cpp:1074`),
/// minus the error-handler parameter (see module NOTE).
pub fn convert_outline_to_polygon(
    shapes: &[&PcbShape],
    polygons: &mut ShapePolySet,
    error_max: i32,
    chaining_epsilon: i32,
    allow_disjoint: bool,
    allow_use_arcs_in_polygons: bool,
) -> bool {
    let list: Vec<usize> = (0..shapes.len()).collect();
    let mut skip = HashSet::new();

    do_convert_outline_to_polygon(
        shapes,
        &list,
        polygons,
        error_max,
        chaining_epsilon,
        allow_disjoint,
        allow_use_arcs_in_polygons,
        &mut skip,
    )
}

/// `doConvertOutlineToPolygon` (`convert_shape_list_to_polygon.cpp:805`).
///
/// `items` is the global shape table; `list` holds the indices forming the
/// shape list to convert; `skip` models the `SKIP_STRUCT` item flags.
#[allow(clippy::too_many_arguments)]
fn do_convert_outline_to_polygon(
    items: &[&PcbShape],
    list: &[usize],
    polygons: &mut ShapePolySet,
    error_max: i32,
    chaining_epsilon: i32,
    allow_disjoint: bool,
    allow_arcs: bool,
    skip: &mut HashSet<usize>,
) -> bool {
    if list.is_empty() {
        return true;
    }

    // NOTE(kicad parity): the C++ iterates `std::set<PCB_SHAPE*>` start
    // candidates ordered by *pointer value* — non-deterministic across runs.
    // We use board insertion order (the order of `list`) instead, which is
    // deterministic and matches the typical allocation order.
    let mut pos_of: HashMap<usize, usize> = HashMap::with_capacity(list.len());

    for (pos, &idx) in list.iter().enumerate() {
        pos_of.insert(idx, pos);
    }

    let mut in_candidates = vec![true; list.len()];
    let mut remaining = list.len();
    let mut cursor = 0usize;

    // Pre-built endpoint table replacing the nanoflann KD-tree
    // (`PCB_SHAPE_ENDPOINTS_ADAPTOR`): (GetStart(), shape), (GetEnd(), shape)
    // for every shape, in list order.
    let mut endpoints: Vec<(Vector2I, usize)> = Vec::with_capacity(list.len() * 2);

    for &idx in list {
        endpoints.push((items[idx].shape.start, idx));
        endpoints.push((items[idx].shape.end, idx));
    }

    // `for( PCB_SHAPE* shape : startCandidates )
    //      shape->ClearFlags( SKIP_STRUCT );`
    for idx in list {
        skip.remove(idx);
    }

    let mut contours: Vec<ShapeLineChain> = Vec::with_capacity(list.len());

    // Process each shape to build contours
    while remaining > 0 {
        while !in_candidates[cursor] {
            cursor += 1;
        }

        let graphic = list[cursor];
        skip.insert(graphic);
        in_candidates[cursor] = false;
        remaining -= 1;

        let mut contour = ShapeLineChain::new();
        contour.set_width(items[graphic].shape.stroke.width);

        // Handle closed shapes (circles, rects, polygons, ellipses)
        if matches!(
            items[graphic].shape.shape,
            ShapeT::Poly | ShapeT::Circle | ShapeT::Rectangle | ShapeT::Ellipse
        ) {
            process_closed_shape(items[graphic], &mut contour, error_max, allow_arcs);
        } else {
            // Build chains for open shapes
            let mut chain: VecDeque<usize> = VecDeque::new();
            chain.push_back(graphic);

            let mut closed = false;
            let mut front_pt = items[graphic].shape.start;
            let mut back_pt = items[graphic].shape.end;

            // `extendChain( true )`, then `extendChain( false )` if not
            // closed.
            for forward in [true, false] {
                if !forward && closed {
                    break;
                }

                let mut curr = if forward {
                    *chain.back().expect("chain is never empty")
                } else {
                    *chain.front().expect("chain is never empty")
                };
                let mut prev = if forward { back_pt } else { front_pt };

                loop {
                    let next = find_next(&endpoints, curr, prev, chaining_epsilon);

                    if let Some(next) = next {
                        if !skip.contains(&next) {
                            skip.insert(next);

                            if let Some(&pos) = pos_of.get(&next) {
                                if in_candidates[pos] {
                                    in_candidates[pos] = false;
                                    remaining -= 1;
                                }
                            }

                            if forward {
                                chain.push_back(next);
                            } else {
                                chain.push_front(next);
                            }

                            let s = items[next].shape.start;
                            let e = items[next].shape.end;
                            prev = if closer_to_first(prev, s, e) { e } else { s };

                            curr = next;
                            continue;
                        }

                        let chain_end = if forward {
                            *chain.front().expect("chain is never empty")
                        } else {
                            *chain.back().expect("chain is never empty")
                        };
                        let chain_pt = if forward { front_pt } else { back_pt };

                        if next == chain_end && close_enough(prev, chain_pt, chaining_epsilon) {
                            closed = true;
                        }
                        // else: the C++ reports "(self-intersecting)" through
                        // the error handler; vertices are unaffected.
                    }

                    if forward {
                        back_pt = prev;
                    } else {
                        front_pt = prev;
                    }

                    break;
                }
            }

            // Process the chain to build the contour
            let first = *chain.front().expect("chain is never empty");

            let start_pt = if chain.len() > 1 {
                let second = *chain.get(1).expect("chain.len() > 1");
                let first_start = items[first].shape.start;

                if close_enough(first_start, items[second].shape.start, chaining_epsilon)
                    || close_enough(first_start, items[second].shape.end, chaining_epsilon)
                {
                    items[first].shape.end
                } else {
                    first_start
                }
            } else {
                items[first].shape.start
            };

            contour.append(start_pt);
            let mut prev_pt = start_pt;

            for &shape_in_chain in &chain {
                process_shape_segment(
                    items[shape_in_chain],
                    &mut contour,
                    &mut prev_pt,
                    error_max,
                    chaining_epsilon,
                    allow_arcs,
                );
            }

            // Handle contour closure
            if close_enough(contour.cpoint(0), contour.clast_point(), chaining_epsilon) {
                if contour.cpoint(0) != contour.clast_point() && contour.point_count() > 2 {
                    if contour.is_arc_end(contour.point_count() - 1) {
                        // Re-aim the closing arc at the contour start point.
                        let arc_idx = contour.arc_index(contour.point_count() - 1);
                        let arc = contour.arc(arc_idx as usize).clone();

                        let sarc = ShapeArc::from_three_points(
                            arc.get_p0(),
                            arc.get_arc_mid(),
                            contour.cpoint(0),
                            0,
                        );

                        let mut arc_chain = ShapeLineChain::new();
                        arc_chain.append_arc_with_accuracy(&sarc, error_max);

                        if !allow_arcs {
                            arc_chain.clear_arcs();
                        }

                        contour.remove_shape(contour.point_count() - 1);
                        contour.append_chain(&arc_chain);
                    } else {
                        let p0 = contour.cpoint(0);
                        contour.set_point(-1, p0);
                    }
                }

                contour.set_closed(true);
            }
            // else: gap — the C++ reports "(not a closed shape)" via the
            // error handler; the contour stays open and fails the closed
            // check below.
        }

        contours.push(contour);
    }

    // Ensure all contours are closed
    for contour in &contours {
        if !contour.is_closed() {
            return false;
        }
    }

    // Generate bounding boxes for hierarchy calculations
    for contour in &mut contours {
        if !contour.cached_bbox().is_valid() {
            contour.generate_bbox_cache();
        }
    }

    // Build contour hierarchy
    let contour_hierarchy = build_contour_hierarchy(&contours);

    let has_malformed_overlap = !allow_arcs && has_overlapping_closed_contours(&contours);

    // Add outlines to polygon set.  With a null error handler the C++ can
    // never fail here (its `return false` is gated on a non-null handler).
    let mut contour_to_outline_idx_map: BTreeMap<usize, i32> = BTreeMap::new();
    add_outlines_to_polygon(
        &contours,
        &contour_hierarchy,
        polygons,
        allow_disjoint,
        &mut contour_to_outline_idx_map,
    );

    // Add holes to polygon set
    add_holes_to_polygon(
        &contours,
        &contour_hierarchy,
        &contour_to_outline_idx_map,
        polygons,
        allow_arcs,
        has_malformed_overlap,
    );

    // Check for self-intersections
    check_self_intersections(polygons)
}

/// `close_enough` (`convert_shape_list_to_polygon.cpp:85`).
fn close_enough(left: Vector2I, right: Vector2I, limit: i32) -> bool {
    (left - right).squared_euclidean_norm() <= Seg::square(limit)
}

/// `closer_to_first` (`convert_shape_list_to_polygon.cpp:99`).
fn closer_to_first(reference: Vector2I, first: Vector2I, second: Vector2I) -> bool {
    (reference - first).squared_euclidean_norm() < (reference - second).squared_euclidean_norm()
}

/// `findNext` (`convert_shape_list_to_polygon.cpp:628`).
///
/// The nanoflann KD-tree 2-NN query is replaced by a deterministic linear
/// scan over all endpoints returning the same two nearest endpoints (squared
/// L2 distances computed in `f64` exactly like `L2_Simple_Adaptor<double>`).
fn find_next(
    endpoints: &[(Vector2I, usize)],
    a_shape: usize,
    point: Vector2I,
    chaining_epsilon: i32,
) -> Option<usize> {
    // Two nearest endpoints: `(squared distance, owner shape)`.
    let mut best: [Option<(f64, usize)>; 2] = [None, None];

    for &(pt, owner) in endpoints {
        let dx = pt.x as f64 - point.x as f64;
        let dy = pt.y as f64 - point.y as f64;
        let d = dx * dx + dy * dy;

        // NOTE(kicad parity): nanoflann breaks exact-distance ties in
        // tree-traversal order (unspecified); we keep the earliest endpoint
        // in insertion order (strict `<` comparisons below).
        match best[0] {
            Some((d0, _)) if d >= d0 => match best[1] {
                Some((d1, _)) if d >= d1 => {}
                _ => best[1] = Some((d, owner)),
            },
            _ => {
                best[1] = best[0];
                best[0] = Some((d, owner));
            }
        }
    }

    best[0]?;

    // Find the closest valid candidate
    let mut closest_graphic: Option<usize> = None;
    let mut closest_dist_sq = chaining_epsilon as f64 * chaining_epsilon as f64;

    for (d, candidate) in best.into_iter().flatten() {
        if candidate == a_shape {
            continue;
        }

        if d < closest_dist_sq {
            closest_dist_sq = d;
            closest_graphic = Some(candidate);
        }
    }

    closest_graphic
}

/// `processClosedShape` (`convert_shape_list_to_polygon.cpp:179`), minus the
/// `aShapeOwners` map (error reporting only — see module NOTE).
fn process_closed_shape(
    shape: &PcbShape,
    contour: &mut ShapeLineChain,
    error_max: i32,
    allow_arcs: bool,
) {
    let es = &shape.shape;

    match es.shape {
        ShapeT::Poly => {
            // `GetPolyShape().CIterate()` iterates the vertices of every
            // outline (holes are not iterated).
            for oi in 0..es.poly.outline_count() {
                let outline = es.poly.outline(oi);

                for ii in 0..outline.point_count() {
                    contour.append(outline.cpoint(ii));
                }
            }

            contour.set_closed(true);
        }
        ShapeT::Circle => {
            let center = es.get_center();
            let radius = es.get_radius();
            let mut start = center;
            start.x += radius;

            let arc360 = ShapeArc::from_center_start_angle(center, start, ANGLE_360, 0);
            contour.append_arc_with_accuracy(&arc360, error_max);
            contour.set_closed(true);

            if !allow_arcs {
                contour.clear_arcs();
            }
        }
        ShapeT::Rectangle => {
            if es.corner_radius > 0 {
                // ROUNDRECT( SHAPE_RECT( start, w, h ), cornerRadius, true ).
                // NOTE(kicad parity): the C++ polygonizes at
                // `aShape->GetMaxError()` which resolves to the board
                // design-settings m_MaxError — identical to `error_max` for
                // every caller we port.
                let mut poly = ShapePolySet::new();
                roundrect_transform_to_polygon(
                    es.start,
                    es.end.x - es.start.x, // GetRectangleWidth()
                    es.end.y - es.start.y, // GetRectangleHeight()
                    es.corner_radius,
                    error_max,
                    &mut poly,
                );

                if poly.outline_count() > 0 {
                    contour.append_chain(poly.outline(0));
                }

                if !allow_arcs {
                    contour.clear_arcs();
                }

                contour.set_closed(true);
            } else {
                for pt in rect_corners(es.start, es.end) {
                    contour.append(pt);
                }

                contour.set_closed(true);
            }
        }
        ShapeT::Ellipse => {
            // NOTE(kicad parity): SHAPE_T::ELLIPSE tessellation is not ported
            // — the Rust EDA_SHAPE model has no ellipse fields and released
            // board files do not contain ellipses.  The contour stays
            // empty/open, so the conversion fails like a malformed outline.
        }
        _ => {}
    }
}

/// `processShapeSegment` (`convert_shape_list_to_polygon.cpp:286`), minus the
/// `aShapeOwners` map (error reporting only — see module NOTE).
fn process_shape_segment(
    shape: &PcbShape,
    contour: &mut ShapeLineChain,
    prev_pt: &mut Vector2I,
    error_max: i32,
    chaining_epsilon: i32,
    allow_arcs: bool,
) {
    let es = &shape.shape;

    match es.shape {
        ShapeT::Segment => {
            let next_pt = if closer_to_first(*prev_pt, es.start, es.end) {
                es.end
            } else {
                es.start
            };

            contour.append(next_pt);
            *prev_pt = next_pt;
        }
        ShapeT::Arc => {
            let mut pstart = es.start;
            let pmid = es.get_arc_mid();
            let mut pend = es.end;

            if !close_enough(*prev_pt, pstart, chaining_epsilon) {
                if !close_enough(*prev_pt, es.end, chaining_epsilon) {
                    return;
                }

                std::mem::swap(&mut pstart, &mut pend);
            }

            pstart = *prev_pt;
            let sarc = ShapeArc::from_three_points(pstart, pmid, pend, 0);
            let mut arc_chain = ShapeLineChain::new();
            arc_chain.append_arc_with_accuracy(&sarc, error_max);

            if !allow_arcs {
                arc_chain.clear_arcs();
            }

            contour.append_chain(&arc_chain);
            *prev_pt = pend;
        }
        ShapeT::Bezier => {
            let (next_pt, reverse) = if closer_to_first(*prev_pt, es.start, es.end) {
                (es.end, false)
            } else {
                (es.start, true)
            };

            // `aShape->RebuildBezierToSegmentsPointsList( aErrorMax )` —
            // computed locally instead of caching on the (immutable) shape.
            let bezier_points = bezier::build_bezier_to_segments_points_list(
                es.start,
                es.bezier_c1,
                es.bezier_c2,
                es.end,
                error_max,
            );

            if reverse {
                for &pt in bezier_points.iter().rev() {
                    if *prev_pt == pt {
                        continue;
                    }

                    contour.append(pt);
                    *prev_pt = pt;
                }
            } else {
                for &pt in &bezier_points {
                    if *prev_pt == pt {
                        continue;
                    }

                    contour.append(pt);
                    *prev_pt = pt;
                }
            }

            *prev_pt = next_pt;
        }
        ShapeT::EllipseArc => {
            // NOTE(kicad parity): SHAPE_T::ELLIPSE_ARC is not ported (no
            // SHAPE_ELLIPSE in the Rust model; released boards don't contain
            // ellipse arcs).  The shape contributes nothing.
        }
        _ => {}
    }
}

/// `EDA_SHAPE::GetRectCorners` (`eda_shape.cpp:2011`).
fn rect_corners(start: Vector2I, end: Vector2I) -> [Vector2I; 4] {
    [
        start,
        Vector2I::new(end.x, start.y),
        end,
        Vector2I::new(start.x, end.y),
    ]
}

/// `ROUNDRECT( SHAPE_RECT, radius, normalize ) :: TransformToPolygon`
/// (`libs/kimath/src/geometry/roundrect.cpp:54/85`), with the
/// `KIGEOM::MakeArcCw90 / MakeArcCw180` corner arcs inlined
/// (`libs/kimath/src/geometry/shape_utils.cpp:239/272`).
fn roundrect_transform_to_polygon(
    pos: Vector2I,
    width: i32,
    height: i32,
    radius: i32,
    max_error: i32,
    out: &mut ShapePolySet,
) {
    // ROUNDRECT ctor with aNormalizeOnCreate = true.
    let mut p0 = pos;
    let mut w = width;
    let mut h = height;

    if w < 0 {
        p0.x += w;
        w = -w;
    }

    if h < 0 {
        p0.y += h;
        h = -h;
    }

    // Ensure radius is compatible with rectangle size
    let min_radius = w.min(h) / 2;
    let r = radius.clamp(0, min_radius.max(0));

    // Roundrects won't have a gazillion points, so we use a higher
    // definition than the typical maxError.
    let max_error5 = max_error / 5;

    let x_edge = w - 2 * r;
    let y_edge = h - 2 * r;

    // Handle degenerate cases where dimensions are invalid: the C++ returns
    // leaving the output buffer untouched (no outline).
    if x_edge < 0 || y_edge < 0 || w <= 0 || h <= 0 {
        return;
    }

    let arc90 = |center: Vector2I, start_offset: Vector2I| {
        ShapeArc::from_center_start_angle(center, center + start_offset, ANGLE_90, 0)
    };
    let arc180 = |center: Vector2I, start_offset: Vector2I| {
        ShapeArc::from_center_start_angle(center, center + start_offset, ANGLE_180, 0)
    };

    let mut outline = ShapeLineChain::new();

    if r == 0 {
        // It's just a rectangle
        outline.append(p0);
        outline.append(p0 + Vector2I::new(w, 0));
        outline.append(p0 + Vector2I::new(w, h));
        outline.append(p0 + Vector2I::new(0, h));
    } else if x_edge == 0 && y_edge == 0 {
        // It's a circle.
        // NOTE(kicad parity): the C++ passes `m_p0 + VECTOR2I( -m_radius, 0 )`
        // as the arc start point (not `m_p0 + ( -r, r )`); ported verbatim.
        let arc = ShapeArc::from_center_start_angle(
            p0 + Vector2I::new(r, r),
            p0 + Vector2I::new(-r, 0),
            ANGLE_360,
            0,
        );
        outline.append_arc_with_accuracy(&arc, max_error5);
    } else {
        // Inner rect: position p0 + (r, r), dimensions x_edge × y_edge.
        let inner = p0 + Vector2I::new(r, r);
        let ne = inner + Vector2I::new(x_edge, 0);
        let se = inner + Vector2I::new(x_edge, y_edge);
        let sw = inner + Vector2I::new(0, y_edge);
        let nw = inner;
        let n_mid = inner + Vector2I::new(x_edge / 2, 0);
        let e_mid = inner + Vector2I::new(x_edge, y_edge / 2);
        let s_mid = inner + Vector2I::new(x_edge / 2, y_edge);
        let w_mid = inner + Vector2I::new(0, y_edge / 2);

        if x_edge > 0 {
            // Either a normal roundrect or an oval with x_edge > 0

            // Start to the right of the top left radius
            outline.append(p0 + Vector2I::new(r, 0));

            // Top side
            outline.append(p0 + Vector2I::new(r + x_edge, 0));

            if y_edge > 0 {
                outline.append_arc_with_accuracy(&arc90(ne, Vector2I::new(0, -r)), max_error5);
                outline.append(p0 + Vector2I::new(w, r + y_edge));
                outline.append_arc_with_accuracy(&arc90(se, Vector2I::new(r, 0)), max_error5);
            } else {
                outline.append_arc_with_accuracy(&arc180(e_mid, Vector2I::new(0, -r)), max_error5);
            }

            // Bottom side
            outline.append(p0 + Vector2I::new(r, h));

            if y_edge > 0 {
                outline.append_arc_with_accuracy(&arc90(sw, Vector2I::new(0, r)), max_error5);
                outline.append(p0 + Vector2I::new(0, r));
                outline.append_arc_with_accuracy(&arc90(nw, Vector2I::new(-r, 0)), max_error5);
            } else {
                outline.append_arc_with_accuracy(&arc180(w_mid, Vector2I::new(0, r)), max_error5);
            }
        } else {
            // x_edge is 0 but y_edge is not, so it's an oval the other way up
            outline.append(p0 + Vector2I::new(0, r));
            outline.append_arc_with_accuracy(&arc180(n_mid, Vector2I::new(-r, 0)), max_error5);
            outline.append(p0 + Vector2I::new(w, r + y_edge));
            outline.append_arc_with_accuracy(&arc180(s_mid, Vector2I::new(r, 0)), max_error5);
        }
    }

    outline.set_closed(true);

    let mut tmp = ShapePolySet::new();
    tmp.add_outline(&outline);
    *out = tmp;
}

/// `buildContourHierarchy` (`convert_shape_list_to_polygon.cpp:429`).
fn build_contour_hierarchy(contours: &[ShapeLineChain]) -> BTreeMap<usize, Vec<usize>> {
    let mut contour_to_parent_indexes_map = BTreeMap::new();

    for (ii, contour) in contours.iter().enumerate() {
        if contour.point_count() < 1 {
            // malformed/empty SHAPE_LINE_CHAIN
            continue;
        }

        let first_pt = contour.cpoint(0);
        let mut parents = Vec::new();

        for (jj, parent_candidate) in contours.iter().enumerate() {
            if jj == ii {
                continue;
            }

            if parent_candidate.point_inside_chain(first_pt, 0, true) {
                parents.push(jj);
            }
        }

        contour_to_parent_indexes_map.insert(ii, parents);
    }

    contour_to_parent_indexes_map
}

/// `addOutlinesToPolygon` (`convert_shape_list_to_polygon.cpp:458`).
///
/// NOTE(kicad parity): with a null error handler the C++ "(multiple board
/// outlines not supported)" early-out is unreachable and every even-parent
/// contour is added regardless of `aAllowDisjoint`; ported as such.
fn add_outlines_to_polygon(
    contours: &[ShapeLineChain],
    contour_hierarchy: &BTreeMap<usize, Vec<usize>>,
    polygons: &mut ShapePolySet,
    _allow_disjoint: bool,
    contour_to_outline_idx_map: &mut BTreeMap<usize, i32>,
) {
    for (&contour_index, parent_indexes) in contour_hierarchy {
        if parent_indexes.len() % 2 == 0 {
            // Even number of parents; top-level outline
            let idx = polygons.add_outline(&contours[contour_index]);
            contour_to_outline_idx_map.insert(contour_index, idx);
        }
    }
}

/// `addHolesToPolygon` (`convert_shape_list_to_polygon.cpp:493`).
fn add_holes_to_polygon(
    contours: &[ShapeLineChain],
    contour_hierarchy: &BTreeMap<usize, Vec<usize>>,
    contour_to_outline_idx_map: &BTreeMap<usize, i32>,
    polygons: &mut ShapePolySet,
    allow_arcs: bool,
    has_malformed_overlap: bool,
) {
    if allow_arcs || !has_malformed_overlap {
        for (&contour_index, parent_indexes) in contour_hierarchy {
            if parent_indexes.len() % 2 == 1 {
                // Odd number of parents; we're a hole in the parent which
                // has one fewer parents
                let hole = &contours[contour_index];

                for &parent_contour_idx in parent_indexes {
                    let Some(parent_parents) = contour_hierarchy.get(&parent_contour_idx) else {
                        continue;
                    };

                    if parent_parents.len() == parent_indexes.len() - 1 {
                        let Some(&outline_idx) =
                            contour_to_outline_idx_map.get(&parent_contour_idx)
                        else {
                            continue;
                        };

                        polygons.add_hole(hole, outline_idx);
                        break;
                    }
                }
            }
        }

        return;
    }

    // Malformed overlapping contours in the polygonized path.
    let mut cutout_candidates = ShapePolySet::new();
    let mut island_candidates = ShapePolySet::new();

    for (&contour_index, parent_indexes) in contour_hierarchy {
        if parent_indexes.is_empty() {
            continue;
        }

        if parent_indexes.len() % 2 == 1 {
            cutout_candidates.add_outline(&contours[contour_index]);
        } else {
            island_candidates.add_outline(&contours[contour_index]);
        }
    }

    if cutout_candidates.outline_count() > 0 {
        cutout_candidates.simplify();
        polygons.boolean_subtract(&cutout_candidates);
    }

    if island_candidates.outline_count() > 0 {
        island_candidates.simplify();
        polygons.boolean_add(&island_candidates);
    }
}

/// `hasOverlappingClosedContours` (`convert_shape_list_to_polygon.cpp:665`).
fn has_overlapping_closed_contours(contours: &[ShapeLineChain]) -> bool {
    for ii in 0..contours.len() {
        for jj in (ii + 1)..contours.len() {
            let mut intersections: Vec<Intersection> = Vec::new();

            if contours[ii].intersect_chain(&contours[jj], &mut intersections, true) != 0 {
                return true;
            }
        }
    }

    false
}

/// `checkSelfIntersections` (`convert_shape_list_to_polygon.cpp:550`) —
/// sorted-segment sweep.
fn check_self_intersections(polygons: &ShapePolySet) -> bool {
    let mut self_intersecting = false;
    let mut segments: Vec<Seg> = Vec::new();

    // `IterateSegmentsWithHoles()`: per polygon, the outline then the holes.
    for ii in 0..polygons.outline_count() {
        let mut push_chain = |chain: &ShapeLineChain| {
            for si in 0..chain.segment_count() {
                let mut segment = chain.csegment(si);

                if lexicographical_compare(segment.a, segment.b) > 0 {
                    std::mem::swap(&mut segment.a, &mut segment.b);
                }

                segments.push(segment);
            }
        };

        push_chain(polygons.outline(ii));

        for jj in 0..polygons.hole_count(ii) {
            push_chain(polygons.hole(ii, jj));
        }
    }

    segments.sort_by(|a, b| {
        let c = lexicographical_compare(a.a, b.a);

        if c != 0 {
            return c.cmp(&0);
        }

        lexicographical_compare(a.b, b.b).cmp(&0)
    });

    for i in 0..segments.len() {
        let seg1 = segments[i];

        for seg2 in segments.iter().skip(i + 1) {
            // NOTE(kicad parity): the C++ `seg2.A > seg1.B` sweep cut-off
            // uses `VECTOR2::operator>` which compares *squared norms*
            // (distance from the origin), not lexicographic order; ported
            // verbatim.
            if seg2.a.squared_euclidean_norm() > seg1.b.squared_euclidean_norm() {
                break;
            }

            // C++ tests exact-duplicate segments first, then endpoint-
            // ignoring intersection; both set the same flag.
            if (seg1.a == seg2.a && seg1.b == seg2.b)
                || (seg1.a == seg2.b && seg1.b == seg2.a)
                || seg1.intersect(seg2, true, false).is_some()
            {
                self_intersecting = true;
            }
        }
    }

    !self_intersecting
}

/// `isCopperOutside` (`convert_shape_list_to_polygon.cpp:105`).
fn is_copper_outside(footprint: &Footprint, shape: &ShapePolySet) -> bool {
    let mut pad_outside = false;

    for pad in &footprint.pads {
        // `pad->Padstack().ForEachUniqueLayer( ... )`
        for layer in pad.padstack.unique_layers() {
            let mut poly = shape.clone_drop_triangulation();

            poly.clear_arcs();

            poly.boolean_intersection(&pad_effective_polygon(pad, layer));

            if poly.outline_count() == 0 {
                pad_outside = true;
            }
        }

        if pad_outside {
            break;
        }
    }

    pad_outside
}

/// `PAD::GetEffectivePolygon( aLayer, ERROR_INSIDE )` stand-in.
///
/// NOTE(kicad parity): the C++ builds the pad polygon through
/// `PAD::TransformShapeToPolygon( ..., maxError, ERROR_INSIDE )`; here we
/// polygonize the connectivity effective-shape primitives via
/// `kicad_drc::board_adapter::append_shape_to_polyset` (fixed 32-segment
/// circles).  `isCopperOutside` only tests whether the intersection with the
/// footprint outline is empty, so the small arc-approximation difference
/// cannot flip the answer for non-degenerate boards.
fn pad_effective_polygon(pad: &Pad, layer: PcbLayerId) -> ShapePolySet {
    let effective = pad_effective_shape(pad, layer);
    let mut poly = ShapePolySet::new();

    for shape in effective.shapes() {
        append_shape_to_polyset(&mut poly, shape, 0);
    }

    poly
}

/// `PCB_SHAPE::GetBoundingBox` / `EDA_SHAPE::getBoundingBox`
/// (`eda_shape.cpp:1541`) — minimal port for the infer-outline fallback.
fn pcb_shape_bbox(shape: &PcbShape, error_max: i32) -> Box2I {
    let es = &shape.shape;
    let mut bbox = Box2I::default();

    match es.shape {
        ShapeT::Rectangle => {
            for pt in rect_corners(es.start, es.end) {
                bbox.merge_point(pt);
            }
        }
        ShapeT::Segment => {
            bbox = Box2I::by_corners(es.start, es.end);
        }
        ShapeT::Circle => {
            bbox = Box2I::by_corners(es.start, es.start);
            bbox.inflate(es.get_radius());
        }
        ShapeT::Arc => {
            // NOTE(kicad parity): the C++ `computeArcBBox` walks quadrant
            // crossings; SHAPE_ARC::BBox is equivalent for this
            // fallback-only use.
            bbox = ShapeArc::from_three_points(es.start, es.get_arc_mid(), es.end, 0).bbox(0);
        }
        ShapeT::Poly => {
            if es.poly.outline_count() > 0 {
                bbox = es.poly.bbox(0);
            }
        }
        ShapeT::Bezier => {
            // NOTE(kicad parity): the C++ merges the cached m_bezierPoints
            // (built at load time); the Rust parser does not cache them, so
            // rebuild at `error_max`.
            for pt in bezier::build_bezier_to_segments_points_list(
                es.start,
                es.bezier_c1,
                es.bezier_c2,
                es.end,
                error_max,
            ) {
                bbox.merge_point(pt);
            }
        }
        _ => {
            bbox = Box2I::by_corners(es.start, es.end);
        }
    }

    bbox.inflate(es.stroke.width.max(0) / 2);
    bbox.normalize();
    bbox
}

/// `BOARD::GetBoardEdgesBoundingBox` = `ComputeBoundingBox( true, true )`
/// (`board.h:1070`, `board.cpp:2351`): bbox of all `Edge_Cuts` PCB_SHAPEs
/// (board drawings and footprint graphics) including their stroke widths.
fn board_edges_bounding_box(board: &Board, error_max: i32) -> Box2I {
    let mut bbox = Box2I::default();

    for drawing in &board.drawings {
        if let BoardDrawingItem::Shape(shape) = drawing {
            if shape.item.layer == PcbLayerId::EdgeCuts {
                bbox.merge(&pcb_shape_bbox(shape, error_max));
            }
        }
    }

    for fp in &board.footprints {
        for drawing in &fp.drawings {
            if let FootprintGraphicItem::Shape(shape) = drawing {
                if shape.item.layer == PcbLayerId::EdgeCuts {
                    bbox.merge(&pcb_shape_bbox(shape, error_max));
                }
            }
        }
    }

    bbox
}

/// `BOARD::ComputeBoundingBox( false, true )` (`board.cpp:2351`) — minimal
/// port for the infer-outline fallback (only reached on outline-less boards).
///
/// NOTE(kicad parity): the layer-visibility / physical-layer masking and the
/// text/dimension items are not modelled; we merge the bboxes of all shapes,
/// footprint graphics and pads, tracks/vias and zone outlines.
fn compute_bounding_box_physical(board: &Board, error_max: i32) -> Box2I {
    let mut bbox = Box2I::default();

    for drawing in &board.drawings {
        if let BoardDrawingItem::Shape(shape) = drawing {
            bbox.merge(&pcb_shape_bbox(shape, error_max));
        }
    }

    for fp in &board.footprints {
        for drawing in &fp.drawings {
            if let FootprintGraphicItem::Shape(shape) = drawing {
                bbox.merge(&pcb_shape_bbox(shape, error_max));
            }
        }

        for pad in &fp.pads {
            for layer in pad.padstack.unique_layers() {
                bbox.merge(&pad_effective_shape(pad, layer).to_compound().bbox(0));
            }
        }
    }

    for track in &board.tracks {
        let (t, extra_pt) = match track {
            TrackItem::Track(t) => (t, None),
            TrackItem::Arc(a) => (&a.track, Some(a.mid)),
            TrackItem::Via(v) => (&v.track, None),
        };

        let mut tb = Box2I::by_corners(t.start, t.end);

        if let Some(mid) = extra_pt {
            tb.merge_point(mid);
        }

        tb.inflate(t.width.max(0) / 2);
        bbox.merge(&tb);
    }

    for zone in &board.zones {
        if zone.poly.outline_count() > 0 {
            bbox.merge(&zone.poly.bbox(0));
        }
    }

    bbox
}

/// `BEZIER_POLY` (`libs/kimath/src/bezier_curves.cpp`) — the cubic
/// Bezier-to-polyline flattener behind
/// `EDA_SHAPE::RebuildBezierToSegmentsPointsList( aMaxError )`
/// (`eda_shape.cpp:1163`) / `buildBezierToSegmentsPointsList`
/// (`eda_shape.cpp:1177`).
///
/// Based on "Fast, Precise Flattening of Cubic Bezier segment offset Curves"
/// (Hain et al.), matching the upstream C++ bug-for-bug so generated outline
/// vertices reproduce KiCad's exactly.  Only the cubic path is ported —
/// `EDA_SHAPE` beziers always have 4 control points (the quadratic branch of
/// `BEZIER_POLY` is unreachable from `EDA_SHAPE`).
pub(crate) mod bezier {
    use kicad_core::math_util::kiround;
    use kicad_math::vector2d::Vector2I;

    /// `VECTOR2D` as used inside `BEZIER_POLY`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct P {
        x: f64,
        y: f64,
    }

    impl P {
        fn new(x: f64, y: f64) -> Self {
            P { x, y }
        }

        fn sub(self, o: P) -> P {
            P::new(self.x - o.x, self.y - o.y)
        }

        fn add(self, o: P) -> P {
            P::new(self.x + o.x, self.y + o.y)
        }

        fn scale(self, s: f64) -> P {
            P::new(self.x * s, self.y * s)
        }

        fn dot(self, o: P) -> f64 {
            self.x * o.x + self.y * o.y
        }

        fn cross(self, o: P) -> f64 {
            self.x * o.y - self.y * o.x
        }

        fn squared_norm(self) -> f64 {
            self.x * self.x + self.y * self.y
        }

        fn is_nan(self) -> bool {
            self.x.is_nan() || self.y.is_nan()
        }
    }

    /// Cubic `BEZIER_POLY` control polygon.
    #[derive(Clone)]
    struct Cubic {
        ctrl: [P; 4],
    }

    impl Cubic {
        fn is_nan(&self) -> bool {
            self.ctrl.iter().any(|p| p.is_nan())
        }

        /// `BEZIER_POLY::isFlat` (`bezier_curves.cpp:123`), 4-point branch.
        fn is_flat(&self, max_error: f64) -> bool {
            let delta = self.ctrl[3].sub(self.ctrl[0]);

            let d21 = self.ctrl[1].sub(self.ctrl[0]);
            let d31 = self.ctrl[2].sub(self.ctrl[0]);

            let cross1 = delta.cross(d21);
            let cross2 = delta.cross(d31);

            let inv_delta_sq = 1.0 / delta.squared_norm();
            let d1 = (cross1 * cross1) * inv_delta_sq;
            let d2 = (cross2 * cross2) * inv_delta_sq;

            let factor = if cross1 * cross2 > 0.0 {
                3.0 / 4.0
            } else {
                4.0 / 9.0
            };
            let f2 = factor * factor;
            let tol = max_error * max_error;

            d1 * f2 <= tol && d2 * f2 <= tol
        }

        /// `BEZIER_POLY::numberOfInflectionPoints` (`bezier_curves.cpp:249`).
        fn number_of_inflection_points(&self) -> i32 {
            let d21 = self.ctrl[1].sub(self.ctrl[0]);
            let d32 = self.ctrl[2].sub(self.ctrl[1]);
            let d43 = self.ctrl[3].sub(self.ctrl[2]);

            let cross1 = d21.cross(d32) * d32.cross(d43);
            let cross2 = d21.cross(d32) * d21.cross(d43);

            if cross1 < 0.0 {
                return 1;
            } else if cross2 > 0.0 {
                return 0;
            }

            let b1 = d21.dot(d32) > 0.0;
            let b2 = d32.dot(d43) > 0.0;

            if b1 ^ b2 {
                return 0;
            }

            -1
        }

        /// `BEZIER_POLY::thirdControlPointDeviation`
        /// (`bezier_curves.cpp:275`).
        fn third_control_point_deviation(&self) -> f64 {
            let delta = self.ctrl[1].sub(self.ctrl[0]);
            let len_sq = delta.squared_norm();

            if len_sq < 1e-6 {
                return 0.0;
            }

            let len = len_sq.sqrt();
            let r = (self.ctrl[1].y - self.ctrl[0].y) / len;
            let s = (self.ctrl[0].x - self.ctrl[1].x) / len;
            let u = (self.ctrl[1].x * self.ctrl[0].y - self.ctrl[0].x * self.ctrl[1].y) / len;

            (r * self.ctrl[2].x + s * self.ctrl[2].y + u).abs()
        }

        /// `BEZIER_POLY::subdivide` (`bezier_curves.cpp:292`), cubic branch.
        fn subdivide(&self, t: f64) -> (Cubic, Cubic) {
            let left_ctrl1 = self.ctrl[0].add(self.ctrl[1].sub(self.ctrl[0]).scale(t));
            let tmp = self.ctrl[1].add(self.ctrl[2].sub(self.ctrl[1]).scale(t));
            let left_ctrl2 = left_ctrl1.add(tmp.sub(left_ctrl1).scale(t));
            let right_ctrl2 = self.ctrl[2].add(self.ctrl[3].sub(self.ctrl[2]).scale(t));
            let right_ctrl1 = tmp.add(right_ctrl2.sub(tmp).scale(t));
            let shared = left_ctrl2.add(right_ctrl1.sub(left_ctrl2).scale(t));

            (
                Cubic {
                    ctrl: [self.ctrl[0], left_ctrl1, left_ctrl2, shared],
                },
                Cubic {
                    ctrl: [shared, right_ctrl1, right_ctrl2, self.ctrl[3]],
                },
            )
        }

        /// `BEZIER_POLY::recursiveSegmentation` (`bezier_curves.cpp:330`).
        fn recursive_segmentation(&self, out: &mut Vec<P>, threshold: f64) {
            let mut stack: Vec<Cubic> = vec![self.clone()];

            while let Some(bezier) = stack.last() {
                if bezier.ctrl[3] == bezier.ctrl[0] {
                    stack.pop();
                } else if bezier.is_flat(threshold) {
                    out.push(bezier.ctrl[3]);
                    stack.pop();
                } else {
                    let (left, right) = bezier.subdivide(0.5);
                    // Mirrors the C++ in-place `*bezier = right; push(left)`.
                    let last = stack.len() - 1;
                    stack[last] = right;
                    stack.push(left);
                }
            }
        }

        /// `BEZIER_POLY::findInflectionPoints` (`bezier_curves.cpp:367`).
        /// Returns `(count, t1, t2)`.
        fn find_inflection_points(&self) -> (i32, f64, f64) {
            let a = P::new(
                -self.ctrl[0].x + 3.0 * self.ctrl[1].x - 3.0 * self.ctrl[2].x + self.ctrl[3].x,
                -self.ctrl[0].y + 3.0 * self.ctrl[1].y - 3.0 * self.ctrl[2].y + self.ctrl[3].y,
            );
            let b = P::new(
                3.0 * self.ctrl[0].x - 6.0 * self.ctrl[1].x + 3.0 * self.ctrl[2].x,
                3.0 * self.ctrl[0].y - 6.0 * self.ctrl[1].y + 3.0 * self.ctrl[2].y,
            );
            let c = P::new(
                -3.0 * self.ctrl[0].x + 3.0 * self.ctrl[1].x,
                -3.0 * self.ctrl[0].y + 3.0 * self.ctrl[1].y,
            );

            let aa = 3.0 * a.cross(b);
            let bb = 3.0 * a.cross(c);
            let cc = b.cross(c);

            let r2 = bb * bb - 4.0 * aa * cc;

            if r2 >= 0.0 && aa != 0.0 {
                let r = r2.sqrt();
                let mut t1 = (-bb + r) / (2.0 * aa);
                let mut t2 = (-bb - r) / (2.0 * aa);

                if (t1 > 0.0 && t1 < 1.0) && (t2 > 0.0 && t2 < 1.0) {
                    if t1 > t2 {
                        std::mem::swap(&mut t1, &mut t2);
                    }

                    if t2 - t1 > 0.00001 {
                        return (2, t1, t2);
                    } else {
                        return (1, t1, 0.0);
                    }
                } else if t1 > 0.0 && t1 < 1.0 {
                    return (1, t1, 0.0);
                } else if t2 > 0.0 && t2 < 1.0 {
                    return (1, t2, 0.0);
                }

                return (0, 0.0, 0.0);
            }

            (0, 0.0, 0.0)
        }

        /// `BEZIER_POLY::cubicParabolicApprox` (`bezier_curves.cpp:436`).
        fn cubic_parabolic_approx(&self, out: &mut Vec<P>, max_error: f64) {
            let mut c = self.clone();

            loop {
                if c.is_nan() {
                    break;
                }

                if c.is_flat(max_error) {
                    out.push(c.ctrl[3]);
                    break;
                }

                let d = c.third_control_point_deviation();
                let t = 2.0 * (max_error / (3.0 * d)).sqrt();

                if t > 1.0 {
                    c.recursive_segmentation(out, max_error);
                    break;
                }

                let (b1, b2) = c.subdivide(t);

                if b1.is_flat(max_error) {
                    out.push(b1.ctrl[3]);
                } else {
                    b1.recursive_segmentation(out, max_error);
                }

                c = b2;
            }
        }

        /// `BEZIER_POLY::getCubicPoly` (`bezier_curves.cpp:511`).
        fn get_cubic_poly(&self, out: &mut Vec<P>, max_error: f64) {
            out.push(self.ctrl[0]);

            if self.number_of_inflection_points() == 0 {
                self.cubic_parabolic_approx(out, max_error);
                return;
            }

            let (num, t1, _t2) = self.find_inflection_points();

            if num == 2 {
                let (sub1, tmp1) = self.subdivide(t1);
                sub1.cubic_parabolic_approx(out, max_error);

                let (num2, t1b, _) = tmp1.find_inflection_points();

                if num2 == 2 || num2 == 1 {
                    let (sub2, sub3) = tmp1.subdivide(t1b);
                    sub2.recursive_segmentation(out, max_error);
                    sub3.cubic_parabolic_approx(out, max_error);
                } else {
                    out.push(tmp1.ctrl[3]);
                }
            } else if num == 1 {
                let (sub1, sub2) = self.subdivide(t1);
                sub1.cubic_parabolic_approx(out, max_error);
                sub2.cubic_parabolic_approx(out, max_error);
            } else {
                self.cubic_parabolic_approx(out, max_error);
            }
        }
    }

    /// `EDA_SHAPE::buildBezierToSegmentsPointsList( aMaxError )`
    /// (`eda_shape.cpp:1177`): `BEZIER_POLY( {start, c1, c2, end} ).GetPoly(
    /// bezierPoints, aMaxError )` (`bezier_curves.cpp:164/580`).
    pub fn build_bezier_to_segments_points_list(
        start: Vector2I,
        c1: Vector2I,
        c2: Vector2I,
        end: Vector2I,
        max_error: i32,
    ) -> Vec<Vector2I> {
        let mut max_error = max_error as f64;

        if max_error <= 0.0 {
            max_error = 10.0;
        }

        let cubic = Cubic {
            ctrl: [
                P::new(start.x as f64, start.y as f64),
                P::new(c1.x as f64, c1.y as f64),
                P::new(c2.x as f64, c2.y as f64),
                P::new(end.x as f64, end.y as f64),
            ],
        };

        let mut buffer: Vec<P> = Vec::new();
        cubic.get_cubic_poly(&mut buffer, max_error);

        buffer
            .into_iter()
            .map(|pt| Vector2I::new(kiround(pt.x), kiround(pt.y)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::base_units::ARC_HIGH_DEF;
    use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

    const QA_PCB: &str = "/root/workspace/kicad/qa/data/pcbnew";

    fn load(rel: &str) -> Board {
        let bytes = std::fs::read(format!("{QA_PCB}/{rel}")).expect("board file");
        parse_board_bytes(&bytes, rel).unwrap_or_else(|e| panic!("parse {rel}: {e:?}"))
    }

    fn edge_shape(t: ShapeT) -> PcbShape {
        let mut s = PcbShape::new(t);
        s.item.layer = PcbLayerId::EdgeCuts;
        // Zero stroke width: SHAPE_LINE_CHAIN::BBox() inflates by width/2
        // (the outline contours carry the source shape width, C++ parity), so
        // exact-coordinate assertions below use width-0 shapes.
        s.shape.stroke.width = 0;
        s
    }

    /// zone_filler.kicad_pcb: a single `gr_rect` on Edge.Cuts from
    /// (130.9624, 31.0134) mm to (185.293, 74.2442) mm — the common
    /// rectangle-only case must yield exactly a 4-corner outline.
    #[test]
    fn zone_filler_board_rectangle_outline() {
        let board = load("zone_filler.kicad_pcb");
        let mut outlines = ShapePolySet::new();
        let ok = board_polygon_outlines(&board, &mut outlines);

        assert!(ok);
        assert_eq!(outlines.outline_count(), 1);
        assert_eq!(outlines.hole_count(0), 0);

        let outline = outlines.outline(0);
        assert_eq!(outline.point_count(), 4);

        let bb = outline.bbox(0);
        assert_eq!(bb.get_origin(), Vector2I::new(130_962_400, 31_013_400));
        assert_eq!(bb.get_end(), Vector2I::new(185_293_000, 74_244_200));
    }

    /// issue8909.kicad_pcb: outline made of chained gr_line/gr_arc segments
    /// with ten gr_circle cutouts (plus arc/line slot cutouts) on Edge.Cuts.
    #[test]
    fn issue8909_outline_with_circular_cutouts() {
        let board = load("issue8909.kicad_pcb");
        let mut outlines = ShapePolySet::new();
        let ok = board_polygon_outlines(&board, &mut outlines);

        assert!(ok);
        assert_eq!(outlines.outline_count(), 1);
        // Oracle (pcbnew 9.0.2 GetBoardPolygonOutlines): 1 outline, 6 holes
        // (5 gr_circle + 1 fp_circle on Edge.Cuts; the arcs round the outline
        // and slot cutouts).
        assert_eq!(outlines.hole_count(0), 6);

        // Plausible bbox: the outline spans roughly 285.75 x 88.9 mm.
        let bb = outlines.bbox(0);
        assert!(bb.get_width() > 280_000_000 && bb.get_width() < 290_000_000);
        assert!(bb.get_height() > 85_000_000 && bb.get_height() < 92_000_000);
    }

    /// Synthetic rectangle outline with a circular cutout: exact
    /// outline/hole classification through the parity-based hierarchy.
    #[test]
    fn rect_with_circle_hole() {
        let mut rect = edge_shape(ShapeT::Rectangle);
        rect.shape.start = Vector2I::new(0, 0);
        rect.shape.end = Vector2I::new(100_000_000, 80_000_000);

        let mut circle = edge_shape(ShapeT::Circle);
        circle.shape.start = Vector2I::new(50_000_000, 40_000_000); // centre
        circle.shape.end = Vector2I::new(60_000_000, 40_000_000); // r = 10 mm

        let shapes: [&PcbShape; 2] = [&rect, &circle];
        let mut poly = ShapePolySet::new();
        let ok = convert_outline_to_polygon(&shapes, &mut poly, ARC_HIGH_DEF, 10_000, true, false);

        assert!(ok);
        assert_eq!(poly.outline_count(), 1);
        assert_eq!(poly.hole_count(0), 1);
        assert_eq!(poly.outline(0).point_count(), 4);
        assert_eq!(
            poly.outline(0).cpoints(),
            rect_corners(rect.shape.start, rect.shape.end)
        );

        // The hole is the polygonized circle: its bbox is within a couple of
        // maxError of the exact diameter.
        let hole_bb = poly.hole(0, 0).bbox(0);
        assert!((hole_bb.get_width() - 20_000_000).abs() <= 2 * ARC_HIGH_DEF as i64);
        assert!((hole_bb.get_height() - 20_000_000).abs() <= 2 * ARC_HIGH_DEF as i64);
        assert!(poly.hole(0, 0).point_count() >= 8);
    }

    /// Segments forming a closed square must chain via the
    /// 2-nearest-endpoint search and produce one closed outline.
    #[test]
    fn chained_segments_form_outline() {
        let corners = [
            Vector2I::new(0, 0),
            Vector2I::new(50_000_000, 0),
            Vector2I::new(50_000_000, 30_000_000),
            Vector2I::new(0, 30_000_000),
        ];

        let mut segs: Vec<PcbShape> = Vec::new();

        for i in 0..4 {
            let mut s = edge_shape(ShapeT::Segment);
            s.shape.start = corners[i];
            s.shape.end = corners[(i + 1) % 4];
            segs.push(s);
        }

        let shapes: Vec<&PcbShape> = segs.iter().collect();
        let mut poly = ShapePolySet::new();
        let ok = convert_outline_to_polygon(&shapes, &mut poly, ARC_HIGH_DEF, 10_000, true, false);

        assert!(ok);
        assert_eq!(poly.outline_count(), 1);
        assert_eq!(poly.hole_count(0), 0);
        assert_eq!(poly.outline(0).point_count(), 4);
        assert_eq!(
            poly.outline(0).bbox(0),
            Box2I::by_corners(corners[0], corners[2])
        );
    }

    /// An open (gappy) chain must fail conversion (`return false` on the
    /// not-closed contour), and `board_polygon_outlines` then infers the
    /// bounding-box outline.
    #[test]
    fn open_chain_fails_then_infers_bbox() {
        let mut a = edge_shape(ShapeT::Segment);
        a.shape.start = Vector2I::new(0, 0);
        a.shape.end = Vector2I::new(50_000_000, 0);

        let mut b = edge_shape(ShapeT::Segment);
        b.shape.start = Vector2I::new(50_000_000, 0);
        b.shape.end = Vector2I::new(50_000_000, 30_000_000);

        let shapes: [&PcbShape; 2] = [&a, &b];
        let mut poly = ShapePolySet::new();
        let ok = convert_outline_to_polygon(&shapes, &mut poly, ARC_HIGH_DEF, 10_000, true, false);
        assert!(!ok);

        // Board-level: same two segments as board drawings → infer fallback.
        let mut board = Board::default();
        board.drawings.push(BoardDrawingItem::Shape(a.clone()));
        board.drawings.push(BoardDrawingItem::Shape(b.clone()));

        let mut outlines = ShapePolySet::new();
        let ok = board_polygon_outlines(&board, &mut outlines);
        assert!(!ok); // C++ returns the (failed) success flag…
        assert_eq!(outlines.outline_count(), 1); // …but infers an outline.

        // GetBoardEdgesBoundingBox includes the stroke widths (0 here).
        let bb = outlines.bbox(0);
        assert_eq!(
            bb,
            Box2I::by_corners(Vector2I::new(0, 0), Vector2I::new(50_000_000, 30_000_000))
        );
    }

    /// Empty board: bbox fallback bottoms out at the ±1 mm inflate.
    #[test]
    fn empty_board_infers_minimal_outline() {
        let board = Board::default();
        let mut outlines = ShapePolySet::new();
        let ok = board_polygon_outlines(&board, &mut outlines);

        assert!(!ok);
        assert_eq!(outlines.outline_count(), 1);

        let bb = outlines.bbox(0);
        assert_eq!(
            bb,
            Box2I::by_corners(
                Vector2I::new(-1_000_000, -1_000_000),
                Vector2I::new(1_000_000, 1_000_000)
            )
        );
    }

    /// Degenerate bezier: collinear control points flatten to the straight
    /// segment with exact endpoints.
    #[test]
    fn bezier_degenerate_straight_line() {
        let pts = bezier::build_bezier_to_segments_points_list(
            Vector2I::new(0, 0),
            Vector2I::new(1_000_000, 0),
            Vector2I::new(2_000_000, 0),
            Vector2I::new(3_000_000, 0),
            ARC_HIGH_DEF,
        );

        assert!(pts.len() >= 2);
        assert_eq!(pts[0], Vector2I::new(0, 0));
        assert_eq!(*pts.last().unwrap(), Vector2I::new(3_000_000, 0));

        for p in &pts {
            assert_eq!(p.y, 0);
        }
    }

    /// Mirror symmetry: negating the control points' y coordinates yields
    /// the point-wise negated polyline (all operations are sign-symmetric).
    #[test]
    fn bezier_mirror_symmetry() {
        let s = Vector2I::new(0, 0);
        let c1 = Vector2I::new(0, 1_000_000);
        let c2 = Vector2I::new(1_000_000, 1_000_000);
        let e = Vector2I::new(1_000_000, 0);

        let pts = bezier::build_bezier_to_segments_points_list(s, c1, c2, e, 5000);
        let neg = |v: Vector2I| Vector2I::new(v.x, -v.y);
        let mirrored =
            bezier::build_bezier_to_segments_points_list(neg(s), neg(c1), neg(c2), neg(e), 5000);

        assert!(pts.len() > 3);
        assert_eq!(mirrored, pts.iter().map(|&p| neg(p)).collect::<Vec<_>>());

        // Endpoints exact, interior within the control hull.
        assert_eq!(pts[0], s);
        assert_eq!(*pts.last().unwrap(), e);

        for p in &pts {
            assert!(p.x >= -1 && p.x <= 1_000_001);
            assert!(p.y >= -1 && p.y <= 1_000_001);
        }
    }

    /// Rounded rectangle on Edge.Cuts (corner-radius ROUNDRECT path): closed
    /// outline whose bbox equals the rectangle.
    #[test]
    fn rounded_rectangle_outline() {
        let mut rect = edge_shape(ShapeT::Rectangle);
        rect.shape.start = Vector2I::new(0, 0);
        rect.shape.end = Vector2I::new(40_000_000, 20_000_000);
        rect.shape.corner_radius = 2_000_000;

        let shapes: [&PcbShape; 1] = [&rect];
        let mut poly = ShapePolySet::new();
        let ok = convert_outline_to_polygon(&shapes, &mut poly, ARC_HIGH_DEF, 10_000, true, false);

        assert!(ok);
        assert_eq!(poly.outline_count(), 1);

        let bb = poly.outline(0).bbox(0);
        // Rounded corners are tangent to all four sides: bbox is exact up to
        // the (max_error/5) arc facet error.
        assert!((bb.get_origin().x).abs() <= ARC_HIGH_DEF);
        assert!((bb.get_origin().y).abs() <= ARC_HIGH_DEF);
        assert!((bb.get_end().x - 40_000_000).abs() <= ARC_HIGH_DEF);
        assert!((bb.get_end().y - 20_000_000).abs() <= ARC_HIGH_DEF);
        // More points than the sharp rectangle: the four corner arcs are
        // tessellated.
        assert!(poly.outline(0).point_count() > 8);
    }
}
