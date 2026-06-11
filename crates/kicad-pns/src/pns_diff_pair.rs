//! Port of `pns_diff_pair.h` / `pns_diff_pair.cpp` — the full `DIFF_PAIR`
//! machinery: [`commonParallelProjection`](common_parallel_projection),
//! [`DpGateway`]/[`DpGateways`] (gateway generation, `BuildForCursor`,
//! `BuildFromPrimitivePair`, `FitGateways`), [`DpPrimitivePair`], the coupled
//! [`DiffPair`] shape with gap/skew/coupled-length math.
//!
//! The data-only [`DiffPair`] aggregate that
//! [`crate::pns_topology::Topology::assemble_diff_pair`] fills in keeps its
//! original public surface (`p`, `n`, `width`, `gap`, `layers`, `new`,
//! `set_width`, `set_gap`, `set_layers`) so the topology code and tests that
//! depend on it are unaffected; the gateway/coupling methods are added on top.
//!
//! # Parity notes
//! * `LINK_HOLDER` ownership of links is not modelled here — a [`DiffPair`] in
//!   the router is a transient value (the placer reads `PLine`/`NLine` out of
//!   it). We keep `m_line_p`/`m_line_n` lazily materialised exactly as C++.
//! * `RANGED_NUM<int>` is [`RangedNum`].

use kicad_math::util::rescale_i64;
use kicad_math::{Seg, ShapeLineChain, Vector2I};

use crate::direction45::{
    Direction45, ANG_ACUTE, ANG_OBTUSE, ANG_RIGHT, ANG_STRAIGHT,
};
use crate::pns_item::NetHandle;
use crate::pns_layerset::LayerRange;
use crate::pns_line::Line;
use crate::pns_via::Via;

const M_SQRT1_2: f64 = std::f64::consts::FRAC_1_SQRT_2;
const M_SQRT2: f64 = std::f64::consts::SQRT_2;

/// `commonParallelProjection( SEG p, SEG n, SEG& pClip, SEG& nClip )` — port of
/// the free function in `pns_diff_pair.cpp` (also declared in
/// `pns_topology.cpp`). Clips the overlapping common parallel projection of two
/// (approximately parallel) segments. Returns `Some((pClip, nClip))` when there
/// is a non-degenerate overlap.
pub fn common_parallel_projection(p: Seg, n: Seg) -> Option<(Seg, Seg)> {
    let n_proj_p = Seg::new(p.line_project(n.a), p.line_project(n.b));

    let mut t_a: i64 = 0;
    let mut t_b: i64 = p.t_coef(p.b);

    let mut tproj_a: i64 = p.t_coef(n_proj_p.a);
    let mut tproj_b: i64 = p.t_coef(n_proj_p.b);

    if t_b < t_a {
        std::mem::swap(&mut t_b, &mut t_a);
    }

    if tproj_b < tproj_a {
        std::mem::swap(&mut tproj_b, &mut tproj_a);
    }

    if t_b <= tproj_a {
        return None;
    }

    if t_a >= tproj_b {
        return None;
    }

    let mut tv: [i64; 4] = [0, p.t_coef(p.b), p.t_coef(n_proj_p.a), p.t_coef(n_proj_p.b)];
    // NOTE(kicad parity): C++ sorts all four t-coefs and takes the two
    // midpoints (tv[1], tv[2]) — "awful and disgusting way of finding 2
    // midpoints" per the C++ comment.
    tv.sort_unstable();

    let p_len_sq: i64 = p.squared_length();

    let dp = p.b - p.a;
    let p_clip_a = Vector2I::new(
        p.a.x + rescale_i64(dp.x as i64, tv[1], p_len_sq) as i32,
        p.a.y + rescale_i64(dp.y as i64, tv[1], p_len_sq) as i32,
    );
    let p_clip_b = Vector2I::new(
        p.a.x + rescale_i64(dp.x as i64, tv[2], p_len_sq) as i32,
        p.a.y + rescale_i64(dp.y as i64, tv[2], p_len_sq) as i32,
    );
    let p_clip = Seg::new(p_clip_a, p_clip_b);

    let n_clip = Seg::new(n.line_project(p_clip_a), n.line_project(p_clip_b));

    Some((p_clip, n_clip))
}

/// `RANGED_NUM<int>` (`include/ranged_num.h`).
#[derive(Clone, Copy, Debug, Default)]
pub struct RangedNum {
    value: i32,
    tol_plus: i32,
    tol_minus: i32,
}

impl RangedNum {
    pub fn new(value: i32, tol_plus: i32, tol_minus: i32) -> Self {
        RangedNum { value, tol_plus, tol_minus }
    }

    /// `bool Matches( const T& aOther ) const`
    pub fn matches(&self, other: i64) -> bool {
        other >= (self.value - self.tol_minus) as i64 && other <= (self.value + self.tol_plus) as i64
    }

    pub fn value(&self) -> i32 {
        self.value
    }
}

// ---------------------------------------------------------------------------
// DP_GATEWAY
// ---------------------------------------------------------------------------

/// `PNS::DP_GATEWAY` — a pair of anchors (P/N) with orientation, spacing and
/// optional predefined entry paths that the router connects with parallel
/// lines.
#[derive(Clone, Debug)]
pub struct DpGateway {
    anchor_p: Vector2I,
    anchor_n: Vector2I,
    is_diagonal: bool,
    allowed_entry_angles: i32,
    priority: i32,
    entry_p: ShapeLineChain,
    entry_n: ShapeLineChain,
    has_entry_lines: bool,
}

impl DpGateway {
    /// `DP_GATEWAY( aAnchorP, aAnchorN, aIsDiagonal, aAllowedEntryAngles = ANG_OBTUSE, aPriority = 0 )`
    pub fn new(anchor_p: Vector2I, anchor_n: Vector2I, is_diagonal: bool) -> Self {
        DpGateway {
            anchor_p,
            anchor_n,
            is_diagonal,
            allowed_entry_angles: ANG_OBTUSE,
            priority: 0,
            entry_p: ShapeLineChain::new(),
            entry_n: ShapeLineChain::new(),
            has_entry_lines: false,
        }
    }

