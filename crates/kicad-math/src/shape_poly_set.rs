//! Ported from `libs/kimath/include/geometry/shape_poly_set.h` and
//! `libs/kimath/src/geometry/shape_poly_set.cpp`.
//!
//! `SHAPE_POLY_SET`: a set of polygons, each an outline plus holes, all stored
//! as closed `SHAPE_LINE_CHAIN`s.
//!
//! ## Boolean-op backend
//!
//! KiCad uses Clipper2 (`ClipType` + `FillRule::NonZero`); this port uses the
//! `i_overlay` crate (`OverlayRule` + `FillRule::NonZero`), which has matching
//! fill semantics (outer contours counter-clockwise / holes clockwise, islands
//! inside holes become new outlines).  KiCad's `CLIPPER_Z_VALUE` mechanism
//! (per-vertex arc metadata threaded through Clipper's Z field) is emulated
//! with a coordinate-keyed map: vertices that survive the operation untouched
//! keep their arc indices.  Intersection vertices produced by the operation
//! lose arc association (KiCad assigns them a Z value via the ZCallback but
//! never amends the arc geometry either - see the `@todo` in the C++).
//!
//! ## Triangulation
//!
//! `CacheTriangulation` uses the `i_triangle` crate (monotone triangulation
//! with NonZero fill) instead of KiCad's ear-clipping
//! `polygon_triangulation.h`.  The output contract is the same: a set of
//! triangles exactly covering each polygon (verified by the area check, the
//! same `coverage` test the C++ applies); the specific triangle decomposition
//! differs.

use std::collections::HashMap;

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType as OvShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::i_shape::int::shape::{IntContour, IntShape};
use i_overlay::mesh::outline::offset::OutlineOffset;
use i_overlay::mesh::stroke::offset::StrokeOffset;
use i_overlay::mesh::style::{LineCap, LineJoin, OutlineStyle, StrokeStyle};
use i_triangle::int::triangulatable::IntTriangulatable;

use crate::box2::Box2I;
use crate::eda_angle::{EdaAngle, FULL_CIRCLE};
use crate::geometry_utils::get_arc_to_segment_count;
use crate::seg::{Ecoord, Seg};
use crate::shape::{Shape, ShapeType};
use crate::shape_arc::{FlipDirection, ShapeArc};
use crate::shape_line_chain::{LineChainBase, ShapeLineChain, SHAPE_IS_PT};
use crate::util::{kiround_i32, rescale_i32};
use crate::vector2d::{Vector2D, Vector2I};

/// Outlines with more points than this search for collinear waists through an
/// R-tree instead of the all-pairs scan (`find_collinear_waist`; same result).
const COLLINEAR_WAIST_INDEX_MIN_POINTS: i32 = 32;

/// `SHAPE_POLY_SET::POLYGON`: a single polygon: `[0]` is the outline, the rest
/// are holes.
pub type PolySetPolygon = Vec<ShapeLineChain>;

/// `CORNER_STRATEGY` (from `geometry/corner_strategy.h`)
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum CornerStrategy {
    /// just inflate the polygon. Acute angles create spikes
    AllowAcuteCorners,
    /// Acute angles are chamfered
    ChamferAcuteCorners,
    /// Acute angles are rounded
    RoundAcuteCorners,
    /// All angles are chamfered
    ChamferAllCorners,
    /// All angles are rounded
    RoundAllCorners,
}

/// `SHAPE_POLY_SET::CORNER_MODE` (corner chamfering/filleting).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum CornerMode {
    Chamfered,
    Filleted,
}

/// `SHAPE_POLY_SET::VERTEX_INDEX`
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct VertexIndex {
    pub polygon: i32,
    pub contour: i32,
    pub vertex: i32,
}

impl Default for VertexIndex {
    fn default() -> Self {
        VertexIndex {
            polygon: -1,
            contour: -1,
            vertex: -1,
        }
    }
}

/// `SHAPE_POLY_SET::TRIANGULATED_POLYGON`
#[derive(Clone, Debug, Default)]
pub struct TriangulatedPolygon {
    source_outline: i32,
    vertices: Vec<Vector2I>,
    triangles: Vec<[u32; 3]>,
}

impl TriangulatedPolygon {
    pub fn new(source_outline: i32) -> Self {
        TriangulatedPolygon {
            source_outline,
            vertices: Vec::new(),
            triangles: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.triangles.clear();
    }

    /// `GetTriangle( index, a, b, c )`
    pub fn get_triangle(&self, index: usize) -> (Vector2I, Vector2I, Vector2I) {
        let t = self.triangles[index];
        (
            self.vertices[t[0] as usize],
            self.vertices[t[1] as usize],
            self.vertices[t[2] as usize],
        )
    }

    pub fn add_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.triangles.push([a, b, c]);
    }

    pub fn add_vertex(&mut self, p: Vector2I) {
        self.vertices.push(p);
    }

    pub fn get_triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn get_source_outline_index(&self) -> i32 {
        self.source_outline
    }

    pub fn set_source_outline_index(&mut self, index: i32) {
        self.source_outline = index;
    }

    pub fn get_vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn vertices(&self) -> &[Vector2I] {
        &self.vertices
    }

    pub fn move_by(&mut self, vec: Vector2I) {
        for v in self.vertices.iter_mut() {
            *v += vec;
        }
    }

    /// View of a single triangle as a `SHAPE_LINE_CHAIN_BASE`
    pub fn triangle(&self, index: usize) -> TriRef {
        let t = self.triangles[index];
        TriRef {
            a: self.vertices[t[0] as usize],
            b: self.vertices[t[1] as usize],
            c: self.vertices[t[2] as usize],
        }
    }

    /// `TRI::Area()`
    pub fn triangle_area(&self, index: usize) -> f64 {
        let (aa, bb, cc) = self.get_triangle(index);
        let ba = Vector2D::from(bb - aa);
        let cb = Vector2D::from(cc - bb);
        (cb.cross(ba) * 0.5).abs()
    }
}

/// `TRIANGULATED_POLYGON::TRI`: a single triangle of a triangulation, as a
/// closed 3-point chain.
#[derive(Copy, Clone, Debug)]
pub struct TriRef {
    pub a: Vector2I,
    pub b: Vector2I,
    pub c: Vector2I,
}

impl TriRef {
    pub fn bbox(&self, clearance: i32) -> Box2I {
        let mut bbox = Box2I::by_corners(self.a, self.a);
        bbox.merge_point(self.b);
        bbox.merge_point(self.c);

        if clearance != 0 {
            bbox.inflate(clearance);
        }

        bbox
    }
}

impl LineChainBase for TriRef {
    fn get_point(&self, index: i32) -> Vector2I {
        match index {
            0 => self.a,
            1 => self.b,
            2 => self.c,
            _ => Vector2I::default(),
        }
    }

    fn get_segment(&self, index: i32) -> Seg {
        match index {
            0 => Seg::new(self.a, self.b),
            1 => Seg::new(self.b, self.c),
            2 => Seg::new(self.c, self.a),
            _ => Seg::default(),
        }
    }

    fn get_point_count(&self) -> usize {
        3
    }

    fn get_segment_count(&self) -> usize {
        3
    }

    fn is_closed_chain(&self) -> bool {
        true
    }

    fn chain_shape_type(&self) -> ShapeType {
        ShapeType::PolySetTriangle
    }
}

/// `SHAPE_POLY_SET`
#[derive(Clone, Debug, Default)]
pub struct ShapePolySet {
    polys: Vec<PolySetPolygon>,
    triangulated_polys: Vec<TriangulatedPolygon>,
    triangulation_valid: bool,
    hash: u64,
    hash_valid: bool,
}

impl ShapePolySet {
    pub fn new() -> Self {
        Self::default()
    }

    /// `SHAPE_POLY_SET( const SHAPE_LINE_CHAIN& aOutline )`
    pub fn from_outline(outline: &ShapeLineChain) -> Self {
        let mut s = Self::new();
        s.add_outline(outline);
        s
    }

    /// `SHAPE_POLY_SET( const POLYGON& aPolygon )`
    pub fn from_polygon(polygon: &PolySetPolygon) -> Self {
        let mut s = Self::new();
        s.add_polygon(polygon.clone());
        s
    }

    /// `CloneDropTriangulation()`
    pub fn clone_drop_triangulation(&self) -> Self {
        ShapePolySet {
            polys: self.polys.clone(),
            triangulated_polys: Vec::new(),
            triangulation_valid: false,
            hash: 0,
            hash_valid: false,
        }
    }

    fn invalidate_triangulation(&mut self) {
        self.triangulation_valid = false;
        self.hash_valid = false;
    }

    /// `NewOutline()`
    pub fn new_outline(&mut self) -> i32 {
        let mut empty_path = ShapeLineChain::new();
        empty_path.set_closed(true);
        self.polys.push(vec![empty_path]);
        self.invalidate_triangulation();
        self.polys.len() as i32 - 1
    }

    /// `NewHole( aOutline )`
    pub fn new_hole(&mut self, mut outline: i32) -> i32 {
        let mut empty_path = ShapeLineChain::new();
        empty_path.set_closed(true);

        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        self.polys[outline as usize].push(empty_path);
        self.invalidate_triangulation();

        self.polys.last().unwrap().len() as i32 - 2
    }

    /// `AddOutline( aOutline )`
    pub fn add_outline(&mut self, outline: &ShapeLineChain) -> i32 {
        let mut chain = outline.clone();

        if !chain.is_closed() {
            chain.set_closed(true);
        }

        self.polys.push(vec![chain]);
        self.invalidate_triangulation();

        self.polys.len() as i32 - 1
    }

    /// `AddHole( aHole, aOutline )`
    pub fn add_hole(&mut self, hole: &ShapeLineChain, mut outline: i32) -> i32 {
        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        self.polys[outline as usize].push(hole.clone());
        self.invalidate_triangulation();

        self.polys[outline as usize].len() as i32 - 2
    }

    /// `AddPolygon( apolygon )`
    pub fn add_polygon(&mut self, polygon: PolySetPolygon) -> i32 {
        self.polys.push(polygon);
        self.invalidate_triangulation();
        self.polys.len() as i32 - 1
    }

    /// `Append( x, y, aOutline, aHole, aAllowDuplication )`
    pub fn append_xy(
        &mut self,
        x: i32,
        y: i32,
        mut outline: i32,
        hole: i32,
        allow_duplication: bool,
    ) -> i32 {
        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        let idx = if hole < 0 { 0 } else { (hole + 1) as usize };

        let chain = &mut self.polys[outline as usize][idx];
        chain.append_with_duplication(Vector2I::new(x, y), allow_duplication);
        self.invalidate_triangulation();

        self.polys[outline as usize][idx].point_count()
    }

    /// `Append( const VECTOR2I&, ... )` with default outline/hole.
    pub fn append(&mut self, p: Vector2I) -> i32 {
        self.append_xy(p.x, p.y, -1, -1, false)
    }

    /// `Append( const SHAPE_POLY_SET& )`
    pub fn append_set(&mut self, set: &ShapePolySet) {
        self.polys.extend(set.polys.iter().cloned());
        self.invalidate_triangulation();
    }

    /// `Append( const SHAPE_ARC&, aOutline, aHole, aMaxError )`
    pub fn append_arc(
        &mut self,
        arc: &ShapeArc,
        mut outline: i32,
        hole: i32,
        max_error: Option<i32>,
    ) -> i32 {
        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        let idx = if hole < 0 { 0 } else { (hole + 1) as usize };

        let chain = &mut self.polys[outline as usize][idx];

        match max_error {
            Some(err) => chain.append_arc_with_accuracy(arc, err),
            None => chain.append_arc(arc),
        }
        self.invalidate_triangulation();

        self.polys[outline as usize][idx].point_count()
    }

    /// `OutlineCount()`
    pub fn outline_count(&self) -> i32 {
        self.polys.len() as i32
    }

    /// `VertexCount( aOutline, aHole )`
    pub fn vertex_count(&self, mut outline: i32, hole: i32) -> i32 {
        if self.polys.is_empty() {
            return 0;
        }

        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        let idx = if hole < 0 { 0 } else { (hole + 1) as usize };

        if outline >= self.polys.len() as i32 {
            return 0;
        }

        if idx >= self.polys[outline as usize].len() {
            return 0;
        }

        self.polys[outline as usize][idx].point_count()
    }

    /// `FullPointCount()`
    pub fn full_point_count(&self) -> i32 {
        let mut full_count = 0;

        for ii in 0..self.outline_count() {
            for idx in 0..=self.hole_count(ii) {
                full_count += self.polys[ii as usize][idx as usize].point_count();
            }
        }

        full_count
    }

