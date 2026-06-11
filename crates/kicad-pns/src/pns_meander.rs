//! Port of `pns_meander.h` / `pns_meander.cpp` — `MEANDER_SETTINGS`,
//! `MEANDER_SHAPE` and `MEANDERED_LINE` (the length-tuning meander geometry).
//!
//! # Replacing the placer back-pointer
//!
//! In C++ a `MEANDER_SHAPE` holds a `MEANDER_PLACER_BASE*` and reads
//! `MeanderSettings()` / `Clearance()` / `CheckFit()` through it. Here those
//! become an explicit [`MeanderConfig`] (settings + clearance), and the
//! board-collision `CheckFit` becomes a closure passed to [`MeanderShape::fit`]
//! (the meander placer supplies the real collision test; tests pass an
//! always-accept closure). This keeps the fitting/turtle math fully
//! unit-testable without a board.
//!
//! # Parity notes
//! * Lengths are computed in `i64` internal units (C++ `long long`); the turtle
//!   runs on `Vector2D` (f64) exactly like C++.
//! * The arc-corner reconstruction (`MakeArc`) and dual-line baseline midpoint
//!   math match `updateBaseSegment`.

use kicad_math::{EdaAngle, Seg, ShapeArc, ShapeLineChain, Vector2D, Vector2I, ANGLE_90};
use kicad_core::MinOptMax;

/// `DEG2RAD(22.5)` factor reused in corner-radius math.
const TAN_22_5: f64 = 0.41421356237309503; // tan(22.5°)

/// `pcbIUScale.mmToIU(0.1)` = 100000 nm.
pub const DEFAULT_LENGTH_TOLERANCE: i64 = 100_000;
/// `1000000 * IU_PER_MM` (IU_PER_MM = 1_000_000).
pub const LENGTH_UNCONSTRAINED: i64 = 1_000_000 * 1_000_000;
/// `std::numeric_limits<int>::max()`.
pub const SKEW_UNCONSTRAINED: i32 = i32::MAX;

/// `enum MEANDER_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeanderType {
    /// `_|^|_`, single-sided.
    Single,
    Start,
    Finish,
    Turn,
    CheckStart,
    CheckFinish,
    Corner,
    Arc,
    /// No meander (straight line).
    Empty,
}

/// `enum MEANDER_STYLE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeanderStyle {
    /// Rounded (90 degree arc).
    Round,
    /// Chamfered (45 degree segment).
    Chamfer,
}

/// `enum MEANDER_SIDE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeanderSide {
    Left = -1,
    Default = 0,
    Right = 1,
}

/// `PNS::MEANDER_SETTINGS`.
#[derive(Clone, Debug)]
pub struct MeanderSettings {
    pub min_amplitude: i32,
    pub max_amplitude: i32,
    pub spacing: i32,
    pub step: i32,
    pub len_pad_to_die: i32,
    pub signal_extra_length: i64,
    pub signal_extra_delay: i64,
    pub target_length: MinOptMax<i64>,
    pub target_length_delay: MinOptMax<i64>,
    pub target_signal_length: MinOptMax<i64>,
    pub target_signal_length_delay: MinOptMax<i64>,
    pub target_skew: MinOptMax<i32>,
    pub target_skew_delay: MinOptMax<i32>,
    pub override_custom_rules: bool,
    pub corner_style: MeanderStyle,
    pub corner_radius_percentage: i32,
    pub single_sided: bool,
    pub initial_side: MeanderSide,
    pub length_tolerance: i32,
    pub keep_endpoints: bool,
    pub is_time_domain: bool,
}

impl Default for MeanderSettings {
    /// `MEANDER_SETTINGS::MEANDER_SETTINGS()`
    fn default() -> Self {
        let mut s = MeanderSettings {
            min_amplitude: 200_000,
            max_amplitude: 1_000_000,
            spacing: 600_000,
            step: 50_000,
            len_pad_to_die: 0,
            signal_extra_length: 0,
            signal_extra_delay: 0,
            target_length: MinOptMax::new(),
            target_length_delay: MinOptMax::new(),
            target_signal_length: MinOptMax::new(),
            target_signal_length_delay: MinOptMax::new(),
            target_skew: MinOptMax::new(),
            target_skew_delay: MinOptMax::new(),
            override_custom_rules: false,
            corner_style: MeanderStyle::Round,
            corner_radius_percentage: 80,
            single_sided: false,
            initial_side: MeanderSide::Left,
            length_tolerance: 0,
            keep_endpoints: false,
            is_time_domain: false,
        };
        s.set_target_length(LENGTH_UNCONSTRAINED);
        s.set_target_skew(0);
        s
    }
}

