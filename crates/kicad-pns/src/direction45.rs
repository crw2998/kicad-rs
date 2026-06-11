//! Ported from `libs/kimath/include/geometry/direction45.h` and
//! `libs/kimath/src/geometry/direction_45.cpp` — `DIRECTION_45`.
//!
//! This lives in kicad-pns (not kicad-math) because it is a router concept;
//! later router agents (placers, walkaround, optimizer) use it heavily.

use kicad_math::trigo::rotate_point_d;
use kicad_math::util::{kiround_i32, sign};
use kicad_math::{
    Seg, ShapeArc, ShapeLineChain, Vector2D, Vector2I, ANGLE_45, ANGLE_90, MIN_PRECISION_IU,
};

/// `DIRECTION_45::Directions`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum Direction {
    N = 0,
    NE = 1,
    E = 2,
    SE = 3,
    S = 4,
    SW = 5,
    W = 6,
    NW = 7,
    Undefined = -1,
}

const LAST: i32 = 8;

impl Direction {
    fn from_index(i: i32) -> Direction {
        match i {
            0 => Direction::N,
            1 => Direction::NE,
            2 => Direction::E,
            3 => Direction::SE,
            4 => Direction::S,
            5 => Direction::SW,
            6 => Direction::W,
            7 => Direction::NW,
            _ => Direction::Undefined,
        }
    }
}

/// `DIRECTION_45::CORNER_MODE`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CornerMode {
    /// H/V/45 with mitered corners (default)
    #[default]
    Mitered45 = 0,
    /// H/V/45 with filleted corners
    Rounded45 = 1,
    /// H/V only (90-degree corners)
    Mitered90 = 2,
    /// H/V with filleted corners
    Rounded90 = 3,
}

/// `DIRECTION_45::AngleType`
pub const ANG_OBTUSE: i32 = 0x01;
pub const ANG_RIGHT: i32 = 0x02;
pub const ANG_ACUTE: i32 = 0x04;
pub const ANG_STRAIGHT: i32 = 0x08;
pub const ANG_HALF_FULL: i32 = 0x10;
pub const ANG_UNDEFINED: i32 = 0x20;

/// `DIRECTION_45`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Direction45 {
    dir: Direction,
    is_90deg: bool,
}

impl Default for Direction45 {
    fn default() -> Self {
        Direction45 { dir: Direction::Undefined, is_90deg: false }
    }
}

impl Direction45 {
    pub fn new(dir: Direction) -> Self {
        Direction45 { dir, is_90deg: false }
    }

    pub fn from_vector(vec: Vector2I, ninety: bool) -> Self {
        let mut v = vec;
        v.y = -v.y;
        Direction45 { dir: construct(v), is_90deg: ninety }
    }

    pub fn from_seg(seg: &Seg, ninety: bool) -> Self {
        Self::from_vector(seg.b - seg.a, ninety)
    }

    pub fn from_arc(arc: &ShapeArc, ninety: bool) -> Self {
        Self::from_vector(arc.get_p1() - arc.get_p0(), ninety)
    }

    pub fn direction(&self) -> Direction {
        self.dir
    }