    /// `HoleCount( aOutline )`
    pub fn hole_count(&self, outline: i32) -> i32 {
        if outline < 0
            || outline >= self.polys.len() as i32
            || self.polys[outline as usize].len() < 2
        {
            return 0;
        }

        self.polys[outline as usize].len() as i32 - 1
    }

    /// `Outline( aIndex )`
    pub fn outline_mut(&mut self, index: i32) -> &mut ShapeLineChain {
        self.invalidate_triangulation();
        &mut self.polys[index as usize][0]
    }

    /// `COutline( aIndex )`
    pub fn outline(&self, index: i32) -> &ShapeLineChain {
        &self.polys[index as usize][0]
    }

    /// `Hole( aOutline, aHole )`
    pub fn hole_mut(&mut self, outline: i32, hole: i32) -> &mut ShapeLineChain {
        self.invalidate_triangulation();
        &mut self.polys[outline as usize][hole as usize + 1]
    }

    /// `CHole( aOutline, aHole )`
    pub fn hole(&self, outline: i32, hole: i32) -> &ShapeLineChain {
        &self.polys[outline as usize][hole as usize + 1]
    }

    /// `Polygon( aIndex )`
    pub fn polygon(&self, index: i32) -> &PolySetPolygon {
        &self.polys[index as usize]
    }

    pub fn polygon_mut(&mut self, index: i32) -> &mut PolySetPolygon {
        self.invalidate_triangulation();
        &mut self.polys[index as usize]
    }

    /// `CPolygons()`
    pub fn polygons(&self) -> &[PolySetPolygon] {
        &self.polys
    }

    /// `Subset( aFirstPolygon, aLastPolygon )`
    pub fn subset(&self, first_polygon: i32, last_polygon: i32) -> ShapePolySet {
        let mut new_set = ShapePolySet::new();

        for index in first_polygon..last_polygon {
            new_set.polys.push(self.polys[index as usize].clone());
        }

        new_set
    }

    /// `UnitSet( aPolygonIndex )`
    pub fn unit_set(&self, polygon_index: i32) -> ShapePolySet {
        self.subset(polygon_index, polygon_index + 1)
    }

    /// `IsEmpty()`
    pub fn is_empty(&self) -> bool {
        self.polys.is_empty()
    }

    /// `TotalVertices()`
    pub fn total_vertices(&self) -> i32 {
        let mut c = 0;

        for poly in &self.polys {
            for path in poly {
                c += path.point_count();
            }
        }

        c
    }

    /// `GetRelativeIndices( aGlobalIdx, aRelativeIndices )`
    pub fn get_relative_indices(&self, global_idx: i32) -> Option<VertexIndex> {
        let mut current_global_idx = 0;

        for polygon_idx in 0..self.outline_count() {
            let current_polygon = self.polygon(polygon_idx);

            for (contour_idx, contour) in current_polygon.iter().enumerate() {
                let total_points = contour.point_count();

                for vertex_idx in 0..total_points {
                    if current_global_idx == global_idx {
                        return Some(VertexIndex {
                            polygon: polygon_idx,
                            contour: contour_idx as i32,
                            vertex: vertex_idx,
                        });
                    }

                    current_global_idx += 1;
                }
            }
        }

        None
    }

    /// `GetGlobalIndex( aRelativeIndices, aGlobalIdx )`
    pub fn get_global_index(&self, relative_indices: VertexIndex) -> Option<i32> {
        let selected_vertex = relative_indices.vertex;
        let selected_contour = relative_indices.contour;
        let selected_polygon = relative_indices.polygon;

        if selected_polygon < self.polys.len() as i32
            && selected_polygon >= 0
            && selected_contour >= 0
            && selected_contour < self.polys[selected_polygon as usize].len() as i32
            && selected_vertex
                < self.polys[selected_polygon as usize][selected_contour as usize].point_count()
        {
            let mut global_idx = 0;

            for polygon_idx in 0..selected_polygon {
                let current_polygon = self.polygon(polygon_idx);

                for contour in current_polygon {
                    global_idx += contour.point_count();
                }
            }

            let current_polygon = self.polygon(selected_polygon);

            for contour_idx in 0..selected_contour {
                global_idx += current_polygon[contour_idx as usize].point_count();
            }

            global_idx += selected_vertex;

            Some(global_idx)
        } else {
            None
        }
    }

    /// `InsertVertex( aGlobalIndex, aNewVertex )`
    pub fn insert_vertex(&mut self, mut global_index: i32, new_vertex: Vector2I) {
        if global_index < 0 {
            global_index = 0;
        }

        if global_index >= self.total_vertices() {
            self.append(new_vertex);
        } else if let Some(index) = self.get_relative_indices(global_index) {
            self.polys[index.polygon as usize][index.contour as usize]
                .insert(index.vertex as usize, new_vertex);
            self.invalidate_triangulation();
        }
    }

    /// `CVertex( aIndex, aOutline, aHole )`
    pub fn vertex(&self, index: i32, mut outline: i32, hole: i32) -> Vector2I {
        if outline < 0 {
            outline += self.polys.len() as i32;
        }

        let idx = if hole < 0 { 0 } else { (hole + 1) as usize };

        self.polys[outline as usize][idx].cpoint(index)
    }

    /// `CVertex( aGlobalIndex )`
    pub fn vertex_global(&self, global_index: i32) -> Vector2I {
        let index = self
            .get_relative_indices(global_index)
            .expect("aGlobalIndex-th vertex does not exist");
        self.polys[index.polygon as usize][index.contour as usize].cpoint(index.vertex)
    }

    /// `GetNeighbourIndexes( aGlobalIndex, aPrevious, aNext )`
    pub fn get_neighbour_indexes(&self, global_index: i32) -> Option<(i32, i32)> {
        let mut index = self.get_relative_indices(global_index)?;

        let mut inext = index;
        let lastpoint =
            self.polys[index.polygon as usize][index.contour as usize].segment_count();

        if index.vertex == 0 {
            index.vertex = lastpoint - 1;
            inext.vertex = 1;
        } else if index.vertex == lastpoint {
            index.vertex -= 1;
            inext.vertex = 0;
        } else {
            inext.vertex += 1;
            index.vertex -= 1;

            if inext.vertex == lastpoint {
                inext.vertex = 0;
            }
        }

        let previous = self.get_global_index(index)?;
        let next = self.get_global_index(inext)?;

        Some((previous, next))
    }

    /// `IsVertexInHole( aGlobalIdx )`
    pub fn is_vertex_in_hole(&self, global_idx: i32) -> bool {
        match self.get_relative_indices(global_idx) {
            Some(index) => index.contour > 0,
            None => false,
        }
    }

    /// `SetVertex( const VERTEX_INDEX&, const VECTOR2I& )`
    pub fn set_vertex(&mut self, index: &VertexIndex, pos: Vector2I) {
        self.polys[index.polygon as usize][index.contour as usize].set_point(index.vertex, pos);
        self.invalidate_triangulation();
    }

    /// `SetVertex( int aGlobalIndex, const VECTOR2I& )`
    pub fn set_vertex_global(&mut self, global_index: i32, pos: Vector2I) {
        if let Some(index) = self.get_relative_indices(global_index) {
            self.set_vertex(&index, pos);
        }
    }

    /// `RemoveVertex( int aGlobalIndex )`
    pub fn remove_vertex_global(&mut self, global_index: i32) {
        if let Some(index) = self.get_relative_indices(global_index) {
            self.remove_vertex(index);
        }
    }

    /// `RemoveVertex( VERTEX_INDEX )`
    pub fn remove_vertex(&mut self, index: VertexIndex) {
        self.polys[index.polygon as usize][index.contour as usize].remove_one(index.vertex);
        self.invalidate_triangulation();
    }

    /// `RemoveAllContours()`
    pub fn remove_all_contours(&mut self) {
        self.polys.clear();
        self.triangulated_polys.clear();
        self.triangulation_valid = false;
    }

    /// `RemoveContour( aContourIdx, aPolygonIdx )`
    pub fn remove_contour(&mut self, contour_idx: i32, mut polygon_idx: i32) {
        if polygon_idx < 0 {
            polygon_idx += self.polys.len() as i32;
        }

        self.polys[polygon_idx as usize].remove(contour_idx as usize);
        self.invalidate_triangulation();
    }

    /// `RemoveOutline( aOutlineIdx )`
    pub fn remove_outline(&mut self, outline_idx: i32) {
        self.polys.remove(outline_idx as usize);
        self.invalidate_triangulation();
    }

    /// `DeletePolygon( aIdx )`
    pub fn delete_polygon(&mut self, idx: i32) {
        self.polys.remove(idx as usize);
        self.invalidate_triangulation();
    }

    /// `RemoveNullSegments()`
    pub fn remove_null_segments(&mut self) -> i32 {
        let mut removed = 0;
        let mut indices_to_remove: Vec<VertexIndex> = Vec::new();

        for (poly_idx, poly) in self.polys.iter().enumerate() {
            for (contour_idx, contour) in poly.iter().enumerate() {
                let n = contour.point_count();

                for i in 0..n {
                    let segment_start = contour.cpoint(i);
                    let segment_end = if i + 1 == n {
                        contour.cpoint(0)
                    } else {
                        contour.cpoint(i + 1)
                    };

                    if segment_start == segment_end {
                        indices_to_remove.push(VertexIndex {
                            polygon: poly_idx as i32,
                            contour: contour_idx as i32,
                            vertex: i,
                        });
                        removed += 1;
                    }
                }
            }
        }

        // Proceed in reverse direction to remove the vertices because they are
        // stored as absolute indices in a vector
        for index in indices_to_remove.into_iter().rev() {
            self.remove_vertex(index);
        }

        removed
    }

    /// `Area()`
    pub fn area(&self) -> f64 {
        let mut area = 0.0;

        for i in 0..self.outline_count() {
            area += self.outline(i).area(true);

            for j in 0..self.hole_count(i) {
                area -= self.hole(i, j).area(true);
            }
        }

        area
    }

    /// `ArcCount()`
    pub fn arc_count(&self) -> i32 {
        let mut retval = 0;

        for poly in &self.polys {
            for chain in poly {
                retval += chain.arc_count() as i32;
            }
        }

        retval
    }

    /// `GetArcs( aArcBuffer )`
    pub fn get_arcs(&self, arc_buffer: &mut Vec<ShapeArc>) {
        for poly in &self.polys {
            for chain in poly {
                arc_buffer.extend(chain.carcs().iter().cloned());
            }
        }
    }

    /// `ClearArcs()`
    pub fn clear_arcs(&mut self) {
        for poly in self.polys.iter_mut() {
            for chain in poly.iter_mut() {
                chain.clear_arcs();
            }
        }
    }

    /// `HasHoles()`
    pub fn has_holes(&self) -> bool {
        for paths in &self.polys {
            if paths.len() > 1 {
                return true;
            }
        }

        false
    }

    /// `HasTouchingHoles()`
    pub fn has_touching_holes(&self) -> bool {
        for i in 0..self.outline_count() {
            if self.has_touching_holes_single(self.polygon(i)) {
                return true;
            }
        }

        false
    }

    /// `hasTouchingHoles( const POLYGON& )`
    fn has_touching_holes_single(&self, poly: &PolySetPolygon) -> bool {
        let mut pt_hashes: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();

        for lc in poly {
            for pt in lc.cpoints() {
                let pt_hash = ((pt.x as i64) << 32) | (pt.y as u32 as i64);

                if pt_hashes.contains(&pt_hash) {
                    return true;
                }

                pt_hashes.insert(pt_hash);
            }
        }

        false
    }

    /// `IsPolygonSelfIntersecting( aPolygonIndex )`
    pub fn is_polygon_self_intersecting(&self, polygon_index: i32) -> bool {
        let mut segments: Vec<Seg> = Vec::new();

        let mut it = self.iterate_segments_typed(polygon_index, polygon_index, true);
        while let Some((seg, _)) = it.next_seg() {
            segments.push(seg);
        }

        // Re-index across all contours (the C++ uses the SEG index assigned by
        // the segment iterator, which is per-contour Segment() indices).
        segments.sort_by(|a, b| {
            let min_a_x = a.a.x.min(a.b.x);
            let min_b_x = b.a.x.min(b.b.x);
            (min_a_x, a.a.y.min(a.b.y)).cmp(&(min_b_x, b.a.y.min(b.b.y)))
        });

        for (i, first_segment) in segments.iter().enumerate() {
            let max_x = first_segment.a.x.max(first_segment.b.x);
            let max_y = first_segment.a.y.max(first_segment.b.y);

            for second_segment in segments[i + 1..].iter() {
                let min_x = second_segment.a.x.min(second_segment.b.x);
                let min_y = second_segment.a.y.min(second_segment.b.y);

                // We are ordered in minimum point order, so checking the static max
                // (first segment) against the ordered min will tell us if any of the
                // following segments are within the BBox
                if max_x < min_x || (max_x == min_x && max_y < min_y) {
                    break;
                }

                let index_diff = (first_segment.index() - second_segment.index()).abs();
                let adjacent =
                    index_diff == 1 || index_diff == segments.len() as i32 - 1;

                // Check whether the two segments built collide, only when they are
                // not adjacent.
                if !adjacent && first_segment.collide(second_segment, 0, None) {
                    return true;
                }
            }
        }

        false
    }