    pub fn with_angles(
        anchor_p: Vector2I,
        anchor_n: Vector2I,
        is_diagonal: bool,
        allowed_entry_angles: i32,
        priority: i32,
    ) -> Self {
        DpGateway {
            anchor_p,
            anchor_n,
            is_diagonal,
            allowed_entry_angles,
            priority,
            entry_p: ShapeLineChain::new(),
            entry_n: ShapeLineChain::new(),
            has_entry_lines: false,
        }
    }

    pub fn is_diagonal(&self) -> bool {
        self.is_diagonal
    }

    pub fn anchor_p(&self) -> Vector2I {
        self.anchor_p
    }

    pub fn anchor_n(&self) -> Vector2I {
        self.anchor_n
    }

    pub fn allowed_angles(&self) -> i32 {
        self.allowed_entry_angles
    }

    pub fn priority(&self) -> i32 {
        self.priority
    }

    pub fn set_priority(&mut self, priority: i32) {
        self.priority = priority;
    }

    pub fn set_entry_lines(&mut self, entry_p: ShapeLineChain, entry_n: ShapeLineChain) {
        self.entry_p = entry_p;
        self.entry_n = entry_n;
        self.has_entry_lines = true;
    }

    pub fn entry_p(&self) -> &ShapeLineChain {
        &self.entry_p
    }

    pub fn entry_n(&self) -> &ShapeLineChain {
        &self.entry_n
    }

    /// `const DIFF_PAIR DP_GATEWAY::Entry() const`
    pub fn entry(&self) -> DiffPair {
        DiffPair::from_chains(self.entry_p.clone(), self.entry_n.clone(), 0)
    }

    pub fn has_entry_lines(&self) -> bool {
        self.has_entry_lines
    }

    /// `void DP_GATEWAY::Reverse()`
    pub fn reverse(&mut self) {
        self.entry_n = self.entry_n.reverse();
        self.entry_p = self.entry_p.reverse();
    }
}

// ---------------------------------------------------------------------------
// DP_PRIMITIVE_PAIR
// ---------------------------------------------------------------------------

/// What kind of primitive an anchor of a [`DpPrimitivePair`] sits on. This
/// replaces the C++ `ITEM*` downcasts — the placer fills in the variant when
/// it builds the pair from board items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpPrimKind {
    /// No primitive (anchors only).
    None,
    /// `ITEM::SOLID_T` (pad) — non-directional.
    Solid,
    /// `ITEM::VIA_T` — non-directional.
    Via,
    /// `ITEM::SEGMENT_T` — directional; carries its two endpoints.
    Segment,
    /// `ITEM::ARC_T` — directional; carries its chord endpoints.
    Arc,
}

/// `PNS::DP_PRIMITIVE_PAIR` — starting/ending primitives for a diff pair. In
/// C++ this clones `ITEM*`s; here we keep the anchor points plus the directional
/// endpoints (`anchor(0)`/`anchor(1)`) of each primitive, which is all the
/// gateway builder reads.
#[derive(Clone, Debug)]
pub struct DpPrimitivePair {
    anchor_p: Vector2I,
    anchor_n: Vector2I,
    kind_p: DpPrimKind,
    kind_n: DpPrimKind,
    /// `m_primP->Anchor(0/1)` (directional primitives only).
    ends_p: (Vector2I, Vector2I),
    ends_n: (Vector2I, Vector2I),
}

impl Default for DpPrimitivePair {
    fn default() -> Self {
        DpPrimitivePair {
            anchor_p: Vector2I::new(0, 0),
            anchor_n: Vector2I::new(0, 0),
            kind_p: DpPrimKind::None,
            kind_n: DpPrimKind::None,
            ends_p: (Vector2I::new(0, 0), Vector2I::new(0, 0)),
            ends_n: (Vector2I::new(0, 0), Vector2I::new(0, 0)),
        }
    }
}

impl DpPrimitivePair {
    /// `DP_PRIMITIVE_PAIR( const VECTOR2I& aAnchorP, const VECTOR2I& aAnchorN )`
    pub fn from_anchors(anchor_p: Vector2I, anchor_n: Vector2I) -> Self {
        DpPrimitivePair { anchor_p, anchor_n, ..Default::default() }
    }