impl MeanderSettings {
    /// `void SetTargetLength( long long int aOpt )`
    pub fn set_target_length(&mut self, opt: i64) {
        self.target_length.set_opt(opt);
        if opt == LENGTH_UNCONSTRAINED {
            self.target_length.set_min(0);
            self.target_length.set_max(opt);
        } else {
            self.target_length.set_min(opt - DEFAULT_LENGTH_TOLERANCE);
            self.target_length.set_max(opt + DEFAULT_LENGTH_TOLERANCE);
        }
    }

    /// `void SetTargetSkew( int aOpt )`
    pub fn set_target_skew(&mut self, opt: i32) {
        self.target_skew.set_opt(opt);
        if opt == SKEW_UNCONSTRAINED {
            self.target_skew.set_min(0);
            self.target_skew.set_max(opt);
        } else {
            self.target_skew.set_min(opt - DEFAULT_LENGTH_TOLERANCE as i32);
            self.target_skew.set_max(opt + DEFAULT_LENGTH_TOLERANCE as i32);
        }
    }
}

/// Supplies what the C++ `MEANDER_PLACER_BASE*` back-pointer provided to a
/// `MEANDER_SHAPE`: the tuning [`MeanderSettings`] and the copper clearance.
pub trait MeanderConfig {
    /// `MEANDER_PLACER_BASE::MeanderSettings()`
    fn meander_settings(&self) -> &MeanderSettings;
    /// `MEANDER_PLACER_BASE::Clearance()`
    fn clearance(&self) -> i32;
}

/// A trivial [`MeanderConfig`] holding owned settings + a clearance — used by
/// the meander math tests and as a default placer config.
#[derive(Clone, Debug)]
pub struct BasicMeanderConfig {
    pub settings: MeanderSettings,
    pub clearance: i32,
}

impl MeanderConfig for BasicMeanderConfig {
    fn meander_settings(&self) -> &MeanderSettings {
        &self.settings
    }
    fn clearance(&self) -> i32 {
        self.clearance
    }
}

/// `PNS::MEANDER_SHAPE` — the geometry of a single meander.
pub struct MeanderShape<'c> {
    cfg: &'c dyn MeanderConfig,
    dual: bool,
    width: i32,
    amplitude: i32,
    baseline_offset: i32,
    mean_corner_radius: i32,
    target_base_len: i32,
    type_: MeanderType,
    p0: Vector2I,
    base_seg: Seg,
    clipped_base_seg: Seg,
    side: bool,
    shapes: [ShapeLineChain; 2],
    base_index: i32,

    // turtle state
    current_dir: Vector2D,
    current_pos: Vector2D,
    /// The chain the turtle is currently drawing into (`m_currentTarget`).
    scratch: ShapeLineChain,
}

impl<'c> MeanderShape<'c> {
    /// `MEANDER_SHAPE( MEANDER_PLACER_BASE* aPlacer, int aWidth, bool aIsDual )`
    pub fn new(cfg: &'c dyn MeanderConfig, width: i32, dual: bool) -> Self {
        MeanderShape {
            cfg,
            dual,
            width,
            amplitude: 0,
            baseline_offset: 0,
            mean_corner_radius: 0,
            target_base_len: 0,
            type_: MeanderType::Single,
            p0: Vector2I::new(0, 0),
            base_seg: Seg::new(Vector2I::new(0, 0), Vector2I::new(0, 0)),
            clipped_base_seg: Seg::new(Vector2I::new(0, 0), Vector2I::new(0, 0)),
            side: false,
            shapes: [ShapeLineChain::new(), ShapeLineChain::new()],
            base_index: 0,
            current_dir: Vector2D::new(0.0, 0.0),
            current_pos: Vector2D::new(0.0, 0.0),
            scratch: ShapeLineChain::new(),
        }
    }

    pub fn settings(&self) -> &MeanderSettings {
        self.cfg.meander_settings()
    }