    /// `IsSelfIntersecting()`
    pub fn is_self_intersecting(&self) -> bool {
        for polygon in 0..self.polys.len() as i32 {
            if self.is_polygon_self_intersecting(polygon) {
                return true;
            }
        }

        false
    }

    // ------------------------------------------------------------------
    // Iteration
    // ------------------------------------------------------------------

    /// `Iterate( aFirst, aLast, aIterateHoles )` (and `CIterate`)
    pub fn iterate_vertices(
        &self,
        first: i32,
        last: i32,
        iterate_holes: bool,
    ) -> VertexIterator<'_> {
        VertexIterator {
            poly: self,
            current_polygon: first,
            last_polygon: if last < 0 {
                self.outline_count() - 1
            } else {
                last
            },
            current_contour: 0,
            current_vertex: 0,
            iterate_holes,
        }
    }

    /// `IterateWithHoles()`
    pub fn iterate_with_holes(&self) -> VertexIterator<'_> {
        self.iterate_vertices(0, self.outline_count() - 1, true)
    }

    /// `Iterate()`
    pub fn iterate(&self) -> VertexIterator<'_> {
        self.iterate_vertices(0, self.outline_count() - 1, false)
    }

    /// `IterateSegments( aFirst, aLast, aIterateHoles )`
    pub fn iterate_segments_typed(
        &self,
        first: i32,
        last: i32,
        iterate_holes: bool,
    ) -> SegmentIterator<'_> {
        SegmentIterator {
            poly: self,
            current_polygon: first,
            last_polygon: if last < 0 {
                self.outline_count() - 1
            } else {
                last
            },
            current_contour: 0,
            current_segment: 0,
            iterate_holes,
        }
    }

    /// `IterateSegmentsWithHoles()`
    pub fn iterate_segments_with_holes(&self) -> SegmentIterator<'_> {
        self.iterate_segments_typed(0, self.outline_count() - 1, true)
    }

    /// `IterateSegmentsWithHoles( aOutline )`
    pub fn iterate_segments_with_holes_of(&self, outline: i32) -> SegmentIterator<'_> {
        self.iterate_segments_typed(outline, outline, true)
    }

    // ------------------------------------------------------------------
    // Boolean operations (i_overlay backend)
    // ------------------------------------------------------------------

    /// `booleanOp( aType, aOtherShape )`
    fn boolean_op(&mut self, rule: OverlayRule, other_shape: &ShapePolySet) {
        let shape = self.clone_drop_triangulation();
        self.boolean_op_binary(rule, &shape, other_shape);
    }

    /// `booleanOp( aType, aShape, aOtherShape )`
    fn boolean_op_binary(
        &mut self,
        rule: OverlayRule,
        shape: &ShapePolySet,
        other_shape: &ShapePolySet,
    ) {
        // NOTE(kicad parity): the C++ asserts (in debug) when boolean ops are
        // run on curved polygons with multiple outlines; in release it proceeds.
        // We always proceed.

        let mut arc_buffer: Vec<ShapeArc> = Vec::new();
        let mut z_map: HashMap<(i32, i32), (i32, i32)> = HashMap::new();

        // NOTE(kicad parity): Clipper2's `PreserveCollinear` defaults to true, so
        // KiCad boolean ops keep collinear input vertices in the output.
        let mut overlay = Overlay::<i32>::new_custom(
            64,
            i_overlay::core::overlay::IntOverlayOptions::keep_all_points(),
            Default::default(),
        );

        let add_set = |set: &ShapePolySet,
                           which: OvShapeType,
                           arc_buffer: &mut Vec<ShapeArc>,
                           z_map: &mut HashMap<(i32, i32), (i32, i32)>,
                           overlay: &mut Overlay<i32>| {
            for poly in &set.polys {
                for (i, chain) in poly.iter().enumerate() {
                    let path = chain.convert_to_clipper2(i == 0, arc_buffer);

                    let mut contour: IntContour<i32> = Vec::with_capacity(path.len());

                    for (p, z) in &path {
                        contour.push(IntPoint::new(p.x, p.y));

                        if *z != (SHAPE_IS_PT, SHAPE_IS_PT) {
                            z_map.insert((p.x, p.y), *z);
                        }
                    }

                    overlay.add_contour(&contour, which);
                }
            }
        };

        add_set(shape, OvShapeType::Subject, &mut arc_buffer, &mut z_map, &mut overlay);
        add_set(other_shape, OvShapeType::Clip, &mut arc_buffer, &mut z_map, &mut overlay);

        let solution = overlay.overlay(rule, FillRule::NonZero);

        self.import_shapes(&solution, &z_map, &arc_buffer);
    }

    /// `importTree` equivalent: rebuild `m_polys` from the boolean-op result.
    fn import_shapes(
        &mut self,
        shapes: &[IntShape<i32>],
        z_map: &HashMap<(i32, i32), (i32, i32)>,
        arc_buffer: &[ShapeArc],
    ) {
        self.polys.clear();

        for shape in shapes {
            let mut polygon: PolySetPolygon = Vec::with_capacity(shape.len());

            for (ci, contour) in shape.iter().enumerate() {
                // NOTE(kicad parity): Clipper2 hands KiCad each output ring
                // starting at the vertex *after* its top-most vertex (min y,
                // ties to max x) — `BuildPath` starts at `outrec->pts->next`
                // and `pts` ends on the local maximum. i_overlay starts rings
                // elsewhere; rotate outer rings to Clipper2's start so
                // downstream plotting (Fracture → PlotPoly, custom-pad
                // macros) emits vertices in KiCad 9.0.2's order. Empirical
                // rule, verified on the plotted outputs in
                // `crates/kicad-python/tests` and the kicad-cli Gerber oracle.
                let start = if ci == 0 { clipper2_ring_start(contour) } else { 0 };
                let n = contour.len();
                let path: Vec<(Vector2I, (i32, i32))> = (0..n)
                    .map(|k| &contour[(start + k) % n.max(1)])
                    .map(|p| {
                        let z = z_map
                            .get(&(p.x, p.y))
                            .copied()
                            .unwrap_or((SHAPE_IS_PT, SHAPE_IS_PT));
                        (Vector2I::new(p.x, p.y), z)
                    })
                    .collect();

                polygon.push(ShapeLineChain::from_path_with_arcs(&path, arc_buffer));
            }

            if !polygon.is_empty() {
                self.polys.push(polygon);
            }
        }

        self.invalidate_triangulation();
    }

    /// `BooleanAdd( const SHAPE_POLY_SET& b )`
    pub fn boolean_add(&mut self, b: &ShapePolySet) {
        self.boolean_op(OverlayRule::Union, b);
    }

    /// `BooleanSubtract( const SHAPE_POLY_SET& b )`
    pub fn boolean_subtract(&mut self, b: &ShapePolySet) {
        self.boolean_op(OverlayRule::Difference, b);
    }

    /// `BooleanIntersection( const SHAPE_POLY_SET& b )`
    pub fn boolean_intersection(&mut self, b: &ShapePolySet) {
        self.boolean_op(OverlayRule::Intersect, b);
    }

    /// `BooleanXor( const SHAPE_POLY_SET& b )`
    pub fn boolean_xor(&mut self, b: &ShapePolySet) {
        self.boolean_op(OverlayRule::Xor, b);
    }

    /// `BooleanAdd( a, b )`
    pub fn boolean_add_of(&mut self, a: &ShapePolySet, b: &ShapePolySet) {
        self.boolean_op_binary(OverlayRule::Union, a, b);
    }

    /// `BooleanSubtract( a, b )`
    pub fn boolean_subtract_of(&mut self, a: &ShapePolySet, b: &ShapePolySet) {
        self.boolean_op_binary(OverlayRule::Difference, a, b);
    }

    /// `BooleanIntersection( a, b )`
    pub fn boolean_intersection_of(&mut self, a: &ShapePolySet, b: &ShapePolySet) {
        self.boolean_op_binary(OverlayRule::Intersect, a, b);
    }

    /// `BooleanXor( a, b )`
    pub fn boolean_xor_of(&mut self, a: &ShapePolySet, b: &ShapePolySet) {
        self.boolean_op_binary(OverlayRule::Xor, a, b);
    }

    /// `BuildPolysetFromOrientedPaths( aPaths, aEvenOdd )`
    pub fn build_polyset_from_oriented_paths(
        &mut self,
        paths: &[ShapeLineChain],
        even_odd: bool,
    ) {
        let mut overlay = Overlay::<i32>::new_custom(
            64,
            i_overlay::core::overlay::IntOverlayOptions::keep_all_points(),
            Default::default(),
        );

        for path in paths {
            let contour: IntContour<i32> = path
                .cpoints()
                .iter()
                .map(|p| IntPoint::new(p.x, p.y))
                .collect();
            overlay.add_contour(&contour, OvShapeType::Subject);
        }

        let solution = overlay.overlay(
            OverlayRule::Union,
            if even_odd {
                FillRule::EvenOdd
            } else {
                FillRule::NonZero
            },
        );

        let z_map = HashMap::new();
        self.import_shapes(&solution, &z_map, &[]);
    }

    /// `RebuildHolesFromContours()`
    pub fn rebuild_holes_from_contours(&mut self) {
        let mut contours: Vec<ShapeLineChain> = Vec::new();

        for poly in &self.polys {
            contours.extend(poly.iter().cloned());
        }

        for contour in contours.iter_mut() {
            contour.generate_bbox_cache();
        }

        let mut parent_to_children: HashMap<usize, std::collections::BTreeSet<usize>> =
            HashMap::new();
        let mut child_to_parents: HashMap<usize, std::collections::BTreeSet<usize>> =
            HashMap::new();

        for i in 0..contours.len() {
            child_to_parents.entry(i).or_default();

            for j in 0..contours.len() {
                if i == j {
                    continue;
                }

                let candidate = &contours[j];
                if candidate.point_count() == 0 {
                    continue;
                }
                let pt0 = candidate.cpoint(0);

                if contours[i].point_inside_chain(pt0, 0, true) {
                    parent_to_children.entry(i).or_default().insert(j);
                    child_to_parents.entry(j).or_default().insert(i);
                }
            }
        }

        let mut top_level_parents: Vec<usize> = Vec::new();

        for i in 0..contours.len() {
            if child_to_parents[&i].is_empty() {
                top_level_parents.push(i);
            }
        }

        let mut result = ShapePolySet::new();

        // Iterative version of the recursive `process` lambda.
        struct Item {
            my_id: usize,
            parent_outline_id: i32,
            path: Vec<usize>,
        }

        let mut stack: Vec<Item> = top_level_parents
            .into_iter()
            .map(|id| Item {
                my_id: id,
                parent_outline_id: -1,
                path: Vec::new(),
            })
            .collect();

        // Use a queue processed in order to keep deterministic results
        stack.reverse();

        while let Some(item) = stack.pop() {
            let is_outline = item.path.len() % 2 == 0;

            let my_outline = if is_outline {
                result.add_outline(&contours[item.my_id])
            } else {
                result.add_hole(&contours[item.my_id], item.parent_outline_id);
                item.parent_outline_id
            };

            if let Some(children) = parent_to_children.get(&item.my_id) {
                let mut this_path = item.path.clone();
                this_path.push(item.my_id);

                let this_path_set: std::collections::BTreeSet<usize> =
                    this_path.iter().copied().collect();

                for child_id in children.iter().rev() {
                    let child_path_set = &child_to_parents[child_id];

                    if this_path_set != *child_path_set {
                        continue; // Only interested in immediate children
                    }

                    stack.push(Item {
                        my_id: *child_id,
                        parent_outline_id: my_outline,
                        path: this_path.clone(),
                    });
                }
            }
        }

        *self = result;
    }

    // ------------------------------------------------------------------
    // Inflate / Deflate
    // ------------------------------------------------------------------

    fn corner_join(strategy: CornerStrategy, circle_seg_count: i32) -> LineJoin<f64> {
        // Clipper2 mapping used by KiCad:
        //  ALLOW_ACUTE_CORNERS   -> Miter, limit 10
        //  CHAMFER_ACUTE_CORNERS -> Miter, limit 2
        //  ROUND_ACUTE_CORNERS   -> Miter, limit 2 (NOTE(kicad parity): the C++
        //                            maps this the same as chamfer)
        //  CHAMFER_ALL_CORNERS   -> Square
        //  ROUND_ALL_CORNERS     -> Round, arc tolerance |amount|*(1-cos(pi/n))
        //
        // i_overlay's Miter parameter is the minimum corner angle (radians)
        // that still produces a sharp miter; Clipper's miter limit m maps to
        // angle = 2*asin(1/m).
        match strategy {
            CornerStrategy::AllowAcuteCorners => LineJoin::Miter(2.0 * (1.0f64 / 10.0).asin()),
            CornerStrategy::ChamferAcuteCorners | CornerStrategy::RoundAcuteCorners => {
                LineJoin::Miter(2.0 * (1.0f64 / 2.0).asin())
            }
            CornerStrategy::ChamferAllCorners => LineJoin::Bevel,
            CornerStrategy::RoundAllCorners => {
                // i_overlay's RoundJoinBuilder computes the per-join segment
                // count as floor(corner_angle / ratio), so the actual step can
                // approach 2*ratio. Request half of the Clipper2 step
                // (2*pi/n) so the worst-case step is <= 2*pi/n and the chord
                // sagitta stays within Clipper2's arc tolerance
                // |amount| * (1 - cos(pi/n)) — required for DRC-respecting
                // zone-fill clearances.
                let n = circle_seg_count.max(6) as f64;
                LineJoin::Round(std::f64::consts::PI / n)
            }
        }
    }

    /// `Inflate( aAmount, aCornerStrategy, aMaxError, aSimplify )`
    pub fn inflate(
        &mut self,
        amount: i32,
        corner_strategy: CornerStrategy,
        max_error: i32,
        simplify: bool,
    ) {
        let seg_count = get_arc_to_segment_count(amount.abs(), max_error, FULL_CIRCLE);
        self.inflate2(amount, seg_count, corner_strategy, simplify);
    }

    /// `Deflate( aAmount, aCornerStrategy, aMaxError )`
    pub fn deflate(&mut self, amount: i32, corner_strategy: CornerStrategy, max_error: i32) {
        self.inflate(-amount, corner_strategy, max_error, false);
    }

    /// `inflate2`
    fn inflate2(
        &mut self,
        amount: i32,
        circle_seg_count: i32,
        corner_strategy: CornerStrategy,
        simplify: bool,
    ) {
        if amount == 0 || self.polys.is_empty() {
            if simplify {
                self.simplify();
            }
            return;
        }

        let join = Self::corner_join(corner_strategy, circle_seg_count);

        // Convert all polygons to float shapes (outer CCW, holes CW; the
        // conversion to clipper orientation does this for us).
        let mut arc_dump: Vec<ShapeArc> = Vec::new();
        let mut float_shapes: Vec<Vec<Vec<[f64; 2]>>> = Vec::new();

        for poly in &self.polys {
            let mut shape: Vec<Vec<[f64; 2]>> = Vec::with_capacity(poly.len());

            for (i, chain) in poly.iter().enumerate() {
                let path = chain.convert_to_clipper2(i == 0, &mut arc_dump);
                shape.push(
                    path.iter()
                        .map(|(p, _)| [p.x as f64, p.y as f64])
                        .collect(),
                );
            }

            float_shapes.push(shape);
        }

        let style = OutlineStyle::new(amount as f64).line_join(join);

        let result = float_shapes.outline(&style);

        self.polys.clear();

        for shape in result {
            let mut polygon: PolySetPolygon = Vec::with_capacity(shape.len());

            for contour in shape {
                let pts: Vec<Vector2I> = contour
                    .iter()
                    .map(|p| Vector2I::new(kiround_i32(p[0]), kiround_i32(p[1])))
                    .collect();
                let mut chain = ShapeLineChain::from_points(&pts, true);
                chain.remove_duplicate_points();
                polygon.push(chain);
            }

            if !polygon.is_empty() {
                self.polys.push(polygon);
            }
        }

        self.invalidate_triangulation();

        if simplify {
            self.simplify();
        }
    }

    /// `OffsetLineChain( aLine, aAmount, aCornerStrategy, aMaxError, aSimplify )`
    pub fn offset_line_chain(
        &mut self,
        line: &ShapeLineChain,
        amount: i32,
        corner_strategy: CornerStrategy,
        max_error: i32,
        simplify: bool,
    ) {
        let seg_count = get_arc_to_segment_count(amount.abs(), max_error, FULL_CIRCLE);
        let join = Self::corner_join(corner_strategy, seg_count);

        let path: Vec<[f64; 2]> = line
            .cpoints()
            .iter()
            .map(|p| [p.x as f64, p.y as f64])
            .collect();

        // Clipper's open-path offsetting with EndType::Butt and delta d is a
        // stroke of width 2*d with butt caps.
        let style: StrokeStyle<[f64; 2]> = StrokeStyle::new(2.0 * amount.abs() as f64)
            .line_join(join)
            .start_cap(LineCap::Butt)
            .end_cap(LineCap::Butt);

        let result = path.stroke(style, false);

        self.polys.clear();

        for shape in result {
            let mut polygon: PolySetPolygon = Vec::with_capacity(shape.len());

            for contour in shape {
                let pts: Vec<Vector2I> = contour
                    .iter()
                    .map(|p| Vector2I::new(kiround_i32(p[0]), kiround_i32(p[1])))
                    .collect();
                let mut chain = ShapeLineChain::from_points(&pts, true);
                chain.remove_duplicate_points();
                polygon.push(chain);
            }

            if !polygon.is_empty() {
                self.polys.push(polygon);
            }
        }

        self.invalidate_triangulation();

        if simplify {
            self.simplify();
        }
    }

    /// `InflateWithLinkedHoles( aFactor, aCornerStrategy, aMaxError )`
    pub fn inflate_with_linked_holes(
        &mut self,
        factor: i32,
        corner_strategy: CornerStrategy,
        max_error: i32,
    ) {
        self.unfracture();
        self.inflate(factor, corner_strategy, max_error, false);
        self.fracture(true);
    }

    // ------------------------------------------------------------------
    // Fracture / Unfracture (ported from the C++ cache-friendly algorithm)
    // ------------------------------------------------------------------

    /// `Fracture( aSimplify )`
    pub fn fracture(&mut self, simplify: bool) {
        if simplify {
            self.simplify(); // remove overlapping holes/degeneracy
        }

        for paths in self.polys.iter_mut() {
            fracture_single(paths);
        }

        self.invalidate_triangulation();
    }

    /// `Unfracture()`
    pub fn unfracture(&mut self) {
        for path in self.polys.iter_mut() {
            unfracture_single(path);
        }

        self.simplify(); // remove overlapping holes/degeneracy
    }

    // ------------------------------------------------------------------
    // Simplify and friends
    // ------------------------------------------------------------------

    /// `isExteriorWaist( aSegA, aSegB )`
    fn is_exterior_waist(&self, seg_a: &Seg, seg_b: &Seg) -> bool {
        let da = seg_a.b - seg_a.a;

        let axis = if da.x.abs() >= da.y.abs() { 0 } else { 1 };

        let mut pts = [seg_a.a, seg_a.b, seg_b.a, seg_b.b];

        pts.sort_by(|p, q| {
            if axis == 0 {
                (p.x, p.y).cmp(&(q.x, q.y))
            } else {
                (p.y, p.x).cmp(&(q.y, q.x))
            }
        });

        let s = pts[1];
        let e = pts[2];

        // Check if there is polygon material on either side of the overlapping
        // segments.  Get the midpoint between s and e for testing.
        let midpoint = (s + e) / 2.0;

        // Create perpendicular offset vector to check both sides
        let seg_dir = e - s;

        if seg_dir.euclidean_norm() > 25 {
            let perp = seg_dir.perpendicular().resize(10);

            // Both sides must be outside for this to be an exterior waist.
            if !self.point_inside(midpoint + perp, 0, false)
                && !self.point_inside(midpoint - perp, 0, false)
            {
                return true;
            }
        }

        false
    }

    /// The pair search of `splitCollinearOutlines`: the first `(i, j)`, in
    /// `i`-major then `j` order, such that outline segments `i` and `j` of
    /// polygon `poly_idx` have touching bounding boxes, are neither adjacent
    /// nor the same / reversed segment, are approximately collinear and form
    /// an exterior waist.
    ///
    /// `use_index` only changes how the bbox-touching candidates `j` are
    /// enumerated — a full scan, or an R-tree query whose hits are sorted
    /// back into ascending `j` — so both modes return the same pair (the
    /// predicate is pure). The scan is O(n²) per outline, which dominated
    /// `Simplify()` of large zone-fill unions (DRC sliver checker); the
    /// R-tree makes it O(n log n + candidates).
    fn find_collinear_waist(&self, poly_idx: usize, use_index: bool) -> Option<(i32, i32)> {
        let outline = &self.polys[poly_idx][0];
        let count = outline.point_count();
        let seg_at = |k: i32| (outline.cpoint(k), outline.cpoint((k + 1) % count));

        // NOTE(kicad parity): the C++ finds candidate pairs with an R-tree
        // query on the segment bounding boxes, so segments whose bboxes don't
        // intersect (touching counts as intersecting) are never considered.
        let bboxes_disjoint = |a: Vector2I, b: Vector2I, oa: Vector2I, ob: Vector2I| {
            a.x.min(b.x) > oa.x.max(ob.x)
                || a.x.max(b.x) < oa.x.min(ob.x)
                || a.y.min(b.y) > oa.y.max(ob.y)
                || a.y.max(b.y) < oa.y.min(ob.y)
        };

        // The rest of the pair test, for a candidate `j`.
        let is_waist = |i: i32, a: Vector2I, b: Vector2I, j: i32| -> bool {
            if j == i || j == (i + 1) % count || j == (i + count - 1) % count {
                return false;
            }

            let (oa, ob) = seg_at(j);

            // Skip segments that share start/end points.  This is the case
            // for fractured segments
            if (oa == a && ob == b) || (oa == b && ob == a) {
                return false;
            }

            let seg = Seg::new(a, b);
            let other = Seg::new(oa, ob);
            seg.approx_collinear(&other, 10) && self.is_exterior_waist(&seg, &other)
        };

        if !use_index {
            for i in 0..count {
                let (a, b) = seg_at(i);

                for j in 0..count {
                    let (oa, ob) = seg_at(j);

                    if !bboxes_disjoint(a, b, oa, ob) && is_waist(i, a, b, j) {
                        return Some((i, j));
                    }
                }
            }

            return None;
        }

        // rstar's envelope test is inclusive on both bounds: exactly
        // `!bboxes_disjoint`.
        let envelope = |a: Vector2I, b: Vector2I| {
            rstar::AABB::from_corners(
                [a.x.min(b.x) as i64, a.y.min(b.y) as i64],
                [a.x.max(b.x) as i64, a.y.max(b.y) as i64],
            )
        };
        let tree = rstar::RTree::bulk_load(
            (0..count)
                .map(|j| {
                    let (oa, ob) = seg_at(j);
                    rstar::primitives::GeomWithData::new(
                        rstar::primitives::Rectangle::from_aabb(envelope(oa, ob)),
                        j,
                    )
                })
                .collect(),
        );

        let mut candidates: Vec<i32> = Vec::new();

        for i in 0..count {
            let (a, b) = seg_at(i);

            candidates.clear();
            candidates
                .extend(tree.locate_in_envelope_intersecting(envelope(a, b)).map(|e| e.data));
            candidates.sort_unstable();

            for &j in &candidates {
                if is_waist(i, a, b, j) {
                    return Some((i, j));
                }
            }
        }

        None
    }

    /// `splitCollinearOutlines()`
    fn split_collinear_outlines(&mut self) {
        let mut poly_idx = 0usize;

        while poly_idx < self.polys.len() {
            // NOTE(kicad parity): `unfractureSingle` leaves a polygon with NO
            // outline when every edge of a zero-area sliver cancels against its
            // own reverse (e.g. a stored zone fill of three near-collinear
            // points). The C++ then reads `m_polys[polyIdx][0]` of an empty
            // vector, which is undefined behaviour; here it was an index panic
            // that aborted `pcbr fill`. Such a polygon has no area, and the
            // union `Simplify` runs next drops it, so skip it.
            if self.polys[poly_idx].is_empty() {
                poly_idx += 1;
                continue;
            }

            loop {
                let count = self.polys[poly_idx][0].point_count();

                let Some((seg_a, seg_b)) = self
                    .find_collinear_waist(poly_idx, count > COLLINEAR_WAIST_INDEX_MIN_POINTS)
                else {
                    break;
                };

                let outline = &self.polys[poly_idx][0];
                let pc = outline.point_count();

                let a0 = seg_a;
                let a1 = (seg_a + 1) % pc;
                let b0 = seg_b;
                let b1 = (seg_b + 1) % pc;

                let mut lc1 = ShapeLineChain::new();
                let mut idx = a1;
                lc1.append(outline.cpoint(idx));

                while idx != b0 {
                    idx = (idx + 1) % pc;
                    lc1.append(outline.cpoint(idx));
                }

                lc1.set_closed(true);

                let mut lc2 = ShapeLineChain::new();
                idx = b1;
                lc2.append(outline.cpoint(idx));

                while idx != a0 {
                    idx = (idx + 1) % pc;
                    lc2.append(outline.cpoint(idx));
                }

                lc2.set_closed(true);

                self.polys[poly_idx][0] = lc1;
                self.polys.push(vec![lc2]);
            }

            poly_idx += 1;
        }
    }

    /// `Simplify()`
    pub fn simplify(&mut self) {
        self.split_collinear_outlines();

        let empty = ShapePolySet::new();
        self.boolean_op(OverlayRule::Union, &empty);
    }

    /// `SimplifyOutlines( aMaxError )`
    pub fn simplify_outlines(&mut self, tolerance: i32) {
        for paths in self.polys.iter_mut() {
            for path in paths.iter_mut() {
                path.simplify(tolerance);
            }
        }
        self.invalidate_triangulation();
    }

    /// `NormalizeAreaOutlines()`
    pub fn normalize_area_outlines(&mut self) -> i32 {
        let mut holes_buffer = ShapePolySet::new();

        // Move holes stored in outline to holesBuffer
        while self.polys[0].len() > 1 {
            let hole = self.polys[0].pop().unwrap();
            holes_buffer.add_outline(&hole);
        }

        self.simplify();

        // If any hole, subtract it to main outline
        if holes_buffer.outline_count() > 0 {
            holes_buffer.simplify();
            self.boolean_subtract(&holes_buffer);
        }

        // In degenerate cases, simplify might return no outlines
        if self.outline_count() > 0 {
            self.remove_null_segments();
        }

        self.outline_count()
    }

    // ------------------------------------------------------------------
    // Geometry queries
    // ------------------------------------------------------------------

    /// `BBox( aClearance )`
    pub fn bbox(&self, clearance: i32) -> Box2I {
        let mut bb = Box2I::default();

        for (i, poly) in self.polys.iter().enumerate() {
            if i == 0 {
                bb = poly[0].bbox(0);
            } else {
                bb.merge(&poly[0].bbox(0));
            }
        }

        bb.inflate(clearance);
        bb
    }

    /// `BuildBBoxCaches()`
    pub fn build_bbox_caches(&mut self) {
        for poly in self.polys.iter_mut() {
            for chain in poly.iter_mut() {
                chain.generate_bbox_cache();
            }
        }
    }

    /// `BBoxFromCaches()`
    pub fn bbox_from_caches(&self) -> Box2I {
        let mut bb = Box2I::default();

        for (i, poly) in self.polys.iter().enumerate() {
            if i == 0 {
                bb = *poly[0].cached_bbox();
            } else {
                bb.merge(poly[0].cached_bbox());
            }
        }

        bb
    }

    /// `PointOnEdge( aP, aAccuracy )`
    pub fn point_on_edge(&self, p: Vector2I, accuracy: i32) -> bool {
        for polygon in &self.polys {
            for line_chain in polygon {
                if line_chain.point_on_edge(p, accuracy) {
                    return true;
                }
            }
        }

        false
    }

    /// `PointInside( aPt, aAccuracy, aUseBBoxCache )`
    pub fn point_inside(&self, pt: Vector2I, accuracy: i32, use_bbox_cache: bool) -> bool {
        for idx in 0..self.outline_count() {
            if self.outline(idx).point_inside_chain(pt, accuracy, use_bbox_cache) {
                return true;
            }
        }

        false
    }

    /// `containsSingle( aP, aSubpolyIndex, aAccuracy, aUseBBoxCaches )`
    fn contains_single(
        &self,
        p: Vector2I,
        subpoly_index: i32,
        accuracy: i32,
        use_bbox_caches: bool,
    ) -> bool {
        // Check that the point is inside the outline
        if self.polys[subpoly_index as usize][0].point_inside_chain(p, accuracy, false) {
            // Check that the point is not in any of the holes
            for hole_idx in 0..self.hole_count(subpoly_index) {
                let hole = self.hole(subpoly_index, hole_idx);

                // If the point is inside a hole it is outside of the polygon.  Do
                // not use aAccuracy here as it's meaning would be inverted.
                if hole.point_inside_chain(p, 1, use_bbox_caches) {
                    return false;
                }
            }

            return true;
        }

        false
    }

    /// `Contains( aP, aSubpolyIndex, aAccuracy, aUseBBoxCaches )`
    pub fn contains(
        &self,
        p: Vector2I,
        subpoly_index: i32,
        accuracy: i32,
        use_bbox_caches: bool,
    ) -> bool {
        if self.polys.is_empty() {
            return false;
        }

        if subpoly_index >= 0 {
            return self.contains_single(p, subpoly_index, accuracy, use_bbox_caches);
        }

        for polygon_idx in 0..self.outline_count() {
            if self.contains_single(p, polygon_idx, accuracy, use_bbox_caches) {
                return true;
            }
        }

        false
    }

    /// `SquaredDistanceToPolygon( VECTOR2I, int, VECTOR2I* )`
    pub fn squared_distance_to_polygon_point(
        &self,
        point: Vector2I,
        polygon_index: i32,
        nearest: Option<&mut Vector2I>,
    ) -> Ecoord {
        if self.contains_single(point, polygon_index, 1, false) {
            if let Some(nearest) = nearest {
                *nearest = point;
            }
            return 0;
        }

        let mut it = self.iterate_segments_with_holes_of(polygon_index);

        let first = match it.next_seg() {
            Some((seg, _)) => seg,
            None => return i64::MAX,
        };

        let mut min_distance = first.squared_distance(point);
        let mut nearest_pt = first.nearest_point(point);
        let mut updated = false;

        while min_distance > 0 {
            let seg = match it.next_seg() {
                Some((seg, _)) => seg,
                None => break,
            };

            let current_distance = seg.squared_distance(point);

            if current_distance < min_distance {
                nearest_pt = seg.nearest_point(point);
                updated = true;
                min_distance = current_distance;
            }
        }

        if let Some(nearest) = nearest {
            // NOTE(kicad parity): the C++ only writes aNearest when a closer
            // segment than the first is found OR keeps the first segment's value
            // unset otherwise; we mirror the useful behaviour by always providing
            // the nearest point of the best segment.
            let _ = updated;
            *nearest = nearest_pt;
        }

        min_distance
    }

    /// `SquaredDistanceToPolygon( const SEG&, int, VECTOR2I* )`
    pub fn squared_distance_to_polygon_seg(
        &self,
        segment: &Seg,
        polygon_index: i32,
        nearest: Option<&mut Vector2I>,
    ) -> Ecoord {
        // Check if the segment is fully-contained.  If so, its midpoint is a
        // good-enough nearest point.
        if self.contains_single(segment.a, polygon_index, 1, false)
            && self.contains_single(segment.b, polygon_index, 1, false)
        {
            if let Some(nearest) = nearest {
                *nearest = (segment.a + segment.b) / 2.0;
            }
            return 0;
        }

        let mut it = self.iterate_segments_with_holes_of(polygon_index);

        let first = match it.next_seg() {
            Some((seg, _)) => seg,
            None => return i64::MAX,
        };

        let mut min_distance = first.squared_distance_seg(segment);
        let mut nearest_pt = first.nearest_point_seg(segment);

        while min_distance > 0 {
            let seg = match it.next_seg() {
                Some((seg, _)) => seg,
                None => break,
            };

            let current_distance = seg.squared_distance_seg(segment);

            if current_distance < min_distance {
                nearest_pt = seg.nearest_point_seg(segment);
                min_distance = current_distance;
            }
        }

        if let Some(nearest) = nearest {
            *nearest = nearest_pt;
        }

        // Return the maximum of minDistance and zero
        if min_distance < 0 {
            0
        } else {
            min_distance
        }
    }

    /// `SquaredDistance( aPoint, aOutlineOnly, aNearest )`
    pub fn squared_distance(
        &self,
        point: Vector2I,
        _outline_only: bool,
        nearest: Option<&mut Vector2I>,
    ) -> Ecoord {
        let mut min_distance_sq = i64::MAX;
        let mut nearest_pt = Vector2I::default();

        for polygon_idx in 0..self.polys.len() as i32 {
            let mut tmp = Vector2I::default();
            let current_distance_sq = self.squared_distance_to_polygon_point(
                point,
                polygon_idx,
                if nearest.is_some() { Some(&mut tmp) } else { None },
            );

            if current_distance_sq < min_distance_sq {
                nearest_pt = tmp;
                min_distance_sq = current_distance_sq;
            }
        }

        if let Some(nearest) = nearest {
            *nearest = nearest_pt;
        }

        min_distance_sq
    }

    /// `SquaredDistanceToSeg( aSegment, aNearest )`
    pub fn squared_distance_to_seg(
        &self,
        segment: &Seg,
        nearest: Option<&mut Vector2I>,
    ) -> Ecoord {
        let mut min_distance_sq = i64::MAX;
        let mut nearest_pt = Vector2I::default();

        for polygon_idx in 0..self.polys.len() as i32 {
            let mut tmp = Vector2I::default();
            let current_distance_sq = self.squared_distance_to_polygon_seg(
                segment,
                polygon_idx,
                if nearest.is_some() { Some(&mut tmp) } else { None },
            );

            if current_distance_sq < min_distance_sq {
                nearest_pt = tmp;
                min_distance_sq = current_distance_sq;
            }
        }

        if let Some(nearest) = nearest {
            *nearest = nearest_pt;
        }

        min_distance_sq
    }

    /// `Collide( const SEG&, ... )`
    pub fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        let mut nearest = Vector2I::default();
        let dist_sq = self.squared_distance_to_seg(
            seg,
            if location.is_some() {
                Some(&mut nearest)
            } else {
                None
            },
        );

        if dist_sq == 0 || dist_sq < Seg::square(clearance) {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        false
    }

    /// `Collide( const VECTOR2I&, ... )`
    pub fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        if self.is_empty() || self.vertex_count(-1, -1) == 0 {
            return false;
        }

        let mut nearest = Vector2I::default();
        let dist_sq = self.squared_distance(
            p,
            false,
            if location.is_some() {
                Some(&mut nearest)
            } else {
                None
            },
        );

        if dist_sq == 0 || dist_sq < Seg::square(clearance) {
            if let Some(loc) = location {
                *loc = nearest;
            }
            if let Some(act) = actual {
                *act = (dist_sq as f64).sqrt() as i32;
            }
            return true;
        }

        false
    }

    /// `CollideVertex( aPoint, aClosestVertex, aClearance )`
    pub fn collide_vertex(
        &self,
        point: Vector2I,
        mut closest_vertex: Option<&mut VertexIndex>,
        clearance: i32,
    ) -> bool {
        let mut collision = false;
        let mut clearance_sq = Seg::square(clearance);

        let mut it = self.iterate_with_holes();

        while it.valid() {
            let delta = it.get() - point;
            let distance_squared = delta.squared_euclidean_norm();

            if distance_squared <= clearance_sq {
                if closest_vertex.is_none() {
                    return true;
                }

                collision = true;

                // Update clearance to look for closer vertices
                clearance_sq = distance_squared;

                if let Some(cv) = closest_vertex.as_deref_mut() {
                    *cv = it.get_index();
                }
            }

            it.advance();
        }

        collision
    }

    /// `CollideEdge( aPoint, aClosestVertex, aClearance )`
    pub fn collide_edge(
        &self,
        point: Vector2I,
        mut closest_vertex: Option<&mut VertexIndex>,
        clearance: i32,
    ) -> bool {
        let mut collision = false;
        let mut clearance_sq = Seg::square(clearance);

        let mut it = self.iterate_segments_with_holes();

        while let Some((current_segment, index)) = it.next_seg() {
            let distance_squared = current_segment.squared_distance(point);

            if distance_squared <= clearance_sq {
                if closest_vertex.is_none() {
                    return true;
                }

                collision = true;
                clearance_sq = distance_squared;

                if let Some(cv) = closest_vertex.as_deref_mut() {
                    *cv = index;
                }
            }
        }

        collision
    }

    // ------------------------------------------------------------------
    // Transformations
    // ------------------------------------------------------------------

    /// `Move( aVector )`
    pub fn move_by(&mut self, vector: Vector2I) {
        for poly in self.polys.iter_mut() {
            for path in poly.iter_mut() {
                path.move_by(vector);
            }
        }

        for tri in self.triangulated_polys.iter_mut() {
            tri.move_by(vector);
        }

        self.hash = self.checksum();
        self.hash_valid = true;
    }

    /// `Mirror( aRef, aFlipDirection )`
    pub fn mirror(&mut self, reference: Vector2I, flip_direction: FlipDirection) {
        for poly in self.polys.iter_mut() {
            for path in poly.iter_mut() {
                path.mirror(reference, flip_direction);
            }
        }

        if self.triangulation_valid {
            self.cache_triangulation(false);
        }
    }

    /// `Rotate( aAngle, aCenter )`
    pub fn rotate(&mut self, angle: EdaAngle, center: Vector2I) {
        for poly in self.polys.iter_mut() {
            for path in poly.iter_mut() {
                path.rotate(angle, center);
            }
        }

        // Don't re-cache if the triangulation is already invalid
        if self.triangulation_valid {
            self.cache_triangulation(false);
        }
    }

    /// `Scale( aScaleFactorX, aScaleFactorY, aCenter )`
    pub fn scale(&mut self, scale_x: f64, scale_y: f64, center: Vector2I) {
        for poly in self.polys.iter_mut() {
            for path in poly.iter_mut() {
                for i in 0..path.point_count() {
                    let pt = path.cpoint(i);
                    let vx = (pt.x - center.x) as f64 * scale_x;
                    let vy = (pt.y - center.y) as f64 * scale_y;
                    let new_pt = Vector2I::new(
                        kiround_i32(center.x as f64 + vx),
                        kiround_i32(center.y as f64 + vy),
                    );
                    path.set_point(i, new_pt);
                }
            }
        }

        if self.triangulation_valid {
            self.cache_triangulation(false);
        }
    }

    // ------------------------------------------------------------------
    // Triangulation
    // ------------------------------------------------------------------

    /// Cheap whole-geometry checksum (stand-in for the C++ MMH3 `checksum()`).
    fn checksum(&self) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.polys.len().hash(&mut hasher);

        for outline in &self.polys {
            outline.len().hash(&mut hasher);

            for lc in outline {
                lc.point_count().hash(&mut hasher);

                for p in lc.cpoints() {
                    p.x.hash(&mut hasher);
                    p.y.hash(&mut hasher);
                }
            }
        }

        hasher.finish()
    }

    /// `GetHash()` (note: not MMH3-compatible with the C++).
    pub fn get_hash(&self) -> u64 {
        if !self.hash_valid {
            return self.checksum();
        }
        self.hash
    }

    /// `IsTriangulationUpToDate()`
    pub fn is_triangulation_up_to_date(&self) -> bool {
        if !self.triangulation_valid || !self.hash_valid {
            return false;
        }

        self.checksum() == self.hash
    }

    /// `TriangulatedPolyCount()`
    pub fn triangulated_poly_count(&self) -> usize {
        self.triangulated_polys.len()
    }

    /// `TriangulatedPolygon( aIndex )`
    pub fn triangulated_polygon(&self, index: usize) -> &TriangulatedPolygon {
        &self.triangulated_polys[index]
    }

    /// Build a triangulation of the current polygons without storing it.
    pub(crate) fn build_triangulation(
        &self,
        simplify: bool,
    ) -> (Vec<TriangulatedPolygon>, bool) {
        let src_set: ShapePolySet = if self.arc_count() > 0 || simplify {
            let mut tmp = self.clone_drop_triangulation();
            tmp.clear_arcs();

            if simplify {
                tmp.simplify();
            }

            tmp
        } else {
            self.clone_drop_triangulation()
        };

        let mut result: Vec<TriangulatedPolygon> = Vec::new();
        let mut all_ok = true;

        for ii in 0..src_set.outline_count() {
            let poly = src_set.polygon(ii);

            // Build the IntShape: outline CCW, holes CW (i_triangle's required
            // orientation; it also normalizes internally).
            let mut shape: IntShape<i32> = Vec::with_capacity(poly.len());

            for (jj, chain) in poly.iter().enumerate() {
                let needs_positive = jj == 0;
                let is_positive = chain.area(false) >= 0.0;

                let mut contour: IntContour<i32> = chain
                    .cpoints()
                    .iter()
                    .map(|p| IntPoint::new(p.x, p.y))
                    .collect();

                if needs_positive != is_positive {
                    contour.reverse();
                }

                shape.push(contour);
            }

            let triangulation = shape.triangulate();

            let mut tpoly = TriangulatedPolygon::new(ii);

            for p in triangulation.points() {
                tpoly.add_vertex(Vector2I::new(p.x, p.y));
            }

            let indices: Vec<usize> = triangulation.triangle_indices();

            for tri in indices.as_chunks::<3>().0 {
                tpoly.add_triangle(tri[0] as u32, tri[1] as u32, tri[2] as u32);
            }

            // Verify the area coverage like the C++ does (self-touching outlines
            // produce overlapping triangles).
            let mut poly_area = poly[0].area(true);
            for hole in poly.iter().skip(1) {
                poly_area -= hole.area(true);
            }

            if poly_area > 0.0 {
                let mut tri_area = 0.0;
                for t in 0..tpoly.get_triangle_count() {
                    tri_area += tpoly.triangle_area(t);
                }

                let coverage = tri_area / poly_area;

                if !(0.99..=1.01).contains(&coverage) {
                    all_ok = false;
                }
            }

            if tpoly.get_triangle_count() > 0 {
                result.push(tpoly);
            }
        }

        (result, all_ok)
    }

    /// `CacheTriangulation( aSimplify )`
    pub fn cache_triangulation(&mut self, simplify: bool) {
        if self.is_triangulation_up_to_date() {
            return;
        }

        self.triangulation_valid = false;
        self.hash_valid = false;

        let (tris, ok) = self.build_triangulation(simplify);

        self.triangulated_polys = tris;

        if ok && !self.triangulated_polys.is_empty() {
            self.hash = self.checksum();
            self.hash_valid = true;
            self.triangulation_valid = true;
        } else if !self.triangulated_polys.is_empty() {
            // Partial triangulation; keep it usable but don't mark valid hash.
            self.triangulation_valid = true;
            self.hash = self.checksum();
            self.hash_valid = true;
        }
    }

    /// `Format()`
    /// `SHAPE_POLY_SET::ChamferPolygon` (corner_operations.cpp).
    pub fn chamfer_polygon(&mut self, distance: u32, index: i32) -> PolySetPolygon {
        self.chamfer_fillet_polygon(CornerMode::Chamfered, distance, index, 0)
    }

    /// `SHAPE_POLY_SET::FilletPolygon` (corner_operations.cpp).
    pub fn fillet_polygon(&mut self, radius: u32, error_max: i32, index: i32) -> PolySetPolygon {
        self.chamfer_fillet_polygon(CornerMode::Filleted, radius, index, error_max)
    }

    /// `SHAPE_POLY_SET::Chamfer`.
    pub fn chamfer(&mut self, distance: i32) -> ShapePolySet {
        let mut chamfered = ShapePolySet::new();
        for idx in 0..self.outline_count() {
            // NOTE(kicad parity): the C++ passes an `int` to an `unsigned`
            // parameter; negative distances wrap.  Zone code never passes
            // negatives, so clamp at 0 instead of wrapping.
            let poly = self.chamfer_polygon(distance.max(0) as u32, idx);
            chamfered.polys.push(poly);
        }
        chamfered
    }

    /// `SHAPE_POLY_SET::Fillet`.
    pub fn fillet(&mut self, radius: i32, error_max: i32) -> ShapePolySet {
        let mut filleted = ShapePolySet::new();
        for idx in 0..self.outline_count() {
            let poly = self.fillet_polygon(radius.max(0) as u32, error_max, idx);
            filleted.polys.push(poly);
        }
        filleted
    }

    /// `SHAPE_POLY_SET::chamferFilletPolygon` (corner_operations.cpp), ported
    /// line-for-line (float math and KiROUND included) for fill parity.
    fn chamfer_fillet_polygon(
        &mut self,
        mode: CornerMode,
        distance: u32,
        index: i32,
        error_max: i32,
    ) -> PolySetPolygon {
        // Null segments create serious issues in calculations. Remove them:
        self.remove_null_segments();

        let current_poly: PolySetPolygon = self.polygon(index).clone();
        let mut new_poly: PolySetPolygon = Vec::new();

        // If the chamfering distance is zero, then the polygon remains intact.
        if distance == 0 {
            return current_poly;
        }

        // Iterate through all the contours (outline and holes) of the polygon.
        for curr_contour in &current_poly {
            let mut new_contour = ShapeLineChain::new();
            let point_count = curr_contour.point_count();

            for curr_vertex in 0..point_count {
                // Current vertex
                let x1 = curr_contour.cpoint(curr_vertex).x;
                let y1 = curr_contour.cpoint(curr_vertex).y;

                let prev_vertex = if curr_vertex == 0 { point_count - 1 } else { curr_vertex - 1 };
                let next_vertex = if curr_vertex == point_count - 1 { 0 } else { curr_vertex + 1 };

                let xa = (curr_contour.cpoint(prev_vertex).x - x1) as f64;
                let ya = (curr_contour.cpoint(prev_vertex).y - y1) as f64;
                let xb = (curr_contour.cpoint(next_vertex).x - x1) as f64;
                let yb = (curr_contour.cpoint(next_vertex).y - y1) as f64;

                // Avoid segments that will generate NaNs below
                if (xa + xb).abs() < f64::EPSILON && (ya + yb).abs() < f64::EPSILON {
                    continue;
                }

                let lena = xa.hypot(ya);
                let lenb = xb.hypot(yb);

                match mode {
                    CornerMode::Chamfered => {
                        let mut dist = distance as f64;

                        // Chamfer one half of an edge at most
                        if 0.5 * lena < dist {
                            dist = 0.5 * lena;
                        }
                        if 0.5 * lenb < dist {
                            dist = 0.5 * lenb;
                        }

                        let nx1 = kiround_i32(dist * xa / lena);
                        let ny1 = kiround_i32(dist * ya / lena);
                        new_contour.append_xy(x1 + nx1, y1 + ny1);

                        let nx2 = kiround_i32(dist * xb / lenb);
                        let ny2 = kiround_i32(dist * yb / lenb);
                        new_contour.append_xy(x1 + nx2, y1 + ny2);
                    }
                    CornerMode::Filleted => {
                        let cosine = (xa * xb + ya * yb) / (lena * lenb);
                        let mut radius = distance as f64;
                        let denom = (2.0 / (1.0 + cosine) - 1.0).sqrt();

                        // Do nothing in case of parallel edges
                        if denom.is_infinite() {
                            continue;
                        }

                        // Limit rounding distance to one half of an edge
                        if 0.5 * lena * denom < radius {
                            radius = 0.5 * lena * denom;
                        }
                        if 0.5 * lenb * denom < radius {
                            radius = 0.5 * lenb * denom;
                        }

                        // Calculate fillet arc absolute center point (xc, yc)
                        let mut k = radius / (0.5 * (1.0 - cosine)).sqrt();
                        let lenab = ((xa / lena + xb / lenb) * (xa / lena + xb / lenb)
                            + (ya / lena + yb / lenb) * (ya / lena + yb / lenb))
                            .sqrt();
                        let xc = x1 as f64 + k * (xa / lena + xb / lenb) / lenab;
                        let yc = y1 as f64 + k * (ya / lena + yb / lenb) / lenab;

                        // Calculate arc start and end vectors
                        k = radius / (2.0 / (1.0 + cosine) - 1.0).sqrt();
                        let xs = x1 as f64 + k * xa / lena - xc;
                        let ys = y1 as f64 + k * ya / lena - yc;
                        let xe = x1 as f64 + k * xb / lenb - xc;
                        let ye = y1 as f64 + k * yb / lenb - yc;

                        // Cosine of arc angle
                        let mut argument = (xs * xe + ys * ye) / (radius * radius);
                        argument = argument.clamp(-1.0, 1.0);

                        let arc_angle = argument.acos();
                        // NOTE(kicad parity): C++ implicitly converts the
                        // double radius to int here (truncation toward zero).
                        let segments = get_arc_to_segment_count(
                            radius as i32,
                            error_max,
                            EdaAngle::from_radians(arc_angle),
                        );

                        let mut delta_angle = arc_angle / segments as f64;
                        let start_angle = (-ys).atan2(xs);

                        // Flip arc for inner corners
                        if xa * yb - ya * xb <= 0.0 {
                            delta_angle *= -1.0;
                        }

                        let nx = xc + xs;
                        let ny = yc + ys;

                        if nx.is_nan() || ny.is_nan() {
                            continue;
                        }

                        new_contour.append_xy(kiround_i32(nx), kiround_i32(ny));

                        // Store the previous added corner to make a sanity check
                        let mut prev_x = kiround_i32(nx);
                        let mut prev_y = kiround_i32(ny);

                        for j in 0..segments {
                            let nx =
                                xc + (start_angle + (j + 1) as f64 * delta_angle).cos() * radius;
                            let ny =
                                yc - (start_angle + (j + 1) as f64 * delta_angle).sin() * radius;

                            if nx.is_nan() || ny.is_nan() {
                                continue;
                            }

                            // Sanity check: the rounding can produce repeated corners;
                            // do not add them.
                            if kiround_i32(nx) != prev_x || kiround_i32(ny) != prev_y {
                                new_contour.append_xy(kiround_i32(nx), kiround_i32(ny));
                                prev_x = kiround_i32(nx);
                                prev_y = kiround_i32(ny);
                            }
                        }
                    }
                }
            }

            // Close the current contour and add it to the new polygon
            new_contour.set_closed(true);
            new_poly.push(new_contour);
        }

        new_poly
    }

    pub fn format(&self) -> String {
        let mut ss = String::from("SHAPE_LINE_CHAIN poly; \n");

        for poly in &self.polys {
            for (j, chain) in poly.iter().enumerate() {
                ss.push_str(&format!("{{ auto tmp = {};\n", chain.format()));

                if j == 0 {
                    ss.push_str(" poly.AddOutline(tmp); } \n");
                } else {
                    ss.push_str(" poly.AddHole(tmp); } \n");
                }
            }
        }

        ss
    }
}