    /// Build from two directional/non-directional primitives. `ends_*` are the
    /// primitive `Anchor(0)`/`Anchor(1)` (ignored for non-directional kinds).
    /// Anchors default to `Anchor(0)` exactly like
    /// `DP_PRIMITIVE_PAIR( ITEM*, ITEM* )`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_primitives(
        kind_p: DpPrimKind,
        ends_p: (Vector2I, Vector2I),
        kind_n: DpPrimKind,
        ends_n: (Vector2I, Vector2I),
    ) -> Self {
        DpPrimitivePair {
            anchor_p: ends_p.0,
            anchor_n: ends_n.0,
            kind_p,
            kind_n,
            ends_p,
            ends_n,
        }
    }

    /// `void SetAnchors( const VECTOR2I&, const VECTOR2I& )`
    pub fn set_anchors(&mut self, anchor_p: Vector2I, anchor_n: Vector2I) {
        self.anchor_p = anchor_p;
        self.anchor_n = anchor_n;
    }

    pub fn anchor_p(&self) -> Vector2I {
        self.anchor_p
    }

    pub fn anchor_n(&self) -> Vector2I {
        self.anchor_n
    }

    pub fn prim_p(&self) -> DpPrimKind {
        self.kind_p
    }

    pub fn prim_n(&self) -> DpPrimKind {
        self.kind_n
    }

    /// `bool DP_PRIMITIVE_PAIR::Directional() const`
    pub fn directional(&self) -> bool {
        matches!(self.kind_p, DpPrimKind::Segment | DpPrimKind::Arc)
    }

    /// `DIRECTION_45 DP_PRIMITIVE_PAIR::anchorDirection( const ITEM*, const VECTOR2I& )`
    fn anchor_direction(kind: DpPrimKind, ends: (Vector2I, Vector2I), p: Vector2I) -> Direction45 {
        if !matches!(kind, DpPrimKind::Segment | DpPrimKind::Arc) {
            return Direction45::default();
        }

        if ends.0 == p {
            Direction45::from_vector(ends.0 - ends.1, false)
        } else {
            Direction45::from_vector(ends.1 - ends.0, false)
        }
    }

    pub fn dir_p(&self) -> Direction45 {
        Self::anchor_direction(self.kind_p, self.ends_p, self.anchor_p)
    }

    pub fn dir_n(&self) -> Direction45 {
        Self::anchor_direction(self.kind_n, self.ends_n, self.anchor_n)
    }

    /// `void CursorOrientation( const VECTOR2I& aCursorPos, VECTOR2I& aMidpoint, VECTOR2I& aDirection )`
    pub fn cursor_orientation(&self, cursor_pos: Vector2I) -> (Vector2I, Vector2I) {
        let a_p;
        let a_n;

        if self.kind_p == DpPrimKind::Segment && self.kind_n == DpPrimKind::Segment {
            a_p = self.ends_p.1;
            a_n = self.ends_n.1;

            let seg_p = Seg::new(self.ends_p.0, self.ends_p.1);
            let seg_n = Seg::new(self.ends_n.0, self.ends_n.1);

            if seg_p.b != seg_p.a
                && seg_n.b != seg_n.a
                && seg_p.approx_parallel(&seg_n, DP_PARALLELITY_THRESHOLD)
            {
                let midpoint = half_vec(a_p + a_n);
                let dir = (seg_p.b - seg_p.a).resize((a_p - a_n).euclidean_norm());
                return (midpoint, dir);
            }
        } else {
            a_p = self.anchor_p;
            a_n = self.anchor_n;
        }

        let midpoint = half_vec(a_p + a_n);
        let mut direction = (a_p - a_n).perpendicular();

        if direction.dot(cursor_pos - midpoint) < 0 {
            direction = -direction;
        }

        (midpoint, direction)
    }
}

/// `DP_PARALLELITY_THRESHOLD` (from `pns_topology.cpp`).
pub const DP_PARALLELITY_THRESHOLD: i32 = 5;

// ---------------------------------------------------------------------------
// DP_GATEWAYS
// ---------------------------------------------------------------------------

/// Component-wise integer `/2` (C++ `VECTOR2I / 2`, which truncates toward
/// zero per component).
fn half_vec(v: Vector2I) -> Vector2I {
    Vector2I::new(v.x / 2, v.y / 2)
}

fn angle(a: Vector2I, b: Vector2I) -> i32 {
    let dir_a = Direction45::from_vector(a, false);
    let dir_b = Direction45::from_vector(b, false);
    dir_a.angle(&dir_b)
}

/// `static bool checkGap( p, n, gap )`
fn check_gap(p: &ShapeLineChain, n: &ShapeLineChain, gap: i32) -> bool {
    let gap_sq = Seg::square(gap - 100);

    for i in 0..p.segment_count() {
        for j in 0..n.segment_count() {
            let dist_sq = p.csegment(i).squared_distance_seg(&n.csegment(j));

            if dist_sq < gap_sq {
                return false;
            }
        }
    }

    true
}

/// `static VECTOR2I makeGapVector( VECTOR2I dir, int length )`
fn make_gap_vector(dir: Vector2I, length: i32) -> Vector2I {
    let mut l = length / 2;
    let mut rv;

    if dir.euclidean_norm() == 0 {
        return dir;
    }

    loop {
        rv = dir.resize(l);
        l += 1;
        if (rv * 2).euclidean_norm() >= length {
            break;
        }
    }

    rv
}

/// `PNS::DP_GATEWAYS` — a set of gateways calculated for the cursor or a
/// starting/ending primitive pair.
pub struct DpGateways {
    gap: i32,
    via_gap: i32,
    via_diameter: i32,
    fit_vias: bool,
    gateways: Vec<DpGateway>,
}

