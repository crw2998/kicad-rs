//! RS-274X aperture macros (`%AM`): parse the definition, evaluate it with the
//! `%ADD` parameters, and build the flash polygon.
//!
//! Counterpart of gerbview's `am_param.cpp` / `am_primitive.cpp` /
//! `aperture_macro.cpp`.  It was written from the Gerber format specification
//! and checked against what this workspace's own plotter
//! (`kicad-plot/src/gerber_plotter.rs`) emits — **not** derived from the C++.
//!
//! NOTE(kicad parity): an earlier version of this note said the C++ sources
//! "are not available here".  That was wrong — they are fetchable at the
//! pinned corpus commit `87de73b20bb971b71dcf7f67d54867249acbeb98`
//! (`gerbview/am_param.cpp`, `gerbview/am_primitive.cpp`,
//! `gerbview/aperture_macro.cpp`).  This module has **not** yet been audited
//! against them; treat the parity of the details below as spec-derived, not
//! C++-derived.  One spot check was done: rotation about the macro origin
//! rather than the primitive centre is confirmed by `am_primitive.cpp:95`
//! ("rotation of primitives inside a macro must be always done around the
//! macro origin") and the per-primitive `RotatePoint( …, -rotation )` calls at
//! `:117-122`, `:144-149`, `:168-173`, `:189-194`, `:215-225`.
//!
//! Shapes exercised:
//!
//! | macro | primitives | expressions |
//! |---|---|---|
//! | `RoundRect` | 4 (outline), 1 (circle), 20 (vector line) | `$1+$1` |
//! | `RotRect` | 21 (center line) | — |
//! | `HorizOval` | 20, 1 | — |
//! | `Outline4P`..`Outline8P` | 4 | — |
//! | `FreePoly<n>` | 4 (literal corners spread over several lines) | — |
//!
//! Supported primitives: 0 (comment), 1 (circle), 2/20 (vector line),
//! 21 (center line), 22 (lower-left line, deprecated), 4 (outline),
//! 5 (regular polygon), 7 (thermal); variable definitions `$n=expr`; arithmetic
//! expressions with `+ - x X /`, unary minus and parentheses. Anything else
//! (6 moiré, exposure 2, unknown codes, unparsable expressions) is recorded as a
//! warning — never silently dropped.
//!
//! Coordinates are the file's native frame (Y up), in file units until scaled
//! by the caller's `conv_scale` (file unit -> gerbview IU). Rotation is
//! counter-clockwise, in degrees, about the macro ORIGIN (not the primitive's
//! centre), as the specification requires. Primitives are applied in order:
//! exposure on unions into the aperture, exposure off subtracts from it.

use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::vector2d::Vector2I;
use kicad_plot::convert_shapes::{transform_circle_to_polygon, ErrorLoc};

use super::image::GERB_IU_PER_MM;

/// One statement of a macro body (the `*`-terminated blocks).
#[derive(Debug, Clone)]
enum Statement {
    /// `$n=expr`
    Assign(usize, String),
    /// `code,p1,p2,...` (parameters kept as expression text).
    Primitive(i32, Vec<String>),
}

/// A parsed `%AM` definition.
#[derive(Debug, Clone)]
pub struct ApertureMacro {
    pub name: String,
    statements: Vec<Statement>,
    /// Blocks that could not be parsed at all (reported when flashed).
    parse_errors: Vec<String>,
}

impl ApertureMacro {
    /// Parse a macro body: everything between the `*` ending the name and the
    /// closing `%`, with line breaks already removed (the format ignores them).
    pub fn parse(name: &str, body: &str) -> ApertureMacro {
        let mut statements = Vec::new();
        let mut parse_errors = Vec::new();
        for block in body.split('*') {
            let block = block.trim();
            if block.is_empty() {
                continue;
            }
            // Comment: primitive code 0 followed by free text.
            if block == "0" || (block.starts_with('0') && !block[1..].starts_with(|c: char| c.is_ascii_digit() || c == ',')) {
                continue;
            }
            if let Some(rest) = block.strip_prefix('$') {
                if let Some((var, expr)) = rest.split_once('=') {
                    match var.trim().parse::<usize>() {
                        Ok(n) => statements.push(Statement::Assign(n, expr.trim().to_string())),
                        Err(_) => parse_errors.push(block.to_string()),
                    }
                    continue;
                }
            }
            let mut fields = block.split(',');
            let code = fields.next().unwrap_or("").trim();
            match code.parse::<i32>() {
                Ok(c) => statements.push(Statement::Primitive(
                    c,
                    fields.map(|f| f.trim().to_string()).collect(),
                )),
                Err(_) => parse_errors.push(block.to_string()),
            }
        }
        ApertureMacro { name: name.to_string(), statements, parse_errors }
    }