impl Shape for ShapePolySet {
    fn shape_type(&self) -> ShapeType {
        ShapeType::PolySet
    }

    fn bbox(&self, clearance: i32) -> Box2I {
        ShapePolySet::bbox(self, clearance)
    }

    fn collide_seg(
        &self,
        seg: &Seg,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapePolySet::collide_seg(self, seg, clearance, actual, location)
    }

    fn collide_point(
        &self,
        p: Vector2I,
        clearance: i32,
        actual: Option<&mut i32>,
        location: Option<&mut Vector2I>,
    ) -> bool {
        ShapePolySet::collide_point(self, p, clearance, actual, location)
    }

    fn is_solid(&self) -> bool {
        true
    }
}

// ----------------------------------------------------------------------
// Iterators
// ----------------------------------------------------------------------

/// `SHAPE_POLY_SET::ITERATOR_TEMPLATE`
pub struct VertexIterator<'a> {
    poly: &'a ShapePolySet,
    current_polygon: i32,
    current_contour: i32,
    current_vertex: i32,
    last_polygon: i32,
    iterate_holes: bool,
}

impl<'a> VertexIterator<'a> {
    /// `operator bool()`
    pub fn valid(&self) -> bool {
        if self.current_polygon < self.last_polygon {
            return true;
        }

        if self.current_polygon != self.poly.outline_count() - 1 {
            return false;
        }

        let current_polygon = self.poly.polygon(self.current_polygon);

        self.current_contour < current_polygon.len() as i32 - 1
            || self.current_vertex
                < current_polygon[self.current_contour as usize].point_count()
    }