impl DpGateways {
    /// `DP_GATEWAYS( int aGap )`
    pub fn new(gap: i32) -> Self {
        DpGateways {
            gap,
            via_gap: gap,
            via_diameter: 0,
            fit_vias: true,
            gateways: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.gateways.clear();
    }

    /// `void SetFitVias( bool aEnable, int aDiameter = 0, int aViaGap = -1 )`
    pub fn set_fit_vias(&mut self, enable: bool, diameter: i32, via_gap: i32) {
        self.fit_vias = enable;
        self.via_diameter = diameter;

        if via_gap < 0 {
            self.via_gap = self.gap;
        } else {
            self.via_gap = via_gap;
        }
    }

    pub fn gateways(&self) -> &[DpGateway] {
        &self.gateways
    }

    pub fn gateways_mut(&mut self) -> &mut Vec<DpGateway> {
        &mut self.gateways
    }

    /// `void BuildForCursor( const VECTOR2I& aCursorPos )`
    pub fn build_for_cursor(&mut self, cursor_pos: Vector2I) {
        let gap = if self.fit_vias { self.via_gap + self.via_diameter } else { self.gap };

        for diagonal in [false, true] {
            for i in 0..4 {
                let mut dir;

                if !diagonal {
                    dir = make_gap_vector(Vector2I::new(gap, gap), gap);

                    if i % 2 == 0 {
                        dir.x = -dir.x;
                    }
                    if i / 2 == 0 {
                        dir.y = -dir.y;
                    }
                } else if i / 2 == 0 {
                    dir = Vector2I::new((gap + 1) / 2 * (if i % 2 != 0 { -1 } else { 1 }), 0);
                } else {
                    dir = Vector2I::new(0, (gap + 1) / 2 * (if i % 2 != 0 { -1 } else { 1 }));
                }

                if self.fit_vias {
                    self.build_generic(cursor_pos + dir, cursor_pos - dir, true, true);
                } else {
                    self.gateways.push(DpGateway::new(cursor_pos + dir, cursor_pos - dir, diagonal));
                }
            }
        }
    }

    /// `void BuildOrthoProjections( DP_GATEWAYS& aEntries, const VECTOR2I& aCursorPos, int aOrthoScore )`
    pub fn build_ortho_projections(
        &mut self,
        entries: &DpGateways,
        cursor_pos: Vector2I,
        ortho_score: i32,
    ) {
        for g in entries.gateways() {
            let midpoint = half_vec(g.anchor_p() + g.anchor_n());
            let guide_s = Seg::new(midpoint, midpoint + Vector2I::new(1, 0));
            let guide_d = Seg::new(midpoint, midpoint + Vector2I::new(1, 1));

            let proj_s = guide_s.line_project(cursor_pos);
            let proj_d = guide_d.line_project(cursor_pos);

            let dist_s = (proj_s - cursor_pos).euclidean_norm();
            let dist_d = (proj_d - cursor_pos).euclidean_norm();

            let proj = if dist_s < dist_d { proj_s } else { proj_d };

            let mut targets = DpGateways::new(self.gap);
            targets.via_gap = self.via_gap;
            targets.via_diameter = self.via_diameter;
            targets.fit_vias = self.fit_vias;

            targets.build_for_cursor(proj);

            for t in targets.gateways {
                let mut t = t;
                t.set_priority(ortho_score);
                self.gateways.push(t);
            }
        }
    }

    /// `bool checkDiagonalAlignment( const VECTOR2I& a, const VECTOR2I& b ) const`
    ///
    /// NOTE(kicad parity): used only by the SH_RECT/SH_SEGMENT fan-out arm of
    /// `BuildFromPrimitivePair`, which is deferred until the board iface
    /// supplies pad effective shapes; kept for that wiring.
    #[allow(dead_code)]
    fn check_diagonal_alignment(a: Vector2I, b: Vector2I) -> bool {
        let dir = Vector2I::new((a.x - b.x).abs(), (a.y - b.y).abs());
        (dir.x == 0 && dir.y != 0) || (dir.x == dir.y) || (dir.y == 0 && dir.x != 0)
    }

    /// `void FilterByOrientation( int aAngleMask, DIRECTION_45 aRefOrientation )`
    pub fn filter_by_orientation(&mut self, angle_mask: i32, ref_orientation: Direction45) {
        self.gateways.retain(|dp| {
            let orient = Direction45::from_vector(dp.anchor_p() - dp.anchor_n(), false);
            (orient.angle(&ref_orientation) & angle_mask) == 0
        });
    }

    /// `void BuildFromPrimitivePair( const DP_PRIMITIVE_PAIR& aPair, bool aPreferDiagonal )`
    pub fn build_from_primitive_pair(&mut self, pair: &DpPrimitivePair, prefer_diagonal: bool) {
        if pair.prim_p() == DpPrimKind::None {
            self.build_generic(pair.anchor_p(), pair.anchor_n(), true, false);
            return;
        }

        let p0_p;
        let p0_n;
        let mut ortho_fan_distance = 0;
        let mut diag_fan_distance = 0;

        let pv = |k: DpPrimKind| matches!(k, DpPrimKind::Solid | DpPrimKind::Via);

        if pv(pair.prim_p()) && pv(pair.prim_n()) {
            p0_p = pair.anchor_p();
            p0_n = pair.anchor_n();
        } else if matches!(pair.prim_p(), DpPrimKind::Segment | DpPrimKind::Arc)
            && matches!(pair.prim_n(), DpPrimKind::Segment | DpPrimKind::Arc)
        {
            self.build_dp_continuation(pair, prefer_diagonal);
            return;
        } else {
            return;
        }

        let major_direction = (p0_p - p0_n).perpendicular();

        // NOTE(kicad parity): the C++ branches on the SOLID/VIA shape type
        // (SH_CIRCLE/SH_RECT/SH_SEGMENT/SH_SIMPLE) to compute fan distances.
        // We approximate every flashed pad/via as a circle here (the most
        // common case, `BuildGeneric` only). The rect/segment fan-out arms
        // require the pad's effective `SHAPE`, which the board iface supplies;
        // until then the diagonal-alignment fan block below uses 0 distances,
        // matching `SH_CIRCLE` (which returns immediately in C++).
        let _ = (&mut ortho_fan_distance, &mut diag_fan_distance, major_direction);

        // SH_CIRCLE behaviour: fan out generically and return.
        self.build_generic(p0_p, p0_n, true, false);
    }

    /// `void buildDpContinuation( const DP_PRIMITIVE_PAIR& aPair, bool aIsDiagonal )`
    fn build_dp_continuation(&mut self, pair: &DpPrimitivePair, is_diagonal: bool) {
        let mut gw = DpGateway::new(pair.anchor_p(), pair.anchor_n(), is_diagonal);
        gw.set_priority(100);
        self.gateways.push(gw);

        if !pair.directional() {
            return;
        }

        const EPSILON: i32 = 5;
        const SIN_22_5: f64 = 0.38268;
        const SIN_23_5: f64 = 0.39875;

        let gap = self.gap;
        let anchor_p = pair.anchor_p();
        let anchor_n = pair.anchor_n();
        let dir_p = pair.dir_p();
        let dir_n = pair.dir_n();

        let add_angled_gateways = |length: i32, priority: i32, gws: &mut Vec<DpGateway>| {
            let mut entry_line_p = ShapeLineChain::new();
            entry_line_p.append(anchor_p);
            entry_line_p.append(anchor_p + dir_p.to_vector().resize(length));
            let mut gw_extend_p =
                DpGateway::new(entry_line_p.clast_point(), anchor_n, is_diagonal);
            gw_extend_p.set_priority(priority);
            gw_extend_p.set_entry_lines(entry_line_p, ShapeLineChain::new());
            gws.push(gw_extend_p);

            let mut entry_line_n = ShapeLineChain::new();
            entry_line_n.append(anchor_n);
            entry_line_n.append(anchor_n + dir_n.to_vector().resize(length));
            let mut gw_extend_n =
                DpGateway::new(anchor_p, entry_line_n.clast_point(), is_diagonal);
            gw_extend_n.set_priority(priority);
            gw_extend_n.set_entry_lines(ShapeLineChain::new(), entry_line_n);
            gws.push(gw_extend_n);
        };

        let delta = anchor_p - anchor_n;

        if delta.x.abs() < EPSILON || delta.y.abs() < EPSILON || (delta.x - delta.y).abs() < EPSILON
        {
            add_angled_gateways(ki_round(gap as f64 * SIN_22_5), 20, &mut self.gateways);
            // NOTE(kicad parity): sin(22.5) doesn't always work; lower-priority
            // wiggle-room gateways added too (gitlab #12459).
            add_angled_gateways(ki_round(gap as f64 * SIN_23_5), 5, &mut self.gateways);
        }
    }

    /// `void buildEntries( const VECTOR2I& p0_p, const VECTOR2I& p0_n )`
    fn build_entries(&mut self, p0_p: Vector2I, p0_n: Vector2I) {
        for g in &mut self.gateways {
            if !g.has_entry_lines() {
                let lead_p = Direction45::default()
                    .build_initial_trace(g.anchor_p(), p0_p, g.is_diagonal(), corner_mode())
                    .reverse();
                let lead_n = Direction45::default()
                    .build_initial_trace(g.anchor_n(), p0_n, g.is_diagonal(), corner_mode())
                    .reverse();
                g.set_entry_lines(lead_p, lead_n);
            }
        }
    }

    /// `void BuildGeneric( const VECTOR2I& p0_p, const VECTOR2I& p0_n, bool aBuildEntries, bool aViaMode )`
    pub fn build_generic(&mut self, p0_p: Vector2I, p0_n: Vector2I, build_entries: bool, via_mode: bool) {
        let mut st_p = [Seg::new(p0_p, p0_p); 2];
        let mut st_n = [Seg::new(p0_n, p0_n); 2];
        let mut d_n = [Seg::new(p0_n, p0_n); 2];
        let mut d_p = [Seg::new(p0_p, p0_p); 2];

        const PAD_TO_GAP_THRESHOLD: i32 = 3;
        let pad_dist = (p0_n - p0_p).euclidean_norm();

        st_p[0] = Seg::new(p0_p + Vector2I::new(-100, 0), p0_p + Vector2I::new(100, 0));
        st_n[0] = Seg::new(p0_n + Vector2I::new(-100, 0), p0_n + Vector2I::new(100, 0));
        st_p[1] = Seg::new(p0_p + Vector2I::new(0, -100), p0_p + Vector2I::new(0, 100));
        st_n[1] = Seg::new(p0_n + Vector2I::new(0, -100), p0_n + Vector2I::new(0, 100));
        d_p[0] = Seg::new(p0_p + Vector2I::new(-100, -100), p0_p + Vector2I::new(100, 100));
        d_p[1] = Seg::new(p0_p + Vector2I::new(100, -100), p0_p + Vector2I::new(-100, 100));
        d_n[0] = Seg::new(p0_n + Vector2I::new(-100, -100), p0_n + Vector2I::new(100, 100));
        d_n[1] = Seg::new(p0_n + Vector2I::new(100, -100), p0_n + Vector2I::new(-100, 100));

        // midpoint exit & side-by exits
        for i in 0..2 {
            let straight_coll = st_p[i].collinear(&st_n[i]);
            let diag_coll = d_p[i].collinear(&d_n[i]);

            if straight_coll || diag_coll {
                let mut dir = make_gap_vector(p0_n - p0_p, self.gap / 2);
                let m = half_vec(p0_p + p0_n);
                let prio = if pad_dist > PAD_TO_GAP_THRESHOLD * self.gap { 2 } else { 1 };

                if !via_mode {
                    self.gateways.push(DpGateway::with_angles(
                        m - dir,
                        m + dir,
                        diag_coll,
                        ANG_RIGHT,
                        prio,
                    ));

                    dir = make_gap_vector(p0_n - p0_p, 2 * self.gap);
                    self.gateways.push(DpGateway::new(
                        p0_p - dir,
                        p0_p - dir + dir.perpendicular(),
                        diag_coll,
                    ));
                    self.gateways.push(DpGateway::new(
                        p0_p - dir,
                        p0_p - dir - dir.perpendicular(),
                        diag_coll,
                    ));
                    self.gateways.push(DpGateway::new(
                        p0_n + dir + dir.perpendicular(),
                        p0_n + dir,
                        diag_coll,
                    ));
                    self.gateways.push(DpGateway::new(
                        p0_n + dir - dir.perpendicular(),
                        p0_n + dir,
                        diag_coll,
                    ));
                }
            }
        }

        for i in 0..2 {
            for j in 0..2 {
                let mut ips: [Option<Vector2I>; 2] = [None, None];

                ips[0] = d_n[i].intersect_lines(&d_p[j]);
                ips[1] = st_p[i].intersect_lines(&st_n[j]);

                if d_n[i].collinear(&d_p[j]) {
                    ips[0] = None;
                }
                if st_p[i].collinear(&st_p[j]) {
                    ips[1] = None;
                }

                // diagonal-diagonal and straight-straight cases.
                for (k, item) in ips.iter().enumerate() {
                    if let Some(m) = *item {
                        if m != p0_p && m != p0_n {
                            let prio = if pad_dist > PAD_TO_GAP_THRESHOLD * self.gap { 10 } else { 20 };
                            let g_p = (p0_p - m).resize((self.gap as f64 * M_SQRT1_2).ceil() as i32);
                            let g_n = (p0_n - m).resize((self.gap as f64 * M_SQRT1_2).ceil() as i32);

                            self.gateways.push(DpGateway::with_angles(
                                m + g_p,
                                m + g_n,
                                k == 0,
                                ANG_OBTUSE,
                                prio,
                            ));
                        }
                    }
                }

                let mut ips2: [Option<Vector2I>; 2] = [None, None];
                ips2[0] = st_n[i].intersect_lines(&d_p[j]);
                ips2[1] = st_p[i].intersect_lines(&d_n[j]);

                // diagonal-straight cases.
                for item in ips2.iter() {
                    if let Some(m) = *item {
                        if !via_mode && m != p0_p && m != p0_n {
                            let g_p = (p0_p - m).resize((self.gap as f64 * M_SQRT2).ceil() as i32);
                            let g_n = (p0_n - m).resize((self.gap as f64).ceil() as i32);

                            if angle(g_p, g_n) != ANG_ACUTE {
                                self.gateways.push(DpGateway::new(m + g_p, m + g_n, true));
                            }

                            let g_p = (p0_p - m).resize(self.gap);
                            let g_n = (p0_n - m).resize((self.gap as f64 * M_SQRT2).ceil() as i32);

                            if angle(g_p, g_n) != ANG_ACUTE {
                                self.gateways.push(DpGateway::new(m + g_p, m + g_n, true));
                            }
                        }
                    }
                }
            }
        }

        if build_entries {
            self.build_entries(p0_p, p0_n);
        }
    }

    /// `bool FitGateways( DP_GATEWAYS& aEntry, DP_GATEWAYS& aTarget, bool aPrefDiagonal, DIFF_PAIR& aDp )`
    pub fn fit_gateways(
        &self,
        entry: &DpGateways,
        target: &DpGateways,
        pref_diagonal: bool,
        dp: &mut DiffPair,
    ) -> bool {
        let mut best_p = ShapeLineChain::new();
        let mut best_n = ShapeLineChain::new();

        let mut best_score = -1000;
        let mut found = false;

        for g_entry in entry.gateways() {
            for g_target in target.gateways() {
                for preferred in [false, true] {
                    let mut score = if preferred { 0 } else { -3 };
                    score += g_entry.priority();
                    score += g_target.priority();

                    if score >= best_score {
                        let mut l = DiffPair::with_gap(self.gap);

                        if l.build_initial(
                            g_entry,
                            g_target,
                            if preferred { pref_diagonal } else { !pref_diagonal },
                        ) {
                            best_p = l.cp().clone();
                            best_n = l.cn().clone();
                            best_score = score;
                            found = true;
                        }
                    }
                }
            }
        }

        if found {
            dp.set_gap(self.gap);
            dp.set_shape(best_p, best_n, false);
            return true;
        }

        false
    }
}

/// `KiROUND`
fn ki_round(v: f64) -> i32 {
    if v < 0.0 {
        (v - 0.5) as i32
    } else {
        (v + 0.5) as i32
    }
}

/// Corner mode used by gateway initial traces; C++ uses `DIRECTION_45()`
/// default which is `MITERED_45`.
fn corner_mode() -> crate::direction45::CornerMode {
    crate::direction45::CornerMode::Mitered45
}

// ---------------------------------------------------------------------------
// DIFF_PAIR
// ---------------------------------------------------------------------------

/// `PNS::DIFF_PAIR` — the coupled P/N pair. Keeps the data-only surface used by
/// [`crate::pns_topology::Topology::assemble_diff_pair`] (`p`, `n`, `width`,
/// `gap`, `layers`) and adds the shape/gateway machinery.
#[derive(Default)]
pub struct DiffPair {
    /// Positive-net line (`m_line_p`); kept for the topology result aggregate.
    pub p: Line,
    /// Negative-net line (`m_line_n`).
    pub n: Line,
    /// `m_width`
    pub width: i32,
    /// `m_gap` — edge-to-edge spacing between the coupled traces.
    pub gap: i32,
    /// `m_layers`.
    pub layers: LayerRange,