    pub fn set_type(&mut self, t: MeanderType) {
        self.type_ = t;
    }

    pub fn type_(&self) -> MeanderType {
        self.type_
    }

    pub fn set_base_index(&mut self, i: i32) {
        self.base_index = i;
    }

    pub fn base_index(&self) -> i32 {
        self.base_index
    }

    pub fn amplitude(&self) -> i32 {
        self.amplitude
    }

    pub fn is_dual(&self) -> bool {
        self.dual
    }

    pub fn side(&self) -> bool {
        self.side
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    /// `VECTOR2I End() const`
    pub fn end(&self) -> Vector2I {
        self.clipped_base_seg.b
    }

    /// `const SHAPE_LINE_CHAIN& CLine( int aShape ) const`
    pub fn cline(&self, shape: usize) -> &ShapeLineChain {
        &self.shapes[shape]
    }

    /// `const SEG& BaseSegment() const`
    pub fn base_segment(&self) -> Seg {
        self.clipped_base_seg
    }

    pub fn set_baseline_offset(&mut self, offset: i32) {
        self.baseline_offset = offset;
    }

    pub fn baseline_offset(&self) -> i32 {
        self.baseline_offset
    }

    pub fn set_target_baseline_length(&mut self, length: i32) {
        self.target_base_len = length;
    }

    pub fn mean_corner_radius(&self) -> i32 {
        self.mean_corner_radius
    }

    /// `int MEANDER_SHAPE::spacing() const`
    pub fn spacing(&self) -> i32 {
        if !self.dual {
            (self.width + self.cfg.clearance()).max(self.settings().spacing)
        } else {
            let sp = self.width + self.cfg.clearance() + 2 * self.baseline_offset.abs();
            sp.max(self.settings().spacing)
        }
    }

    /// `int MEANDER_SHAPE::MinAmplitude() const`
    pub fn min_amplitude(&self) -> i32 {
        let mut min_amplitude = self.settings().min_amplitude;

        if self.settings().corner_style == MeanderStyle::Round {
            min_amplitude = min_amplitude.max(self.baseline_offset.abs() + self.width);
        } else {
            // NOTE(kicad parity): C++ writes `tan( 1 - tan( DEG2RAD(22.5) ) )`
            // — the outer `tan` of a dimensionless quantity. Reproduced exactly.
            let correction = (self.width as f64 * (1.0 - TAN_22_5).tan()) as i32;
            min_amplitude = min_amplitude.max(self.baseline_offset.abs() + correction);
        }

        min_amplitude
    }

    /// `int MEANDER_SHAPE::cornerRadius() const`
    pub fn corner_radius(&self) -> i32 {
        if self.amplitude == 0 {
            return 0;
        }

        let min_cr = if self.settings().corner_style == MeanderStyle::Round {
            self.baseline_offset.abs() + self.width / 2
        } else {
            self.baseline_offset.abs() + (self.width / 2) * (1.0 - TAN_22_5) as i32
        };

        let max_cr1 = (self.amplitude + self.baseline_offset.abs()) / 2;
        let max_cr2 = self.spacing() / 2;
        let max_cr = max_cr1.min(max_cr2);

        if max_cr < min_cr {
            // NOTE(kicad parity): wxCHECK2_MSG returns maxCr on failure.
            return max_cr;
        }

        let r_percent = self.settings().corner_radius_percentage;
        let opt_cr = (self.spacing() as i64 * r_percent as i64 / 200) as i32;

        opt_cr.clamp(min_cr, max_cr)
    }

    /// `int BaselineLength() const`
    pub fn baseline_length(&self) -> i32 {
        self.clipped_base_seg.length()
    }

    /// `long long int CurrentLength() const`
    pub fn current_length(&self) -> i64 {
        self.cline(0).length()
    }

    /// `long long int MinTunableLength() const`
    pub fn min_tunable_length(&mut self) -> i64 {
        let saved_target = self.target_base_len;
        let saved_amplitude = self.amplitude;
        let saved_shapes = [self.shapes[0].clone(), self.shapes[1].clone()];
        let saved_clipped = self.clipped_base_seg;
        let saved_mean_cr = self.mean_corner_radius;
        let saved_type = self.type_;

        self.set_target_baseline_length(self.baseline_length());
        let min_ampl = self.min_amplitude();
        self.resize(min_ampl);
        let len = self.current_length();

        // restore
        self.target_base_len = saved_target;
        self.amplitude = saved_amplitude;
        self.shapes = saved_shapes;
        self.clipped_base_seg = saved_clipped;
        self.mean_corner_radius = saved_mean_cr;
        self.type_ = saved_type;

        len
    }

    /// `void MakeCorner( const VECTOR2I& aP1, const VECTOR2I& aP2 )`
    pub fn make_corner(&mut self, p1: Vector2I, p2: Vector2I) {
        self.set_type(MeanderType::Corner);
        self.shapes[0].clear();
        self.shapes[1].clear();
        self.shapes[0].append(p1);
        self.shapes[1].append(p2);
        self.clipped_base_seg.a = p1;
        self.clipped_base_seg.b = p1;
    }

    /// `void MakeArc( const SHAPE_ARC& aArc1, const SHAPE_ARC& aArc2 )`
    pub fn make_arc(&mut self, arc1: &ShapeArc, arc2: &ShapeArc) {
        self.set_type(MeanderType::Corner);
        self.shapes[0].clear();
        self.shapes[1].clear();
        self.shapes[0].append_arc(arc1);
        self.shapes[1].append_arc(arc2);
        self.clipped_base_seg.a = arc1.get_p1();
        self.clipped_base_seg.b = arc1.get_p1();
    }

    /// `void MakeEmpty()`
    pub fn make_empty(&mut self) {
        self.update_base_segment();
        let dir = self.clipped_base_seg.b - self.clipped_base_seg.a;
        self.type_ = MeanderType::Empty;
        self.amplitude = 0;

        let off = if self.dual { self.baseline_offset } else { 0 };
        self.shapes[0] =
            self.gen_meander_shape(self.p0, vd(dir), self.side, MeanderType::Empty, off);
        if self.dual {
            self.shapes[1] =
                self.gen_meander_shape(self.p0, vd(dir), self.side, MeanderType::Empty, -off);
        }
    }

    /// `void Recalculate()`
    pub fn recalculate(&mut self) {
        let dir = self.base_seg.b - self.base_seg.a;
        let off = if self.dual { self.baseline_offset } else { 0 };
        self.shapes[0] = self.gen_meander_shape(self.p0, vd(dir), self.side, self.type_, off);
        if self.dual {
            self.shapes[1] =
                self.gen_meander_shape(self.p0, vd(dir), self.side, self.type_, -off);
        }
        self.update_base_segment();
    }

    /// `void Resize( int aAmpl )`
    pub fn resize(&mut self, ampl: i32) {
        if ampl < 0 {
            return;
        }
        let min_ampl = self.min_amplitude();
        self.amplitude = ampl.max(min_ampl);
        self.recalculate();
    }

    /// `void updateBaseSegment()`
    fn update_base_segment(&mut self) {
        if self.dual {
            let midp_a = half_vec(self.cline(0).cpoint(0) + self.cline(1).cpoint(0));
            let midp_b = half_vec(self.cline(0).clast_point() + self.cline(1).clast_point());
            self.clipped_base_seg.a = self.base_seg.line_project(midp_a);
            self.clipped_base_seg.b = self.base_seg.line_project(midp_b);
        } else {
            self.clipped_base_seg.a = self.base_seg.line_project(self.cline(0).cpoint(0));
            self.clipped_base_seg.b = self.base_seg.line_project(self.cline(0).clast_point());
        }
    }

    // ---- turtle graphics ------------------------------------------------

    fn start(&mut self, where_: Vector2D, dir: Vector2D) {
        self.scratch.clear();
        self.scratch.append(Vector2I::new(where_.x as i32, where_.y as i32));
        self.current_dir = dir;
        self.current_pos = where_;
    }

    fn forward(&mut self, length: i32) {
        if length < 5 {
            return;
        }
        self.current_pos += self.current_dir.resize(length as f64);
        let p = self.current_pos;
        self.scratch.append(Vector2I::new(p.x as i32, p.y as i32));
    }

    fn turn(&mut self, angle: EdaAngle) {
        kicad_math::trigo::rotate_point_d(&mut self.current_dir, angle);
    }

    fn miter(&mut self, radius: i32, side: bool) {
        if radius <= 0 {
            self.turn(if side { ANGLE_90 } else { -ANGLE_90 });
            return;
        }

        let dir = self.current_dir.resize(radius as f64);
        let lc = self.make_miter_shape(self.current_pos, dir, side);

        let last = lc.clast_point();
        self.current_pos = Vector2D::new(last.x as f64, last.y as f64);
        self.turn(if side { ANGLE_90 } else { -ANGLE_90 });
        self.scratch.append_chain(&lc);
    }

    fn u_shape(&mut self, sides: i32, corner: i32, top: i32) {
        self.forward(sides);
        self.miter(corner, true);
        self.forward(top);
        self.miter(corner, true);
        self.forward(sides);
    }

    /// `SHAPE_LINE_CHAIN makeMiterShape( const VECTOR2D& aP, const VECTOR2D& aDir, bool aSide )`
    fn make_miter_shape(&self, p: Vector2D, dir: Vector2D, side: bool) -> ShapeLineChain {
        let mut lc = ShapeLineChain::new();

        if dir.euclidean_norm() == 0.0 {
            lc.append(Vector2I::new(p.x as i32, p.y as i32));
            return lc;
        }

        let dir_u = dir;
        let dir_v = dir.perpendicular();

        let end_point = p + dir_u + dir_v * (if side { -1.0 } else { 1.0 });
        lc.append(Vector2I::new(p.x as i32, p.y as i32));

        match self.settings().corner_style {
            MeanderStyle::Round => {
                let arc_end = Vector2I::new(end_point.x as i32, end_point.y as i32);
                let mut arc = ShapeArc::default();
                arc.construct_from_start_end_angle(
                    Vector2I::new(p.x as i32, p.y as i32),
                    arc_end,
                    if side { -ANGLE_90 } else { ANGLE_90 },
                    0.0,
                );
                lc.append_arc(&arc);
            }
            MeanderStyle::Chamfer => {
                let radius = dir.euclidean_norm();
                let mut correction = 0.0;

                if self.dual && radius > self.mean_corner_radius as f64 {
                    correction = (-2.0 * self.baseline_offset.abs() as f64) * TAN_22_5;
                }

                let dir_cu = dir_u.resize(correction);
                let dir_cv = dir_v.resize(correction);

                let q = p - dir_cu;
                lc.append(Vector2I::new(q.x as i32, q.y as i32));
                let q = p + dir_u + (dir_v + dir_cv) * (if side { -1.0 } else { 1.0 });
                lc.append(Vector2I::new(q.x as i32, q.y as i32));

                let q = end_point;
                lc.append(Vector2I::new(q.x as i32, q.y as i32));
            }
        }

        lc
    }

    /// `SHAPE_LINE_CHAIN genMeanderShape(...)`
    fn gen_meander_shape(
        &mut self,
        p: Vector2I,
        a_dir: Vector2D,
        side: bool,
        type_: MeanderType,
        baseline_offset: i32,
    ) -> ShapeLineChain {
        let mut cr = self.corner_radius();
        let mut offset = baseline_offset;
        let spc = self.spacing();
        let amplitude = self.amplitude;
        let target_base_len = self.target_base_len;

        if side {
            offset = -offset;
        }

        let pd = Vector2D::new(p.x as f64, p.y as f64);
        let dir_u_b = a_dir.resize(offset as f64);
        let dir_v_b = dir_u_b.perpendicular();

        if 2 * cr > amplitude + offset.abs() {
            cr = (amplitude + offset.abs()) / 2;
        }
        if 2 * cr > spc {
            cr = spc / 2;
        }
        if cr - offset < 0 {
            cr = offset;
        }

        self.mean_corner_radius = cr;

        let s_corner = cr - offset;
        let u_corner = cr + offset;
        let start_side = amplitude - 2 * cr + offset.abs();
        let turn_side = amplitude - cr;
        let mut top = spc - 2 * cr;

        self.start(pd + dir_v_b, a_dir);

        match type_ {
            MeanderType::Empty => {
                let q = pd + dir_v_b + a_dir;
                self.scratch.append(Vector2I::new(q.x as i32, q.y as i32));
            }
            MeanderType::Start => {
                if target_base_len != 0 {
                    top = top.max(target_base_len - s_corner - u_corner * 2 + offset);
                }
                self.miter(s_corner, false);
                self.u_shape(start_side, u_corner, top);
                self.forward(s_corner.min(u_corner));
                self.forward(offset.abs());
            }
            MeanderType::Finish => {
                if target_base_len != 0 {
                    top = top.max(target_base_len - cr - spc);
                }
                self.start(pd - dir_u_b, a_dir);
                self.turn(-ANGLE_90);
                self.forward(s_corner.min(u_corner));
                self.forward(offset.abs());
                self.u_shape(start_side, u_corner, top);
                self.miter(s_corner, false);

                if target_base_len >= spc + cr {
                    let q = pd + dir_v_b + a_dir.resize(target_base_len as f64);
                    self.scratch.append(Vector2I::new(q.x as i32, q.y as i32));
                } else {
                    let q = pd + dir_v_b + a_dir.resize((2 * spc - cr) as f64);
                    self.scratch.append(Vector2I::new(q.x as i32, q.y as i32));
                }
            }
            MeanderType::Turn => {
                if target_base_len != 0 {
                    top = top.max(target_base_len - u_corner * 2 + offset * 2);
                }
                self.start(pd - dir_u_b, a_dir);
                self.turn(-ANGLE_90);
                self.forward(offset.abs());
                self.u_shape(turn_side, u_corner, top);
                self.forward(offset.abs());
            }
            MeanderType::Single => {
                if target_base_len != 0 {
                    top = top.max((target_base_len - s_corner * 2 - u_corner * 2) / 2);
                }
                self.miter(s_corner, false);
                self.u_shape(start_side, u_corner, top);
                self.miter(s_corner, false);
                let q = pd + dir_v_b + a_dir.resize((2 * spc) as f64);
                self.scratch.append(Vector2I::new(q.x as i32, q.y as i32));
            }
            _ => {}
        }

        let mut lc = std::mem::take(&mut self.scratch);

        if side {
            let axis = Seg::new(p, Vector2I::new(p.x + a_dir.x as i32, p.y + a_dir.y as i32));
            lc.mirror_axis(&axis);
        }

        lc
    }

    /// `bool Fit( MEANDER_TYPE aType, const SEG& aSeg, const VECTOR2I& aP, bool aSide )`
    ///
    /// `check_fit` is the board-collision test (C++ `MEANDER_PLACER_BASE::CheckFit`);
    /// it receives the candidate shape and returns whether it is collision-free.
    pub fn fit(
        &mut self,
        type_: MeanderType,
        seg: Seg,
        p: Vector2I,
        side: bool,
        check_fit: &mut dyn FnMut(&MeanderShape) -> bool,
    ) -> bool {
        let st = self.settings().clone();

        let (check_mode, prim1, prim2) = match type_ {
            MeanderType::CheckStart => (true, MeanderType::Start, MeanderType::Turn),
            MeanderType::CheckFinish => (true, MeanderType::Turn, MeanderType::Finish),
            _ => (false, MeanderType::Empty, MeanderType::Empty),
        };

        if check_mode {
            let mut m1 = MeanderShape::new(self.cfg, self.width, self.dual);
            let mut m2 = MeanderShape::new(self.cfg, self.width, self.dual);
            m1.set_baseline_offset(self.baseline_offset);
            m2.set_baseline_offset(self.baseline_offset);

            let c1 = m1.fit(prim1, seg, p, side, check_fit);
            let c2 = if c1 {
                m2.fit(prim2, seg, m1.end(), !side, check_fit)
            } else {
                false
            };

            if c1 && c2 {
                self.type_ = prim1;
                self.shapes[0] = m1.shapes[0].clone();
                self.shapes[1] = m1.shapes[1].clone();
                self.p0 = p;
                self.side = side;
                self.amplitude = m1.amplitude();
                self.dual = m1.dual;
                self.base_seg = m1.base_seg;
                self.base_index = m1.base_index;
                self.update_base_segment();
                self.baseline_offset = m1.baseline_offset;
                return true;
            }
            return false;
        }

        let min_ampl = self.min_amplitude();
        let max_ampl = st.max_amplitude.max(min_ampl);
        let min_corner_radius = self.width / 2;

        let mut ampl = max_ampl;
        while ampl >= min_ampl {
            self.amplitude = ampl;

            let dir = seg.b - seg.a;
            if self.dual {
                let off = self.baseline_offset;
                self.shapes[0] = self.gen_meander_shape(p, vd(dir), side, type_, off);
                self.shapes[1] = self.gen_meander_shape(p, vd(dir), side, type_, -off);
            } else {
                self.shapes[0] = self.gen_meander_shape(p, vd(dir), side, type_, 0);
            }

            self.type_ = type_;
            self.base_seg = seg;
            self.p0 = p;
            self.side = side;

            self.update_base_segment();

            if self.mean_corner_radius < min_corner_radius {
                ampl -= st.step;
                continue;
            }

            if check_fit(self) {
                return true;
            }

            ampl -= st.step;
        }

        false
    }
}

/// `VECTOR2D( const VECTOR2I& )`
fn vd(v: Vector2I) -> Vector2D {
    Vector2D::new(v.x as f64, v.y as f64)
}

/// Component-wise integer `/2` (C++ `VECTOR2I / 2`).
fn half_vec(v: Vector2I) -> Vector2I {
    Vector2I::new(v.x / 2, v.y / 2)
}

/// `PNS::MEANDERED_LINE` — a set of meanders fitted over a single/two lines.
pub struct MeanderedLine<'c> {
    cfg: &'c dyn MeanderConfig,
    dual: bool,
    width: i32,
    baseline_offset: i32,
    last: Vector2I,
    meanders: Vec<OwnedMeander>,
}