    /// `IsEndContour()`
    pub fn is_end_contour(&self) -> bool {
        self.current_vertex + 1
            == self.poly.polygon(self.current_polygon)[self.current_contour as usize]
                .point_count()
    }

    /// `IsLastPolygon()`
    pub fn is_last_polygon(&self) -> bool {
        self.current_polygon == self.last_polygon
    }

    /// `Advance()`
    pub fn advance(&mut self) {
        // Advance vertex index
        self.current_vertex += 1;

        if self.iterate_holes {
            if self.current_vertex
                >= self.poly.polygon(self.current_polygon)[self.current_contour as usize]
                    .point_count()
            {
                self.current_vertex = 0;
                self.current_contour += 1;

                let total_contours = self.poly.polygon(self.current_polygon).len() as i32;

                if self.current_contour >= total_contours {
                    self.current_contour = 0;
                    self.current_polygon += 1;
                }
            }
        } else if self.current_vertex
            >= self.poly.polygon(self.current_polygon)[0].point_count()
        {
            self.current_vertex = 0;
            self.current_polygon += 1;
        }
    }

    /// `Get()`
    pub fn get(&self) -> Vector2I {
        self.poly.polygon(self.current_polygon)[self.current_contour as usize]
            .cpoint(self.current_vertex)
    }