    // ---- shape machinery (m_p / m_n SHAPE_LINE_CHAINs) ----
    shape_p: ShapeLineChain,
    shape_n: ShapeLineChain,
    net_p: Option<NetHandle>,
    net_n: Option<NetHandle>,
    via_gap: i32,
    gap_constraint: RangedNum,
    has_vias: bool,
    via_p: Option<Via>,
    via_n: Option<Via>,
}

impl Clone for DiffPair {
    fn clone(&self) -> Self {
        DiffPair {
            p: self.p.clone(),
            n: self.n.clone(),
            width: self.width,
            gap: self.gap,
            layers: self.layers,
            shape_p: self.shape_p.clone(),
            shape_n: self.shape_n.clone(),
            net_p: self.net_p,
            net_n: self.net_n,
            via_gap: self.via_gap,
            gap_constraint: self.gap_constraint,
            has_vias: self.has_vias,
            via_p: self.via_p.as_ref().map(|v| v.clone_item()),
            via_n: self.via_n.as_ref().map(|v| v.clone_item()),
        }
    }
}

impl DiffPair {
    /// `DIFF_PAIR( const LINE& aP, const LINE& aN )` — builds the topology
    /// result aggregate. Mirrors the C++ ctor that copies the lines and their
    /// shapes/nets.
    pub fn new(p: Line, n: Line) -> Self {
        let shape_p = p.cline().clone();
        let shape_n = n.cline().clone();
        let net_p = p.base.net;
        let net_n = n.base.net;
        DiffPair {
            p,
            n,
            width: 0,
            gap: 0,
            layers: LayerRange::default(),
            shape_p,
            shape_n,
            net_p,
            net_n,
            via_gap: 0,
            gap_constraint: RangedNum::default(),
            has_vias: false,
            via_p: None,
            via_n: None,
        }
    }