/// An owned meander shape result (the geometry + type), decoupled from the
/// borrow of `cfg` so it can be stored in a `Vec`.
#[derive(Clone)]
pub struct OwnedMeander {
    pub type_: MeanderType,
    pub shapes: [ShapeLineChain; 2],
    pub base_segment: Seg,
    pub amplitude: i32,
    pub base_index: i32,
}

impl<'c> MeanderedLine<'c> {
    pub fn new(cfg: &'c dyn MeanderConfig, dual: bool) -> Self {
        MeanderedLine {
            cfg,
            dual,
            width: 0,
            baseline_offset: 0,
            last: Vector2I::new(0, 0),
            meanders: Vec::new(),
        }
    }

    pub fn settings(&self) -> &MeanderSettings {
        self.cfg.meander_settings()
    }

    pub fn set_width(&mut self, width: i32) {
        self.width = width;
    }

    pub fn set_baseline_offset(&mut self, offset: i32) {
        self.baseline_offset = offset;
    }

    pub fn meanders(&self) -> &[OwnedMeander] {
        &self.meanders
    }

    pub fn clear(&mut self) {
        self.meanders.clear();
    }

    /// `void AddCorner( const VECTOR2I& aA, const VECTOR2I& aB )`
    pub fn add_corner(&mut self, a: Vector2I, b: Vector2I) {
        let mut m = MeanderShape::new(self.cfg, self.width, self.dual);
        m.make_corner(a, b);
        self.last = a;
        self.meanders.push(snapshot(&m));
    }