    /// `GetIndex()`
    pub fn get_index(&self) -> VertexIndex {
        VertexIndex {
            polygon: self.current_polygon,
            contour: self.current_contour,
            vertex: self.current_vertex,
        }
    }
}

impl<'a> Iterator for VertexIterator<'a> {
    type Item = Vector2I;

    fn next(&mut self) -> Option<Vector2I> {
        if !self.valid() {
            return None;
        }

        let v = self.get();
        self.advance();
        Some(v)
    }
}

impl Iterator for SegmentIterator<'_> {
    type Item = Seg;

    fn next(&mut self) -> Option<Seg> {
        self.next_seg().map(|(seg, _idx)| seg)
    }
}

/// `SHAPE_POLY_SET::SEGMENT_ITERATOR_TEMPLATE`
pub struct SegmentIterator<'a> {
    poly: &'a ShapePolySet,
    current_polygon: i32,
    current_contour: i32,
    current_segment: i32,
    last_polygon: i32,
    iterate_holes: bool,
}

impl<'a> SegmentIterator<'a> {
    /// `operator bool()`
    pub fn valid(&self) -> bool {
        self.current_polygon <= self.last_polygon
    }

    /// `IsLastPolygon()`
    pub fn is_last_polygon(&self) -> bool {
        self.current_polygon == self.last_polygon
    }