    /// `DIFF_PAIR( int aGap )`
    pub fn with_gap(gap: i32) -> Self {
        DiffPair { gap_constraint: RangedNum::new(gap, 0, 0), ..Default::default() }
    }

    /// `DIFF_PAIR( const SHAPE_LINE_CHAIN& aP, const SHAPE_LINE_CHAIN& aN, int aGap )`
    pub fn from_chains(p: ShapeLineChain, n: ShapeLineChain, gap: i32) -> Self {
        DiffPair {
            shape_p: p,
            shape_n: n,
            gap_constraint: RangedNum::new(gap, 0, 0),
            ..Default::default()
        }
    }

    pub fn set_width(&mut self, width: i32) {
        self.width = width;
        self.n.set_width(width);
        self.p.set_width(width);
    }

    /// `void SetGap( int aGap )`
    pub fn set_gap(&mut self, gap: i32) {
        self.gap = gap;
        self.gap_constraint = RangedNum::new(gap, 10000, 10000);
    }

    pub fn set_layers(&mut self, layers: LayerRange) {
        self.layers = layers;
    }

    /// `void SetNets( NET_HANDLE aP, NET_HANDLE aN )`
    pub fn set_nets(&mut self, p: Option<NetHandle>, n: Option<NetHandle>) {
        self.net_p = p;
        self.net_n = n;
    }