    /// `Format()`
    pub fn format(&self) -> &'static str {
        match self.dir {
            Direction::N => "north",
            Direction::NE => "north-east",
            Direction::E => "east",
            Direction::SE => "south-east",
            Direction::S => "south",
            Direction::SW => "south-west",
            Direction::W => "west",
            Direction::NW => "north-west",
            Direction::Undefined => "undefined",
        }
    }

    /// `Opposite()`
    pub fn opposite(&self) -> Direction45 {
        const OPPOSITE_MAP: [Direction; 9] = [
            Direction::S,
            Direction::SW,
            Direction::W,
            Direction::NW,
            Direction::N,
            Direction::NE,
            Direction::E,
            Direction::SE,
            Direction::Undefined,
        ];
        let idx = if self.dir == Direction::Undefined { 8 } else { self.dir as usize };
        Direction45 { dir: OPPOSITE_MAP[idx], is_90deg: self.is_90deg }
    }

    /// `Angle( aOther )`
    pub fn angle(&self, other: &Direction45) -> i32 {
        if self.dir == Direction::Undefined || other.dir == Direction::Undefined {
            return ANG_UNDEFINED;
        }

        let d = (self.dir as i32 - other.dir as i32).abs();

        if d == 1 || d == 7 {
            ANG_OBTUSE
        } else if d == 2 || d == 6 {
            ANG_RIGHT
        } else if d == 3 || d == 5 {
            ANG_ACUTE
        } else if d == 4 {
            ANG_HALF_FULL
        } else {
            ANG_STRAIGHT
        }
    }

    /// `IsObtuse( aOther )`
    pub fn is_obtuse(&self, other: &Direction45) -> bool {
        self.angle(other) == ANG_OBTUSE
    }

    /// `IsDiagonal()`
    pub fn is_diagonal(&self) -> bool {
        (self.dir as i32) % 2 == 1
    }

    pub fn is_defined(&self) -> bool {
        self.dir != Direction::Undefined
    }

    /// `Right()`: turns right by 45 (or 90) degrees.
    pub fn right(&self) -> Direction45 {
        let mut r = Direction45::default();

        if self.dir != Direction::Undefined {
            if self.is_90deg {
                r.dir = Direction::from_index((self.dir as i32 + 2) % LAST);
            } else {
                r.dir = Direction::from_index((self.dir as i32 + 1) % LAST);
            }
        }

        r
    }

    /// `Left()`: turns left by 45 (or 90) degrees.
    pub fn left(&self) -> Direction45 {
        let mut l = Direction45::default();

        if self.dir != Direction::Undefined {
            if self.is_90deg {
                l.dir = Direction::from_index((self.dir as i32 + LAST - 2) % LAST);
            } else {
                l.dir = Direction::from_index((self.dir as i32 + LAST - 1) % LAST);
            }
        }

        l
    }

    /// `ToVector()`
    pub fn to_vector(&self) -> Vector2I {
        match self.dir {
            Direction::N => Vector2I::new(0, -1),
            Direction::S => Vector2I::new(0, 1),
            Direction::E => Vector2I::new(1, 0),
            Direction::W => Vector2I::new(-1, 0),
            Direction::NE => Vector2I::new(1, -1),
            Direction::NW => Vector2I::new(-1, -1),
            Direction::SE => Vector2I::new(1, 1),
            Direction::SW => Vector2I::new(-1, 1),
            Direction::Undefined => Vector2I::new(0, 0),
        }
    }

    /// `Mask()`
    pub fn mask(&self) -> i32 {
        1 << (self.dir as i32)
    }

    /// `BuildInitialTrace`: 2-segment 45-degree-regime line chain between
    /// two points.
    pub fn build_initial_trace(
        &self,
        p0: Vector2I,
        p1: Vector2I,
        start_diagonal: bool,
        mode: CornerMode,
    ) -> ShapeLineChain {
        let start_diagonal =
            if self.dir == Direction::Undefined { start_diagonal } else { self.is_diagonal() };

        let w = (p1.x - p0.x).abs();
        let h = (p1.y - p0.y).abs();
        let sw = sign(p1.x - p0.x);
        let sh = sign(p1.y - p0.y);

        let is_90_mode = mode == CornerMode::Rounded90 || mode == CornerMode::Mitered90;
        let mut pl = ShapeLineChain::new();

        // Shortcut where we can generate just one segment and quit.
        if w == 0 || h == 0 || (!is_90_mode && h == w) {
            pl.append(p0);
            pl.append(p1);
            return pl;
        }

        let mp0;
        let mut mp1 = Vector2I::new(0, 0);
        let mut tangent_length = 0;

        if is_90_mode {
            if start_diagonal == (h >= w) {
                mp0 = Vector2I::new(w * sw, 0); // direction: E
            } else {
                mp0 = Vector2I::new(0, sh * h); // direction: N
            }
        } else if w > h {
            mp0 = Vector2I::new((w - h) * sw, 0); // direction: E
            mp1 = Vector2I::new(h * sw, h * sh); // direction: NE
            tangent_length = (w - h) - mp1.euclidean_norm();
        } else {
            mp0 = Vector2I::new(0, sh * (h - w)); // direction: N
            mp1 = Vector2I::new(sw * w, sh * w); // direction: NE
            tangent_length = (h - w) - mp1.euclidean_norm();
        }

        match mode {
            CornerMode::Mitered45 => {
                pl.append(p0);
                pl.append(if start_diagonal { p0 + mp1 } else { p0 + mp0 });
                pl.append(p1);
            }

            CornerMode::Rounded45 => {
                if w == h {
                    pl.append(p0);
                    pl.append(p1);
                } else {
                    let diag2: f64 = if tangent_length >= 0 {
                        mp1.squared_euclidean_norm() as f64
                    } else {
                        mp0.squared_euclidean_norm() as f64
                    };
                    let diag_length =
                        ((2.0 * diag2) - (2.0 * diag2 * (3.0 * std::f64::consts::FRAC_PI_4).cos()))
                            .sqrt();
                    let arc_radius =
                        kiround_i32(diag_length / (2.0 * (67.5 * std::f64::consts::PI / 180.0).cos()));

                    let rotation_sign = if w > h { -(sw * sh) } else { sw * sh };

                    if start_diagonal {
                        if tangent_length >= 0 {
                            // Positive tangentLength, diagonal start: arc goes at the start
                            let arc_endpoint = p1 - mp0.resize(tangent_length);
                            let mut arc = ShapeArc::default();
                            arc.construct_from_start_end_angle(
                                p0,
                                arc_endpoint,
                                ANGLE_45 * rotation_sign as f64,
                                0.0,
                            );

                            if arc.get_p0() == arc.get_p1() {
                                pl.append(p0);
                            } else {
                                pl.append_arc(&arc);
                            }

                            pl.append(p1);
                        } else {
                            // Negative tangentLength, diagonal start: arc goes at the end
                            let arc_endpoint = p0 + mp1.resize(tangent_length.abs());
                            let mut arc = ShapeArc::default();
                            arc.construct_from_start_end_angle(
                                arc_endpoint,
                                p1,
                                ANGLE_45 * rotation_sign as f64,
                                0.0,
                            );

                            pl.append(p0);

                            if arc.get_p0() == arc.get_p1() {
                                pl.append(p1);
                            } else {
                                pl.append_arc(&arc);
                            }
                        }
                    } else {
                        let mut center_dir = Vector2D::new(mp0.x as f64, mp0.y as f64);
                        rotate_point_d(&mut center_dir, ANGLE_90 * rotation_sign as f64);

                        if tangent_length >= 0 {
                            // Positive tangentLength: arc goes at the end
                            let arc_endpoint = p0 + mp0.resize(tangent_length);
                            let mut arc = ShapeArc::default();
                            arc.construct_from_start_end_angle(
                                arc_endpoint,
                                p1,
                                -(ANGLE_45 * rotation_sign as f64),
                                0.0,
                            );

                            pl.append(p0);

                            if arc.get_p0() == arc.get_p1() {
                                pl.append(p1);
                            } else {
                                pl.append_arc(&arc);
                            }
                        } else {
                            // Negative tangentLength: arc goes at the start
                            let arc_center =
                                p0 + center_dir.resize(arc_radius as f64).to_v2i_cast();
                            let mut ca = ShapeArc::from_center_start_angle(
                                arc_center,
                                p0,
                                -(ANGLE_45 * rotation_sign as f64),
                                0,
                            );

                            // Constructing with a center can lead to imprecise
                            // endpoint. We need to guarantee tangency of the
                            // endpoint.
                            let endpoint = ca.get_p1();

                            if (endpoint.y - p1.y).abs() < MIN_PRECISION_IU {
                                let fixed_end = Vector2I::new(endpoint.x, p1.y);
                                let start = ca.get_p0();
                                ca.construct_from_start_end_angle(
                                    start,
                                    fixed_end,
                                    ANGLE_45 * rotation_sign as f64,
                                    0.0,
                                );
                            } else if (endpoint.x - p1.x).abs() < MIN_PRECISION_IU {
                                let fixed_end = Vector2I::new(p1.x, endpoint.y);
                                let start = ca.get_p0();
                                ca.construct_from_start_end_angle(
                                    start,
                                    fixed_end,
                                    ANGLE_45 * rotation_sign as f64,
                                    0.0,
                                );
                            }

                            if ca.get_p0() == ca.get_p1() {
                                pl.append(p0);
                            } else {
                                pl.append_arc(&ca);
                            }

                            pl.append(p1);
                        }
                    }
                }
            }

            CornerMode::Mitered90 => {
                pl.append(p0);
                pl.append(p0 + mp0);
                pl.append(p1);
            }

            CornerMode::Rounded90 => {
                if w == h {
                    // we only need one arc without a straight line.
                    let mut arc = ShapeArc::default();
                    arc.construct_from_start_end_center(
                        p0,
                        p1,
                        p1 - mp0,
                        (sh == sw) != start_diagonal,
                        0.0,
                    );
                    pl.append_arc(&arc);
                    return pl;
                }

                if start_diagonal {
                    // Means start with the arc first
                    if h > w {
                        // Arc followed by a vertical line
                        let y = p0.y + (w * sh);
                        let arc_end = Vector2I::new(p1.x, y);
                        let arc_center = Vector2I::new(p0.x, y);
                        let mut arc = ShapeArc::default();
                        arc.construct_from_start_end_center(p0, arc_end, arc_center, sh != sw, 0.0);
                        pl.append_arc(&arc);
                        pl.append(p1);
                    } else {
                        // Arc followed by a horizontal line
                        let x = p0.x + (h * sw);
                        let arc_end = Vector2I::new(x, p1.y);
                        let arc_center = Vector2I::new(x, p0.y);
                        let mut arc = ShapeArc::default();
                        arc.construct_from_start_end_center(p0, arc_end, arc_center, sh == sw, 0.0);
                        pl.append_arc(&arc);
                        pl.append(p1);
                    }
                } else if w > h {
                    // Horizontal line followed by the arc
                    let x = p1.x - (h * sw);
                    let arc_end = Vector2I::new(x, p0.y);
                    let arc_center = Vector2I::new(x, p1.y);
                    pl.append(p0);
                    let mut arc = ShapeArc::default();
                    arc.construct_from_start_end_center(arc_end, p1, arc_center, sh != sw, 0.0);
                    pl.append_arc(&arc);
                } else {
                    // Vertical line followed by the arc
                    let y = p1.y - (w * sh);
                    let arc_end = Vector2I::new(p0.x, y);
                    let arc_center = Vector2I::new(p1.x, y);
                    pl.append(p0);
                    let mut arc = ShapeArc::default();
                    arc.construct_from_start_end_center(arc_end, p1, arc_center, sh == sw, 0.0);
                    pl.append_arc(&arc);
                }
            }
        }

        pl.simplify(0);
        pl
    }
}

/// `DIRECTION_45::construct_`
fn construct(vec: Vector2I) -> Direction {
    if vec.x == 0 && vec.y == 0 {
        return Direction::Undefined;
    }

    let mut mag = 360.0 - (180.0 / std::f64::consts::PI * (vec.y as f64).atan2(vec.x as f64)) + 90.0;

    if mag >= 360.0 {
        mag -= 360.0;
    }

    if mag < 0.0 {
        mag += 360.0;
    }

    let mut dir = ((mag + 22.5) / 45.0) as i32;

    if dir >= LAST {
        dir -= LAST;
    }

    if dir < 0 {
        dir += LAST;
    }

    Direction::from_index(dir)
}