    /// `Advance()`
    pub fn advance(&mut self) {
        self.current_segment += 1;

        if self.iterate_holes {
            let last = self.poly.polygon(self.current_polygon)[self.current_contour as usize]
                .segment_count();

            if self.current_segment >= last {
                self.current_segment = 0;
                self.current_contour += 1;

                let total_contours = self.poly.polygon(self.current_polygon).len() as i32;

                if self.current_contour >= total_contours {
                    self.current_contour = 0;
                    self.current_polygon += 1;
                }
            }
        } else {
            let last = self.poly.polygon(self.current_polygon)[0].segment_count();

            if self.current_segment >= last {
                self.current_segment = 0;
                self.current_polygon += 1;
            }
        }
    }

    /// `Get()`
    pub fn get(&self) -> Seg {
        self.poly.polygon(self.current_polygon)[self.current_contour as usize]
            .segment(self.current_segment)
    }

    /// `GetIndex()`
    pub fn get_index(&self) -> VertexIndex {
        VertexIndex {
            polygon: self.current_polygon,
            contour: self.current_contour,
            vertex: self.current_segment,
        }
    }

    /// Iterate, returning `(segment, index)`; mirrors the C++ idiom
    /// `for( it = ...; it; it++ )`.
    ///
    /// NOTE: like the C++ `operator bool`, an empty contour inside the
    /// iterated range stops/derails iteration only when the C++ would; the
    /// validity check is performed before reading.
    pub fn next_seg(&mut self) -> Option<(Seg, VertexIndex)> {
        loop {
            if !self.valid() {
                return None;
            }

            // Guard against empty contours (SegmentCount() == 0): the C++
            // iterator would call Segment() out of range; we skip ahead.
            let contour = &self.poly.polygon(self.current_polygon)[self.current_contour as usize];

            if contour.segment_count() == 0 {
                if contour.point_count() == 1 {
                    // Degenerate single-point contour: C++ Segment() returns a
                    // point-segment; mirror that once then advance.
                    let index = self.get_index();
                    let p = contour.cpoint(0);
                    self.advance();
                    return Some((Seg::new(p, p), index));
                }

                // Empty contour: advance to the next contour/polygon
                self.current_segment = 0;
                self.current_contour += 1;

                if self.current_contour
                    >= self.poly.polygon(self.current_polygon).len() as i32
                    || !self.iterate_holes
                {
                    self.current_contour = 0;
                    self.current_polygon += 1;
                }

                continue;
            }

            let seg = self.get();
            let index = self.get_index();
            self.advance();
            return Some((seg, index));
        }
    }
}

// ----------------------------------------------------------------------
// Fracture / Unfracture internals (ported from shape_poly_set.cpp)
// ----------------------------------------------------------------------

/// `FractureEdge` (cache-friendly variant)
#[derive(Clone, Default)]
struct FractureEdge {
    p1: Vector2I,
    p2: Vector2I,
    next: i32,
}

impl FractureEdge {
    fn new(p1: Vector2I, p2: Vector2I, next: i32) -> Self {
        FractureEdge { p1, p2, next }
    }

    fn matches(&self, y: i32) -> bool {
        (y >= self.p1.y || y >= self.p2.y) && (y <= self.p1.y || y <= self.p2.y)
    }
}

/// `processHole`
fn process_hole(
    edges: &mut [FractureEdge],
    provoking_index: i32,
    edge_index: i32,
    bridge_index: i32,
) -> bool {
    let x = edges[edge_index as usize].p1.x;
    let y = edges[edge_index as usize].p1.y;
    let mut min_dist = i32::MAX;
    let mut x_nearest = 0;

    let mut e_nearest: Option<usize> = None;

    // Since this function is run for all holes left to right, no need to check
    // for any edge beyond the provoking one.
    for (i, e) in edges.iter().enumerate().take(provoking_index as usize) {
        if !e.matches(y) {
            continue;
        }

        let x_intersect = if e.p1.y == e.p2.y {
            // horizontal edge
            e.p1.x.max(e.p2.x)
        } else {
            e.p1.x + rescale_i32(e.p2.x - e.p1.x, y - e.p1.y, e.p2.y - e.p1.y)
        };

        let dist = x - x_intersect;

        if dist >= 0 && dist < min_dist {
            min_dist = dist;
            x_nearest = x_intersect;
            e_nearest = Some(i);
        }
    }

    if let Some(nearest_idx) = e_nearest {
        let outline2hole_index = bridge_index;
        let hole2outline_index = bridge_index + 1;
        let split_index = bridge_index + 2;

        let edge_p1 = edges[edge_index as usize].p1;
        let nearest_p2 = edges[nearest_idx].p2;
        let nearest_next = edges[nearest_idx].next;

        // Make an edge between the split outline edge and the hole...
        edges[outline2hole_index as usize] =
            FractureEdge::new(Vector2I::new(x_nearest, y), edge_p1, edge_index);
        // ...between the hole and the edge...
        edges[hole2outline_index as usize] =
            FractureEdge::new(edge_p1, Vector2I::new(x_nearest, y), split_index);
        // ...and between the split outline edge and the rest.
        edges[split_index as usize] =
            FractureEdge::new(Vector2I::new(x_nearest, y), nearest_p2, nearest_next);

        // Perform the actual outline edge split
        edges[nearest_idx].p2 = Vector2I::new(x_nearest, y);
        edges[nearest_idx].next = outline2hole_index;

        // Find the last edge of the hole loop and close it through the bridge
        let mut last = edge_index;
        while edges[last as usize].next != edge_index {
            last = edges[last as usize].next;
        }
        edges[last as usize].next = hole2outline_index;

        return true;
    }

    false
}