    pub fn net_p(&self) -> Option<NetHandle> {
        self.net_p
    }

    pub fn net_n(&self) -> Option<NetHandle> {
        self.net_n
    }

    pub fn cp(&self) -> &ShapeLineChain {
        &self.shape_p
    }

    pub fn cn(&self) -> &ShapeLineChain {
        &self.shape_n
    }

    pub fn gap_constraint(&self) -> RangedNum {
        self.gap_constraint
    }

    /// `void SetShape( const SHAPE_LINE_CHAIN& aP, const SHAPE_LINE_CHAIN& aN, bool aSwapLanes )`
    pub fn set_shape(&mut self, p: ShapeLineChain, n: ShapeLineChain, swap_lanes: bool) {
        if swap_lanes {
            self.shape_p = n;
            self.shape_n = p;
        } else {
            self.shape_p = p;
            self.shape_n = n;
        }
    }

    /// `void Clear()`
    pub fn clear(&mut self) {
        self.shape_n.clear();
        self.shape_p.clear();
    }

    /// `void Append( const DIFF_PAIR& aOther )`
    pub fn append(&mut self, other: &DiffPair) {
        self.shape_n.append_chain(&other.shape_n);
        self.shape_p.append_chain(&other.shape_p);
    }

    /// `bool Empty() const`
    pub fn empty(&self) -> bool {
        self.shape_n.segment_count() == 0 || self.shape_p.segment_count() == 0
    }

    /// `bool BuildInitial( const DP_GATEWAY& aEntry, const DP_GATEWAY& aTarget, bool aPrefDiagonal )`
    pub fn build_initial(&mut self, entry: &DpGateway, target: &DpGateway, pref_diagonal: bool) -> bool {
        let p = Direction45::default().build_initial_trace(
            entry.anchor_p(),
            target.anchor_p(),
            pref_diagonal,
            corner_mode(),
        );
        let n = Direction45::default().build_initial_trace(
            entry.anchor_n(),
            target.anchor_n(),
            pref_diagonal,
            corner_mode(),
        );

        let mask = entry.allowed_angles() | ANG_STRAIGHT | ANG_OBTUSE;

        self.shape_p = p.clone();
        self.shape_n = n.clone();

        if entry.has_entry_lines() {
            if !entry.entry().check_connection_angle(self, mask) {
                return false;
            }

            self.shape_p = entry.entry().cp().clone();
            self.shape_n = entry.entry().cn().clone();
            self.shape_p.append_chain(&p);
            self.shape_n.append_chain(&n);
        } else {
            self.shape_p = p.clone();
            self.shape_n = n.clone();
        }

        let mask = target.allowed_angles() | ANG_STRAIGHT | ANG_OBTUSE;

        if target.has_entry_lines() {
            let mut t = target.clone();
            t.reverse();

            if !self.check_connection_angle(&t.entry(), mask) {
                return false;
            }

            self.shape_p.append_chain(t.entry().cp());
            self.shape_n.append_chain(t.entry().cn());
        }

        if !check_gap(&p, &n, self.gap_constraint.value()) {
            return false;
        }

        if p.self_intersecting().is_some() || n.self_intersecting().is_some() {
            return false;
        }

        if p.intersects_chain(&n) {
            return false;
        }

        true
    }

    /// `bool CheckConnectionAngle( const DIFF_PAIR& aOther, int aAllowedAngles ) const`
    pub fn check_connection_angle(&self, other: &DiffPair, allowed_angles: i32) -> bool {
        let check_p = if self.shape_p.segment_count() == 0 || other.shape_p.segment_count() == 0 {
            true
        } else {
            let p0 = Direction45::from_seg(&self.shape_p.csegment(-1), false);
            let p1 = Direction45::from_seg(&other.shape_p.csegment(0), false);
            (p0.angle(&p1) & allowed_angles) != 0
        };

        let check_n = if self.shape_n.segment_count() == 0 || other.shape_n.segment_count() == 0 {
            true
        } else {
            let n0 = Direction45::from_seg(&self.shape_n.csegment(-1), false);
            let n1 = Direction45::from_seg(&other.shape_n.csegment(0), false);
            (n0.angle(&n1) & allowed_angles) != 0
        };

        check_p && check_n
    }