    /// Evaluate the macro with the `%ADD` parameters (`$1..`, file units) and
    /// build the flash polygon centred on the aperture origin, in gerbview IU
    /// (`conv_scale` = IU per file unit). The result is fractured (holes are
    /// keyholed into their outline) because the PNG renderer and the polygon
    /// converters only read outlines. Every unsupported or malformed construct
    /// is appended to `warnings`.
    pub fn build_polygon(
        &self,
        params: &[f64],
        conv_scale: f64,
        warnings: &mut Vec<String>,
    ) -> ShapePolySet {
        let mut vars: Vec<f64> = params.to_vec();
        let mut acc = ShapePolySet::new();
        let mut warn = |msg: String| {
            let msg = format!("RS274X: aperture macro {}: {msg}", self.name);
            if !warnings.contains(&msg) {
                warnings.push(msg);
            }
        };

        for bad in &self.parse_errors {
            warn(format!("cannot parse macro statement '{bad}'; ignored"));
        }

        for st in &self.statements {
            match st {
                Statement::Assign(n, expr) => match eval(expr, &vars) {
                    Some(v) => {
                        if *n == 0 {
                            warn(format!("invalid variable $0 in '${n}={expr}'"));
                            continue;
                        }
                        if vars.len() < *n {
                            vars.resize(*n, 0.0);
                        }
                        vars[*n - 1] = v;
                    }
                    None => warn(format!("cannot evaluate '{expr}'; assignment ignored")),
                },
                Statement::Primitive(code, raw) => {
                    let mut p = Vec::with_capacity(raw.len());
                    let mut ok = true;
                    for r in raw {
                        match eval(r, &vars) {
                            Some(v) => p.push(v),
                            None => {
                                warn(format!(
                                    "cannot evaluate parameter '{r}' of primitive {code}; primitive ignored"
                                ));
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        continue;
                    }
                    match primitive_polygon(*code, &p, conv_scale) {
                        Ok((exposure_on, shape)) => {
                            if shape.outline_count() == 0 {
                                continue;
                            }
                            if exposure_on {
                                acc.boolean_add(&shape);
                            } else {
                                acc.boolean_subtract(&shape);
                            }
                        }
                        Err(msg) => warn(msg),
                    }
                }
            }
        }

        acc.fracture(false);
        acc
    }
}

/// `get(p, i)` with a 0 default for an omitted trailing parameter.
fn arg(p: &[f64], i: usize) -> f64 {
    p.get(i).copied().unwrap_or(0.0)
}

/// Exposure parameter: 1 = on, 0 = off. 2 (toggle, removed from the spec) is
/// reported as unsupported.
fn exposure(v: f64, code: i32) -> Result<bool, String> {
    match v.round() as i64 {
        1 => Ok(true),
        0 => Ok(false),
        other => Err(format!(
            "primitive {code}: exposure {other} is not supported (only 0/1); primitive ignored"
        )),
    }
}

/// Rotate (x, y) counter-clockwise by `deg` about the origin (Y up).
fn rot(x: f64, y: f64, deg: f64) -> (f64, f64) {
    if deg == 0.0 {
        return (x, y);
    }
    let (s, c) = deg.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

/// A closed polygon from file-unit points, rotated then scaled to IU.
fn poly_from(points: &[(f64, f64)], rot_deg: f64, conv_scale: f64) -> ShapePolySet {
    let mut poly = ShapePolySet::new();
    poly.new_outline();
    for &(x, y) in points {
        let (x, y) = rot(x, y, rot_deg);
        poly.append(Vector2I::new(kiround(x * conv_scale), kiround(y * conv_scale)));
    }
    poly
}

/// Circle discretisation error: 5 µm, the same as the standard `C` aperture
/// (`geometry::arc_to_seg_error`).
fn circle_error() -> i32 {
    kiround(GERB_IU_PER_MM * 0.005)
}

fn circle(cx: f64, cy: f64, dia: f64, rot_deg: f64, conv_scale: f64) -> ShapePolySet {
    let mut poly = ShapePolySet::new();
    let radius = kiround(dia * conv_scale / 2.0);
    if radius <= 0 {
        return poly;
    }
    let (cx, cy) = rot(cx, cy, rot_deg);
    transform_circle_to_polygon(
        &mut poly,
        Vector2I::new(kiround(cx * conv_scale), kiround(cy * conv_scale)),
        radius,
        circle_error(),
        ErrorLoc::Inside,
        0,
    );
    poly
}

/// Axis-aligned rectangle [x0,x1]x[y0,y1] (file units), rotated about the origin.
fn rect(x0: f64, y0: f64, x1: f64, y1: f64, rot_deg: f64, conv_scale: f64) -> ShapePolySet {
    if x1 <= x0 || y1 <= y0 {
        return ShapePolySet::new();
    }
    poly_from(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], rot_deg, conv_scale)
}

/// Build one primitive: `(exposure_on, polygon)` or an "unsupported" message.
fn primitive_polygon(
    code: i32,
    p: &[f64],
    conv_scale: f64,
) -> Result<(bool, ShapePolySet), String> {
    let need = |n: usize| -> Result<(), String> {
        if p.len() < n {
            Err(format!(
                "primitive {code} needs at least {n} parameters, got {}; primitive ignored",
                p.len()
            ))
        } else {
            Ok(())
        }
    };
    match code {
        // Circle: exposure, diameter, centre x, centre y[, rotation].
        1 => {
            need(4)?;
            let on = exposure(p[0], code)?;
            Ok((on, circle(p[2], p[3], p[1], arg(p, 4), conv_scale)))
        }
        // Vector line: exposure, width, start x, start y, end x, end y, rotation.
        // A rectangle with butt ends along start->end.
        2 | 20 => {
            need(6)?;
            let on = exposure(p[0], code)?;
            let (w, sx, sy, ex, ey) = (p[1], p[2], p[3], p[4], p[5]);
            let (dx, dy) = (ex - sx, ey - sy);
            let len = (dx * dx + dy * dy).sqrt();
            if len == 0.0 || w <= 0.0 {
                return Ok((on, ShapePolySet::new()));
            }
            let (nx, ny) = (-dy / len * w / 2.0, dx / len * w / 2.0);
            let pts = [
                (sx + nx, sy + ny),
                (ex + nx, ey + ny),
                (ex - nx, ey - ny),
                (sx - nx, sy - ny),
            ];
            Ok((on, poly_from(&pts, arg(p, 6), conv_scale)))
        }
        // Center line: exposure, width, height, centre x, centre y, rotation.
        21 => {
            need(5)?;
            let on = exposure(p[0], code)?;
            let (w, h, cx, cy) = (p[1], p[2], p[3], p[4]);
            Ok((on, rect(cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0, arg(p, 5), conv_scale)))
        }
        // Lower-left line (deprecated): exposure, width, height, x, y, rotation.
        22 => {
            need(5)?;
            let on = exposure(p[0], code)?;
            let (w, h, x, y) = (p[1], p[2], p[3], p[4]);
            Ok((on, rect(x, y, x + w, y + h, arg(p, 5), conv_scale)))
        }
        // Outline: exposure, n, then n+1 points (the last repeats the first),
        // rotation.
        4 => {
            need(2)?;
            let on = exposure(p[0], code)?;
            let n = p[1].round().max(0.0) as usize;
            if n < 3 {
                return Err(format!(
                    "primitive 4: an outline needs >= 3 vertices, got {n}; primitive ignored"
                ));
            }
            need(2 + 2 * (n + 1))?;
            // The closing point duplicates the first: drop it (the chain is closed).
            let pts: Vec<(f64, f64)> = (0..n).map(|i| (p[2 + 2 * i], p[3 + 2 * i])).collect();
            Ok((on, poly_from(&pts, arg(p, 2 + 2 * (n + 1)), conv_scale)))
        }
        // Regular polygon: exposure, vertices, centre x, centre y, diameter, rotation.
        5 => {
            need(5)?;
            let on = exposure(p[0], code)?;
            let n = p[1].round() as i64;
            if !(3..=12).contains(&n) {
                return Err(format!(
                    "primitive 5: vertex count {n} outside 3..12; primitive ignored"
                ));
            }
            let (cx, cy, r) = (p[2], p[3], p[4] / 2.0);
            let pts: Vec<(f64, f64)> = (0..n)
                .map(|k| {
                    let a = std::f64::consts::TAU * k as f64 / n as f64;
                    (cx + r * a.cos(), cy + r * a.sin())
                })
                .collect();
            Ok((on, poly_from(&pts, arg(p, 5), conv_scale)))
        }
        // Thermal: centre x, centre y, outer diameter, inner diameter, gap,
        // rotation. A ring cut by a cross of `gap` width; always exposure on.
        7 => {
            need(5)?;
            let (cx, cy, od, id, gap, r) = (p[0], p[1], p[2], p[3], p[4], arg(p, 5));
            let mut ring = circle(cx, cy, od, r, conv_scale);
            ring.boolean_subtract(&circle(cx, cy, id, r, conv_scale));
            let half = od / 2.0 + 1.0; // cross bars overhang the ring
            ring.boolean_subtract(&rect(cx - half, cy - gap / 2.0, cx + half, cy + gap / 2.0, r, conv_scale));
            ring.boolean_subtract(&rect(cx - gap / 2.0, cy - half, cx + gap / 2.0, cy + half, r, conv_scale));
            Ok((true, ring))
        }
        6 => Err("primitive 6 (moire, deprecated) is not supported; primitive ignored".into()),
        other => Err(format!("unknown primitive code {other}; primitive ignored")),
    }
}

/// Evaluate a macro arithmetic expression: numbers, `$n` variables (unset = 0),
/// `+ -` and `x X /` (multiplication binds tighter), unary sign, parentheses.
fn eval(expr: &str, vars: &[f64]) -> Option<f64> {
    let toks: Vec<char> = expr.chars().filter(|c| !c.is_whitespace()).collect();
    if toks.is_empty() {
        return None;
    }
    let mut pos = 0;
    let v = parse_sum(&toks, &mut pos, vars)?;
    if pos == toks.len() && v.is_finite() {
        Some(v)
    } else {
        None
    }
}

fn parse_sum(t: &[char], pos: &mut usize, vars: &[f64]) -> Option<f64> {
    let mut v = parse_product(t, pos, vars)?;
    while let Some(&c) = t.get(*pos) {
        match c {
            '+' => {
                *pos += 1;
                v += parse_product(t, pos, vars)?;
            }
            '-' => {
                *pos += 1;
                v -= parse_product(t, pos, vars)?;
            }
            _ => break,
        }
    }
    Some(v)
}

fn parse_product(t: &[char], pos: &mut usize, vars: &[f64]) -> Option<f64> {
    let mut v = parse_unary(t, pos, vars)?;
    while let Some(&c) = t.get(*pos) {
        match c {
            'x' | 'X' => {
                *pos += 1;
                v *= parse_unary(t, pos, vars)?;
            }
            '/' => {
                *pos += 1;
                v /= parse_unary(t, pos, vars)?;
            }
            _ => break,
        }
    }
    Some(v)
}

fn parse_unary(t: &[char], pos: &mut usize, vars: &[f64]) -> Option<f64> {
    match t.get(*pos)? {
        '-' => {
            *pos += 1;
            Some(-parse_unary(t, pos, vars)?)
        }
        '+' => {
            *pos += 1;
            parse_unary(t, pos, vars)
        }
        '(' => {
            *pos += 1;
            let v = parse_sum(t, pos, vars)?;
            if t.get(*pos) != Some(&')') {
                return None;
            }
            *pos += 1;
            Some(v)
        }
        '$' => {
            *pos += 1;
            let start = *pos;
            while t.get(*pos).is_some_and(|c| c.is_ascii_digit()) {
                *pos += 1;
            }
            let n: usize = t[start..*pos].iter().collect::<String>().parse().ok()?;
            if n == 0 {
                return None;
            }
            Some(vars.get(n - 1).copied().unwrap_or(0.0))
        }
        c if c.is_ascii_digit() || *c == '.' => {
            let start = *pos;
            while t.get(*pos).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                *pos += 1;
            }
            // Optional exponent is not part of the Gerber number syntax.
            t[start..*pos].iter().collect::<String>().parse().ok()
        }
        _ => None,
    }
}