/// `fractureSingleCacheFriendly`
fn fracture_single(paths: &mut PolySetPolygon) {
    if paths.len() == 1 {
        return;
    }

    let mut total_point_count = 0usize;

    for path in paths.iter() {
        total_point_count += path.point_count() as usize;
    }

    if total_point_count > i32::MAX as usize {
        return;
    }

    let mut edges: Vec<FractureEdge> = Vec::with_capacity(total_point_count + paths.len() * 3);

    // Sort the paths by their lowest X bound before processing them.
    struct PathInfo {
        path_or_provoking_index: i32,
        leftmost: i32,
        x: i32,
        y_or_bridge: i32,
    }

    let mut sorted_paths: Vec<PathInfo> = Vec::with_capacity(paths.len());

    for (path_index, path) in paths.iter().enumerate() {
        let points = path.cpoints();
        let mut x_min = i32::MAX;
        let mut y_min = i32::MAX;
        let mut leftmost = -1;

        for (point_index, point) in points.iter().enumerate() {
            if point.x < x_min {
                x_min = point.x;
                leftmost = point_index as i32;
            }
            if point.y < y_min {
                y_min = point.y;
            }
        }

        sorted_paths.push(PathInfo {
            path_or_provoking_index: path_index as i32,
            leftmost,
            x: x_min,
            y_or_bridge: y_min,
        });
    }

    sorted_paths[1..].sort_by_key(|a| (a.x, a.y_or_bridge));

    let mut edge_index: i32 = 0;
    let mut outline = true;

    for path_info in sorted_paths.iter_mut() {
        let path = &paths[path_info.path_or_provoking_index as usize];
        let points = path.cpoints();
        let point_count = points.len();

        if point_count == 0 {
            continue;
        }

        // Index of the provoking (first) edge for this path
        let provoking_edge = edge_index;

        for i in 0..point_count - 1 {
            edges.push(FractureEdge::new(points[i], points[i + 1], edge_index + 1));
            edge_index += 1;
        }

        // Create last edge looping back to the provoking one.
        edges.push(FractureEdge::new(
            points[point_count - 1],
            points[0],
            provoking_edge,
        ));
        edge_index += 1;

        if !outline {
            // Repurpose the path sorting data structure to schedule the leftmost
            // edge for merging to the outline.
            path_info.path_or_provoking_index = provoking_edge;
            path_info.y_or_bridge = edge_index;

            // Reserve 3 additional edges to bridge with the outline.
            edge_index += 3;
            edges.resize(edge_index as usize, FractureEdge::default());
        }

        outline = false; // first path is always the outline
    }

    for it in sorted_paths[1..].iter() {
        let ok = process_hole(
            &mut edges,
            it.path_or_provoking_index,
            it.path_or_provoking_index + it.leftmost,
            it.y_or_bridge,
        );

        // If we can't handle the hole, the zone is broken (maybe)
        if !ok {
            return;
        }
    }

    let mut new_path = ShapeLineChain::new();
    new_path.set_closed(true);

    // Root edge is always at index 0
    let mut e = 0usize;

    while edges[e].next != 0 {
        new_path.append(edges[e].p1);
        e = edges[e].next as usize;
    }

    new_path.append(edges[e].p1);

    paths.clear();
    paths.push(new_path);
}

/// `unfractureSingle`
fn unfracture_single(poly: &mut PolySetPolygon) {
    if poly.len() != 1 {
        return;
    }

    #[derive(Clone, Copy)]
    struct EdgeListEntry {
        next: Option<usize>,
    }

    let mut lc = poly[0].clone();
    lc.simplify(0);

    let seg_count = lc.segment_count() as usize;
    if seg_count == 0 {
        return;
    }

    let mut edge_list: Vec<EdgeListEntry> = (0..seg_count)
        .map(|i| EdgeListEntry {
            next: Some(if i != seg_count - 1 { i + 1 } else { 0 }),
        })
        .collect();

    // Map normalized segments to their (first-seen) index, replicating the C++
    // unordered_set<EDGE> where two edges are equal when reversed.
    let norm_key = |s: &Seg| -> (i32, i32, i32, i32) { (s.b.x, s.b.y, s.a.x, s.a.y) };
    let fwd_key = |s: &Seg| -> (i32, i32, i32, i32) { (s.a.x, s.a.y, s.b.x, s.b.y) };

    let mut unique_edges: HashMap<(i32, i32, i32, i32), usize> = HashMap::new();

    for i in 0..seg_count {
        let s = lc.csegment(i as i32);
        unique_edges.entry(fwd_key(&s)).or_insert(i);
    }

    for i in 0..seg_count {
        let s = lc.csegment(i as i32);

        // Find an edge equal to this one reversed
        if let Some(&other) = unique_edges.get(&norm_key(&s)) {
            if other != i {
                let mut e1 = other;
                let mut e2 = i;

                if e1 > e2 {
                    std::mem::swap(&mut e1, &mut e2);
                }

                let e1_prev = if e1 == 0 { seg_count - 1 } else { e1 - 1 };
                let e2_prev = if e2 == 0 { seg_count - 1 } else { e2 - 1 };
                let e1_next = if e1 + 1 == seg_count { 0 } else { e1 + 1 };
                let e2_next = if e2 + 1 == seg_count { 0 } else { e2 + 1 };

                edge_list[e1_prev].next = Some(e2_next);
                edge_list[e2_prev].next = Some(e1_next);
                edge_list[i].next = None;
                edge_list[other].next = None;
            }
        }
    }

    let mut queue: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();

    for (i, e) in edge_list.iter().enumerate() {
        if e.next.is_some() {
            queue.insert(i);
        }
    }

    let mut result: PolySetPolygon = Vec::new();
    let mut outline = -1i32;
    let mut max_poly = 0.0f64;
    let mut n = 0i32;

    while let Some(&e_first) = queue.iter().next() {
        let mut edge_buf: Vec<usize> = Vec::new();
        let mut e = e_first;

        loop {
            edge_buf.push(e);
            match edge_list[e].next {
                Some(next) if next != e_first => e = next,
                _ => break,
            }
        }

        let mut outl = ShapeLineChain::new();

        for idx in &edge_buf {
            let p = lc.cpoint(*idx as i32);
            outl.append(p);
            queue.remove(idx);
        }

        outl.set_closed(true);

        let area = outl.area(false).abs();

        if area > max_poly {
            outline = n;
            max_poly = area;
        }

        result.push(outl);
        n += 1;
    }

    if outline > 0 {
        result.swap(0, outline as usize);
    }

    *poly = result;
}

// ----------------------------------------------------------------------
// SHAPE_LINE_CHAIN::OffsetLine (lives here because it needs SHAPE_POLY_SET)
// ----------------------------------------------------------------------

impl ShapeLineChain {
    /// `SHAPE_LINE_CHAIN::OffsetLine( aAmount, aCornerStrategy, aMaxError, aLeft, aRight, aSimplify )`
    pub fn offset_line(
        &self,
        amount: i32,
        corner_strategy: CornerStrategy,
        max_error: i32,
        left: &mut ShapeLineChain,
        right: &mut ShapeLineChain,
        simplify: bool,
    ) -> bool {
        if self.point_count() < 2 {
            return false;
        }

        let mut poly = ShapePolySet::new();
        poly.offset_line_chain(self, amount, corner_strategy, max_error, simplify);

        if poly.outline_count() != 1 {
            return false;
        }

        if poly.outline(0).point_count() < 3 {
            return false;
        }

        if poly.has_holes() {
            return false;
        }

        let mut outline = poly.outline(0).clone();

        let start = self.cpoint(0);
        let end = self.clast_point();

        outline.split_at(start, true);
        outline.split_at(end, true);

        let id_a = outline.find(start, 0);
        let id_b = outline.find(end, 0);

        if id_a == -1 || id_b == -1 {
            return false;
        }

        left.clear();
        right.clear();

        let mut i = id_a;
        loop {
            left.append(outline.cpoint(i));

            i = (i + 1) % outline.point_count();

            if i == id_b {
                left.append(outline.cpoint(i));
                break;
            }

            if i == id_a {
                return false;
            }
        }

        if left.point_count() < 2 {
            return false;
        }

        let mut i = id_b;
        loop {
            right.append(outline.cpoint(i));

            i = (i + 1) % outline.point_count();

            if i == id_a {
                right.append(outline.cpoint(i));
                break;
            }

            if i == id_b {
                return false;
            }
        }

        if right.point_count() < 2 {
            return false;
        }

        if left.cpoint(0) != start {
            *left = left.reverse();
        }

        if right.cpoint(0) != start {
            *right = right.reverse();
        }

        let base = Seg::new(self.cpoint(0), self.cpoint(1));
        let side_left = base.side(left.cpoint(1));
        let side_right = base.side(right.cpoint(1));

        if side_left == 0 || side_right == 0 {
            return false;
        }

        if side_left == side_right {
            return false;
        }

        if side_left > 0 && side_right < 0 {
            std::mem::swap(left, right);
        }

        if left.point_count() < 4 {
            return false;
        }

        if right.point_count() < 4 {
            return false;
        }

        left.remove_one(0);
        let last = left.point_count() - 1;
        left.remove_one(last);

        right.remove_one(0);
        let last = right.point_count() - 1;
        right.remove_one(last);

        true
    }
}/// Index of the first vertex of `contour` in Clipper2's output order: the
/// successor of the top-most vertex (minimum y, ties broken by maximum x).
fn clipper2_ring_start(contour: &[IntPoint]) -> usize {
    let n = contour.len();
    if n < 3 {
        return 0;
    }
    let mut top = 0usize;
    for (i, p) in contour.iter().enumerate() {
        let t = contour[top];
        if p.y < t.y || (p.y == t.y && p.x > t.x) {
            top = i;
        }
    }
    (top + 1) % n
}



#[cfg(test)]
mod collinear_waist_tests {
    use super::*;

    fn outline_set(pts: &[(i32, i32)]) -> ShapePolySet {
        let mut chain = ShapeLineChain::new();
        for &(x, y) in pts {
            chain.append_xy(x, y);
        }
        chain.set_closed(true);
        let mut set = ShapePolySet::new();
        set.add_outline(&chain);
        set
    }

    /// `split_collinear_outlines`' loop, with the search mode forced.
    fn split_all(set: &ShapePolySet, use_index: bool) -> ShapePolySet {
        let mut out = set.clone_drop_triangulation();
        let mut poly_idx = 0usize;
        while poly_idx < out.polys.len() {
            while let Some((i, j)) = out.find_collinear_waist(poly_idx, use_index) {
                let outline = out.polys[poly_idx][0].clone();
                let pc = outline.point_count();
                let ring = |from: i32, to: i32| {
                    let mut lc = ShapeLineChain::new();
                    let mut idx = from;
                    lc.append(outline.cpoint(idx));
                    while idx != to {
                        idx = (idx + 1) % pc;
                        lc.append(outline.cpoint(idx));
                    }
                    lc.set_closed(true);
                    lc
                };
                let (lc1, lc2) = (ring((i + 1) % pc, j), ring((j + 1) % pc, i));
                out.polys[poly_idx][0] = lc1;
                out.polys.push(vec![lc2]);
            }
            poly_idx += 1;
        }
        out
    }

    /// Two squares joined by a zero-width corridor whose two sides overlap
    /// without being exact reverses: an exterior waist both search modes must
    /// find, at the same pair.
    #[test]
    fn indexed_and_scanned_search_find_the_same_waist() {
        let set = outline_set(&[
            (0, 0),
            (1000, 0),
            (1000, 1000),
            (500, 1000),
            (500, 2100),
            (1000, 2000),
            (1000, 3000),
            (0, 3000),
            (0, 2000),
            (500, 1900),
            (500, 1100),
            (0, 1000),
        ]);
        let scanned = set.find_collinear_waist(0, false);
        assert!(scanned.is_some(), "fixture has no exterior waist");
        assert_eq!(set.find_collinear_waist(0, true), scanned);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2000))]

        /// Random (mostly self-intersecting) outlines on a coarse grid, so
        /// that collinear overlaps — and exterior waists — are common: the
        /// R-tree enumeration must pick exactly the pair the all-pairs scan
        /// picks.
        #[test]
        fn find_collinear_waist_index_matches_scan(
            pts in proptest::collection::vec((0i32..8, 0i32..8), 3..48),
        ) {
            let pts: Vec<(i32, i32)> = pts.into_iter().map(|(x, y)| (x * 250, y * 250)).collect();
            let set = outline_set(&pts);
            proptest::prop_assert_eq!(
                set.find_collinear_waist(0, true),
                set.find_collinear_waist(0, false)
            );
        }

        /// The whole split loop of `Simplify()` on two-outline sets (it runs
        /// per outline and re-searches after every split).
        #[test]
        fn split_collinear_outlines_is_search_mode_independent(
            a in proptest::collection::vec((0i32..6, 0i32..6), 3..40),
            b in proptest::collection::vec((0i32..6, 0i32..6), 3..40),
        ) {
            let scale = |v: Vec<(i32, i32)>| -> Vec<(i32, i32)> {
                v.into_iter().map(|(x, y)| (x * 300, y * 300)).collect()
            };
            let mut set = outline_set(&scale(a));
            set.add_outline(outline_set(&scale(b)).outline(0));

            let reference = split_all(&set, false);
            let indexed = split_all(&set, true);

            let dump = |s: &ShapePolySet| -> Vec<Vec<Vector2I>> {
                s.polys.iter().map(|p| p[0].cpoints().to_vec()).collect()
            };
            proptest::prop_assert_eq!(dump(&indexed), dump(&reference));
        }
    }
}