    /// `double DIFF_PAIR::Skew() const`
    pub fn skew(&self) -> f64 {
        self.shape_p.length() as f64 - self.shape_n.length() as f64
    }

    /// `double DIFF_PAIR::TotalLength() const`
    pub fn total_length(&self) -> f64 {
        let len_p = self.shape_p.length() as f64;
        let len_n = self.shape_n.length() as f64;
        (len_n + len_p) / 2.0
    }

    /// `double DIFF_PAIR::CoupledLengthFactor() const`
    pub fn coupled_length_factor(&self) -> f64 {
        let t = self.total_length();
        if t == 0.0 {
            return 0.0;
        }
        self.coupled_length() / t
    }

    /// `int DIFF_PAIR::CoupledLength( const SEG& aP, const SEG& aN ) const`
    pub fn coupled_length_seg(&self, a_p: Seg, a_n: Seg) -> i32 {
        let dist = (a_p.distance_seg(&a_n) - self.width).abs() as i64;

        if a_p.approx_parallel(&a_n, DP_PARALLELITY_THRESHOLD) && self.gap_constraint.matches(dist) {
            if let Some((p_clip, _n_clip)) = common_parallel_projection(a_p, a_n) {
                return p_clip.length();
            }
        }
        0
    }

    /// `int64_t DIFF_PAIR::CoupledLength( const SHAPE_LINE_CHAIN& aP, const SHAPE_LINE_CHAIN& aN ) const`
    pub fn coupled_length_chains(&self, a_p: &ShapeLineChain, a_n: &ShapeLineChain) -> i64 {
        let mut total: i64 = 0;

        for i in 0..a_p.segment_count() {
            for j in 0..a_n.segment_count() {
                let sp = a_p.csegment(i);
                let sn = a_n.csegment(j);

                let dist = (sp.distance_seg(&sn) - self.width).abs() as i64;

                if sp.approx_parallel(&sn, DP_PARALLELITY_THRESHOLD)
                    && self.gap_constraint.matches(dist)
                {
                    if let Some((p_clip, _)) = common_parallel_projection(sp, sn) {
                        total += p_clip.length() as i64;
                    }
                }
            }
        }

        total
    }

    /// `void DIFF_PAIR::CoupledSegmentPairs( COUPLED_SEGMENTS_VEC& aPairs ) const`
    pub fn coupled_segment_pairs(&self) -> Vec<CoupledSegments> {
        let p = &self.shape_p;
        let n = &self.shape_n;
        let mut pairs = Vec::new();

        for i in 0..p.segment_count() {
            if p.is_arc_segment(i) {
                continue;
            }

            for j in 0..n.segment_count() {
                if n.is_arc_segment(j) {
                    continue;
                }

                let sp = p.segment(i);
                let sn = n.segment(j);

                let dist = (sp.distance_seg(&sn) - self.width).abs() as i64;

                if sp.approx_parallel(&sn, 2) && self.gap_constraint.matches(dist) {
                    if let Some((p_clip, n_clip)) = common_parallel_projection(sp, sn) {
                        pairs.push(CoupledSegments {
                            coupled_p: p_clip,
                            coupled_n: n_clip,
                            parent_p: sp,
                            parent_n: sn,
                            index_p: i,
                            index_n: j,
                        });
                    }
                }
            }
        }

        pairs
    }

    /// `double DIFF_PAIR::CoupledLength() const`
    pub fn coupled_length(&self) -> f64 {
        let pairs = self.coupled_segment_pairs();
        let mut l = 0.0;
        for pair in &pairs {
            l += pair.coupled_p.length() as f64;
        }
        l
    }

    /// `DP_PRIMITIVE_PAIR DIFF_PAIR::EndingPrimitives()`
    pub fn ending_primitives(&self) -> DpPrimitivePair {
        if self.has_vias {
            DpPrimitivePair::from_primitives(
                DpPrimKind::Via,
                (self.via_center_p(), self.via_center_p()),
                DpPrimKind::Via,
                (self.via_center_n(), self.via_center_n()),
            )
        } else {
            let s_p = self.shape_p.csegment(-1);
            let s_n = self.shape_n.csegment(-1);
            let mut dpair = DpPrimitivePair::from_primitives(
                DpPrimKind::Segment,
                (s_p.a, s_p.b),
                DpPrimKind::Segment,
                (s_n.a, s_n.b),
            );
            dpair.set_anchors(s_p.b, s_n.b);
            dpair
        }
    }

    fn via_center_p(&self) -> Vector2I {
        self.via_p.as_ref().map(|v| v.pos()).unwrap_or_else(|| Vector2I::new(0, 0))
    }

    fn via_center_n(&self) -> Vector2I {
        self.via_n.as_ref().map(|v| v.pos()).unwrap_or_else(|| Vector2I::new(0, 0))
    }

    /// `void AppendVias( const VIA& aViaP, const VIA& aViaN )`
    pub fn append_vias(&mut self, via_p: Via, via_n: Via) {
        self.has_vias = true;
        self.via_p = Some(via_p);
        self.via_n = Some(via_n);
    }

    pub fn ends_with_vias(&self) -> bool {
        self.has_vias
    }

    pub fn set_via_gap(&mut self, gap: i32) {
        self.via_gap = gap;
    }

    pub fn via_gap(&self) -> i32 {
        self.via_gap
    }
}

/// `DIFF_PAIR::COUPLED_SEGMENTS`
#[derive(Clone, Copy, Debug)]
pub struct CoupledSegments {
    pub coupled_p: Seg,
    pub coupled_n: Seg,
    pub parent_p: Seg,
    pub parent_n: Seg,
    pub index_p: i32,
    pub index_n: i32,
}