    /// `void AddMeander( MEANDER_SHAPE* aShape )`
    ///
    /// NOTE(kicad parity): `meander_segment` pushes snapshots inline (to avoid
    /// a borrow conflict with the `add_single_if_fits` closure); this remains
    /// for the meander-placer's direct use.
    #[allow(dead_code)]
    fn add_meander(&mut self, m: &MeanderShape) {
        self.last = m.base_segment().b;
        self.meanders.push(snapshot(m));
    }

    /// `void MeanderSegment( const SEG& aBase, bool aSide, int aBaseIndex )`
    ///
    /// Fits maximum-amplitude meanders along `base` and appends them.
    ///
    /// NOTE(kicad parity): the C++ `flipInitialSide()` lambda flips
    /// `m_initialSide` via `MEANDER_PLACER_BASE::UpdateSettings()` — a placer
    /// mutation. Since [`MeanderConfig`] is immutable here, the initial-side
    /// flip is omitted; the rest of the start/turn/finish/single state machine
    /// is ported faithfully. `check_fit` is the placer collision test.
    pub fn meander_segment(
        &mut self,
        base: Seg,
        side: bool,
        base_index: i32,
        check_fit: &mut dyn FnMut(&MeanderShape) -> bool,
    ) {
        let base_len = base.length() as f64;
        let single_sided = self.settings().single_sided;
        let mut side = side;
        let dir = vd(base.b - base.a);

        if !self.dual {
            self.add_corner(base.a, Vector2I::new(0, 0));
        }

        let mut turning = false;
        let mut started = false;
        self.last = base.a;

        loop {
            let mut m = MeanderShape::new(self.cfg, self.width, self.dual);
            m.set_baseline_offset(self.baseline_offset);
            m.set_base_index(base_index);

            let thr = m.spacing() as f64;
            let mut fail = false;
            let remaining = base_len - (self.last - base.a).euclidean_norm() as f64;
            let step = self.settings().step;

            if remaining < step as f64 {
                break;
            }

            // addSingleIfFits, inlined (no flipInitialSide).
            let add_single_if_fits =
                |m: &mut MeanderShape,
                 side: &mut bool,
                 started: &mut bool,
                 meanders: &mut Vec<OwnedMeander>,
                 last: &mut Vector2I,
                 cf: &mut dyn FnMut(&MeanderShape) -> bool| {
                    let mut fail = true;
                    if m.fit(MeanderType::Single, base, *last, *side, cf) {
                        *last = m.base_segment().b;
                        meanders.push(snapshot(m));
                        fail = false;
                        *started = false;
                    }
                    if fail && !single_sided && m.fit(MeanderType::Single, base, *last, !*side, cf)
                    {
                        *last = m.base_segment().b;
                        meanders.push(snapshot(m));
                        fail = false;
                        *started = false;
                        *side = !*side;
                    }
                    fail
                };

            if !single_sided && remaining > 3.0 * thr {
                if !turning {
                    let mut found = false;
                    for i in 0..2 {
                        let check_side = if i == 0 { side } else { !side };
                        if m.fit(MeanderType::CheckStart, base, self.last, check_side, check_fit) {
                            turning = true;
                            self.last = m.base_segment().b;
                            self.meanders.push(snapshot(&m));
                            side = !check_side;
                            started = true;
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        fail = add_single_if_fits(
                            &mut m,
                            &mut side,
                            &mut started,
                            &mut self.meanders,
                            &mut self.last,
                            check_fit,
                        );
                    }
                } else {
                    let rv = m.fit(MeanderType::CheckFinish, base, self.last, side, check_fit);
                    if rv {
                        m.fit(MeanderType::Turn, base, self.last, side, check_fit);
                        self.last = m.base_segment().b;
                        self.meanders.push(snapshot(&m));
                        side = !side;
                        started = true;
                    } else {
                        m.fit(MeanderType::Finish, base, self.last, side, check_fit);
                        started = false;
                        self.last = m.base_segment().b;
                        self.meanders.push(snapshot(&m));
                        turning = false;
                    }
                }
            } else if !single_sided && started {
                let rv = m.fit(MeanderType::Finish, base, self.last, side, check_fit);
                if rv {
                    self.last = m.base_segment().b;
                    self.meanders.push(snapshot(&m));
                }
                break;
            } else if !turning && remaining > thr * 2.0 {
                fail = add_single_if_fits(
                    &mut m,
                    &mut side,
                    &mut started,
                    &mut self.meanders,
                    &mut self.last,
                    check_fit,
                );
            } else {
                fail = true;
            }

            let remaining = base_len - (self.last - base.a).euclidean_norm() as f64;
            if remaining < step as f64 {
                break;
            }

            if fail {
                let mut tmp = MeanderShape::new(self.cfg, self.width, self.dual);
                tmp.set_baseline_offset(self.baseline_offset);
                tmp.set_base_index(base_index);
                let next_p = tmp.spacing() - 2 * tmp.corner_radius() + step;
                let pn = self.last + dir.resize(next_p as f64).to_v2i_cast();
                if base.contains_point(pn) && !self.dual {
                    self.add_corner(pn, Vector2I::new(0, 0));
                } else {
                    break;
                }
            }
        }

        if !self.dual {
            self.add_corner(base.b, Vector2I::new(0, 0));
        }
    }
}

/// Snapshot a `MeanderShape`'s geometry into an [`OwnedMeander`].
fn snapshot(m: &MeanderShape) -> OwnedMeander {
    OwnedMeander {
        type_: m.type_(),
        shapes: [m.shapes[0].clone(), m.shapes[1].clone()],
        base_segment: m.base_segment(),
        amplitude: m.amplitude(),
        base_index: m.base_index(),
    }
}
