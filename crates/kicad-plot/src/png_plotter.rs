//! PNG rasterization plotter — Rust port of
//! `common/plotters/PNG_plotter.cpp` (`PNG_PLOTTER`).
//!
//! The C++ implementation draws through Cairo (`cairo_image_surface`); this
//! port replaces Cairo with a small built-in software rasterizer (non-zero
//! winding scanline polygon fill + round-cap/round-join stroking, the same
//! cap/join configuration `StartPlot` sets on the Cairo context) and writes
//! the PNG container itself (RGBA8, zlib via `flate2` — the dependency the
//! PDF plotter already uses).
//!
//! NOTE(kicad parity): two documented deviations from the Cairo backend —
//! 1. no anti-aliasing (`--no-antialias` / `SetAntialias` is accepted and
//!    ignored; output corresponds to `CAIRO_ANTIALIAS_NONE`), and
//! 2. dashed line styles render solid (`SetDash` stores but the rasterizer
//!    does not segment strokes).
//!
//! Both only affect pixel styling, not geometry.

use crate::plotter::{Plotter, PlotterState};
use crate::types::{
    Color4D, FillType, LineStyle, PlotData, PlotFormat, DO_NOT_SET_LINE_WIDTH,
    USE_DEFAULT_LINE_WIDTH,
};
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::trigo::rotate_point;
use kicad_math::{EdaAngle, Vector2D, Vector2I};

/// `DEFAULT_PNG_DPI` / `MIN_PNG_DPI` / `MAX_PNG_DPI` (`plotter_png.h`).
pub const DEFAULT_PNG_DPI: i32 = 300;
pub const MIN_PNG_DPI: i32 = 72;
pub const MAX_PNG_DPI: i32 = 2400;

/// `PNG_PLOTTER` (`plotter_png.h`).
pub struct PngPlotter {
    st: PlotterState,
    width: i32,
    height: i32,
    dpi: i32,
    antialias: bool,
    background: Color4D,
    current_color: Color4D,
    /// Device-space points of the current pen path (`PenTo` accumulation).
    pen_path: Vec<Vector2D>,
    /// RGBA8 pixel buffer (row-major), allocated by `start_plot`.
    pixels: Vec<u8>,
    /// Encoded PNG (filled by `end_plot`).
    out: Vec<u8>,
}

impl Default for PngPlotter {
    fn default() -> Self {
        Self::new()
    }
}

impl PngPlotter {
    pub fn new() -> Self {
        PngPlotter {
            st: PlotterState::default(),
            width: 0,
            height: 0,
            dpi: DEFAULT_PNG_DPI,
            antialias: true,
            background: Color4D::new(0.0, 0.0, 0.0, 0.0), // transparent
            current_color: Color4D::BLACK,
            pen_path: Vec::new(),
            pixels: Vec::new(),
            out: Vec::new(),
        }
    }

    pub fn get_default_file_extension() -> &'static str {
        "png"
    }

    /// `SetPixelSize`.
    pub fn set_pixel_size(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
    }

    /// `SetResolution`.
    pub fn set_resolution(&mut self, dpi: i32) {
        self.dpi = dpi;
    }

    /// `SetAntialias` — accepted for interface parity; the rasterizer is
    /// always non-anti-aliased (see module NOTE).
    pub fn set_antialias(&mut self, antialias: bool) {
        self.antialias = antialias;
    }

    /// `SetBackgroundColor` (default is transparent).
    pub fn set_background_color(&mut self, color: Color4D) {
        self.background = color;
    }

    /// `SetColorMode`.
    pub fn set_color_mode(&mut self, mode: bool) {
        self.st.color_mode = mode;
    }

    /// The finalized PNG bytes (call after `end_plot`).
    pub fn output(&self) -> &[u8] {
        &self.out
    }

    pub fn into_output(self) -> Vec<u8> {
        self.out
    }

    // ------------------------------------------------------------------
    // Coordinate transforms — `PNG_PLOTTER::userToDeviceCoordinates`
    // (`PNG_plotter.cpp:650`): unlike the base class there is no paper-Y
    // flip; mirror flips X over the pixel width.
    // ------------------------------------------------------------------

    fn utd(&self, p: Vector2I) -> Vector2D {
        let mut x =
            (p.x - self.st.plot_offset.x) as f64 * self.st.plot_scale / self.st.iu_per_device_unit;
        let mut y =
            (p.y - self.st.plot_offset.y) as f64 * self.st.plot_scale / self.st.iu_per_device_unit;

        if self.st.plot_mirror {
            x = self.width as f64 - x;
        }

        if self.st.yaxis_reversed {
            y = self.height as f64 - y;
        }

        Vector2D::new(x, y)
    }

    /// `PNG_PLOTTER::userToDeviceSize( double )`.
    fn utd_size(&self, size: f64) -> f64 {
        (size * self.st.plot_scale / self.st.iu_per_device_unit).abs()
    }

    fn pen_width_px(&self) -> f64 {
        let w = self.utd_size(self.st.current_pen_width.max(0) as f64);
        if w > 0.0 {
            w
        } else {
            1.0
        }
    }

    // ------------------------------------------------------------------
    // Rasterizer
    // ------------------------------------------------------------------

    fn put_span(&mut self, y: i32, x0: i32, x1: i32) {
        if y < 0 || y >= self.height {
            return;
        }

        let x0 = x0.max(0);
        let x1 = x1.min(self.width);

        if x0 >= x1 {
            return;
        }

        let (r, g, b, a) = (
            (self.current_color.r * 255.0).round() as u32 as u8,
            (self.current_color.g * 255.0).round() as u32 as u8,
            (self.current_color.b * 255.0).round() as u32 as u8,
            (self.current_color.a * 255.0).round() as u32 as u8,
        );

        let row = (y as usize) * (self.width as usize) * 4;
        let alpha = a as u32;

        for x in x0..x1 {
            let idx = row + (x as usize) * 4;

            if alpha == 255 {
                self.pixels[idx] = r;
                self.pixels[idx + 1] = g;
                self.pixels[idx + 2] = b;
                self.pixels[idx + 3] = 255;
            } else if alpha > 0 {
                // Source-over compositing.
                let inv = 255 - alpha;
                let dst_a = self.pixels[idx + 3] as u32;
                let out_a = alpha + dst_a * inv / 255;

                for (c, src) in [(0usize, r as u32), (1, g as u32), (2, b as u32)] {
                    let dst = self.pixels[idx + c] as u32;
                    let v = (src * alpha + dst * dst_a * inv / 255)
                        .checked_div(out_a)
                        .unwrap_or(0);
                    self.pixels[idx + c] = v.min(255) as u8;
                }

                self.pixels[idx + 3] = out_a.min(255) as u8;
            }
        }
    }

    /// Non-zero-winding scanline fill of one or more device-space subpaths
    /// (each subpath implicitly closed) — the Cairo default fill rule.
    fn fill_paths_device(&mut self, paths: &[Vec<Vector2D>]) {
        if self.pixels.is_empty() {
            return;
        }

        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;

        for path in paths {
            for p in path {
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
        }

        if !min_y.is_finite() || !max_y.is_finite() {
            return;
        }

        let y0 = (min_y.floor() as i32).max(0);
        let y1 = (max_y.ceil() as i32).min(self.height - 1);
        let mut crossings: Vec<(f64, i32)> = Vec::new();

        for y in y0..=y1 {
            let sy = y as f64 + 0.5;
            crossings.clear();

            for path in paths {
                let n = path.len();

                if n < 3 {
                    continue;
                }

                for i in 0..n {
                    let a = path[i];
                    let b = path[(i + 1) % n];

                    if (a.y <= sy && b.y > sy) || (b.y <= sy && a.y > sy) {
                        let t = (sy - a.y) / (b.y - a.y);
                        let x = a.x + t * (b.x - a.x);
                        let dir = if b.y > a.y { 1 } else { -1 };
                        crossings.push((x, dir));
                    }
                }
            }

            if crossings.is_empty() {
                continue;
            }

            crossings.sort_by(|p, q| p.0.partial_cmp(&q.0).unwrap_or(std::cmp::Ordering::Equal));

            let mut winding = 0;
            let mut span_start = 0.0f64;

            for &(x, dir) in crossings.iter() {
                let was_inside = winding != 0;
                winding += dir;
                let is_inside = winding != 0;

                if !was_inside && is_inside {
                    span_start = x;
                } else if was_inside && !is_inside {
                    self.put_span(y, span_start.round() as i32, x.round() as i32);
                }
            }
        }
    }

    fn fill_path_device(&mut self, path: &[Vector2D]) {
        self.fill_paths_device(&[path.to_vec()]);
    }

    fn fill_circle_device(&mut self, c: Vector2D, radius: f64) {
        if self.pixels.is_empty() || radius <= 0.0 {
            return;
        }

        let y0 = ((c.y - radius).floor() as i32).max(0);
        let y1 = ((c.y + radius).ceil() as i32).min(self.height - 1);

        for y in y0..=y1 {
            let dy = y as f64 + 0.5 - c.y;
            let d2 = radius * radius - dy * dy;

            if d2 <= 0.0 {
                continue;
            }

            let dx = d2.sqrt();
            self.put_span(y, (c.x - dx).round() as i32, (c.x + dx).round() as i32);
        }
    }

    /// Stroke a device-space segment with round caps (a "stadium" shape).
    fn stroke_segment_device(&mut self, a: Vector2D, b: Vector2D, width: f64) {
        let half = (width / 2.0).max(0.5);
        let d = b - a;
        let len = (d.x * d.x + d.y * d.y).sqrt();

        if len > f64::EPSILON {
            let nx = -d.y / len * half;
            let ny = d.x / len * half;
            let quad = vec![
                Vector2D::new(a.x + nx, a.y + ny),
                Vector2D::new(b.x + nx, b.y + ny),
                Vector2D::new(b.x - nx, b.y - ny),
                Vector2D::new(a.x - nx, a.y - ny),
            ];
            self.fill_path_device(&quad);
        }

        self.fill_circle_device(a, half);
        self.fill_circle_device(b, half);
    }

    fn stroke_path_device(&mut self, path: &[Vector2D], width: f64) {
        if path.len() == 1 {
            self.fill_circle_device(path[0], (width / 2.0).max(0.5));
            return;
        }

        for w in path.windows(2) {
            self.stroke_segment_device(w[0], w[1], width);
        }
    }

    fn flush_pen(&mut self) {
        if self.pen_path.len() >= 2 {
            let path = std::mem::take(&mut self.pen_path);
            let width = self.pen_width_px();
            self.stroke_path_device(&path, width);
        } else {
            self.pen_path.clear();
        }
    }

    fn circle_device_path(&self, center: Vector2D, radius: f64) -> Vec<Vector2D> {
        // Match Cairo's circle flattening closely enough: segment count by
        // radius, clamped.
        let segs = ((radius * std::f64::consts::PI / 2.0) as usize).clamp(16, 256);
        (0..segs)
            .map(|i| {
                let t = (i as f64) / (segs as f64) * std::f64::consts::TAU;
                Vector2D::new(center.x + radius * t.cos(), center.y + radius * t.sin())
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // PNG container
    // ------------------------------------------------------------------

    fn encode_png(&self) -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        let w = self.width as usize;
        let h = self.height as usize;

        // Filter type 0 (None) per scanline.
        let mut raw = Vec::with_capacity(h * (1 + w * 4));

        for y in 0..h {
            raw.push(0u8);
            let row = y * w * 4;
            raw.extend_from_slice(&self.pixels[row..row + w * 4]);
        }

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        let _ = enc.write_all(&raw);
        let idat = enc.finish().unwrap_or_default();

        let mut out = Vec::with_capacity(idat.len() + 128);
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&(self.width as u32).to_be_bytes());
        ihdr.extend_from_slice(&(self.height as u32).to_be_bytes());
        // bit depth 8, color type 6 (RGBA), compression 0, filter 0, no interlace
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        png_chunk(&mut out, b"IHDR", &ihdr);

        // pHYs: pixels per metre from dpi (Cairo writes this too).
        let ppm = (self.dpi as f64 / 0.0254).round() as u32;
        let mut phys = Vec::with_capacity(9);
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.push(1);
        png_chunk(&mut out, b"pHYs", &phys);

        png_chunk(&mut out, b"IDAT", &idat);
        png_chunk(&mut out, b"IEND", &[]);
        out
    }
}

fn png_crc(data: &[u8]) -> u32 {
    // Standard PNG CRC-32 (ISO 3309), bitwise implementation.
    let mut crc: u32 = 0xFFFF_FFFF;

    for &byte in data {
        crc ^= byte as u32;

        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }

    !crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = png_crc(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

impl Plotter for PngPlotter {
    fn state(&self) -> &PlotterState {
        &self.st
    }

    fn state_mut(&mut self) -> &mut PlotterState {
        &mut self.st
    }

    fn as_plotter_mut(&mut self) -> &mut dyn Plotter {
        self
    }

    fn plotter_type(&self) -> PlotFormat {
        PlotFormat::Png
    }

    /// `PNG_PLOTTER::StartPlot` (`PNG_plotter.cpp:69`).
    fn start_plot(&mut self, _page_number: &str) -> bool {
        // Cairo image surfaces are limited to INT16_MAX per dimension.
        const MAX_PNG_DIMENSION: i32 = 32767;

        if self.width <= 0
            || self.height <= 0
            || self.width > MAX_PNG_DIMENSION
            || self.height > MAX_PNG_DIMENSION
        {
            return false;
        }

        self.pixels = vec![0u8; (self.width as usize) * (self.height as usize) * 4];
        self.out.clear();
        self.pen_path.clear();
        self.st.pen_state = b'Z';

        if self.background.a > 0.0 {
            let bg = self.background;
            let saved = self.current_color;
            self.current_color = bg;

            for y in 0..self.height {
                self.put_span(y, 0, self.width);
            }

            self.current_color = saved;
        }

        // Force color / pen caches to miss on first use.
        self.current_color = Color4D::BLACK;
        self.st.current_pen_width = -1;
        true
    }

    /// `PNG_PLOTTER::EndPlot` — encodes the PNG (the caller writes the file).
    fn end_plot(&mut self) -> bool {
        if self.pixels.is_empty() {
            return false;
        }

        self.flush_pen();
        self.out = self.encode_png();
        true
    }

    /// `PNG_PLOTTER::SetCurrentLineWidth` (`PNG_plotter.cpp:163`).
    fn set_current_line_width(&mut self, a_width: i32, _data: Option<&PlotData>) {
        let width = if a_width == DO_NOT_SET_LINE_WIDTH {
            return;
        } else if a_width == USE_DEFAULT_LINE_WIDTH {
            self.st.render_settings.default_pen_width
        } else {
            a_width
        };

        if width != self.st.current_pen_width {
            // A pen-width change mid-path must not restyle already-drawn
            // segments: flush first (Cairo strokes on cairo_stroke; the
            // plot code always finishes paths before changing pens).
            self.flush_pen();
            self.st.current_pen_width = width;
        }
    }

    /// `PNG_PLOTTER::SetColor` (`PNG_plotter.cpp:178`).
    fn set_color(&mut self, color: Color4D) {
        let effective = if self.st.color_mode {
            let mut c = color;

            if self.st.negative_mode {
                c.r = 1.0 - c.r;
                c.g = 1.0 - c.g;
                c.b = 1.0 - c.b;
            }

            c
        } else {
            let mut k = if color == Color4D::WHITE { 1.0 } else { 0.0 };

            if self.st.negative_mode {
                k = 1.0 - k;
            }

            Color4D::new(k, k, k, 1.0)
        };

        if effective != self.current_color {
            self.flush_pen();
            self.current_color = effective;
        }
    }

    /// `PNG_PLOTTER::SetDash` — stored but rendered solid (module NOTE).
    fn set_dash(&mut self, _line_width: i32, _line_style: LineStyle) {}

    /// `PNG_PLOTTER::SetViewport` (`PNG_plotter.cpp:277`).
    fn set_viewport(&mut self, offset: Vector2I, ius_per_decimil: f64, scale: f64, mirror: bool) {
        self.st.plot_offset = offset;
        self.st.ius_per_decimil = ius_per_decimil;
        self.st.plot_scale = scale;
        self.st.plot_mirror = mirror;

        // 10000 decimils per inch; m_dpi pixels per inch.
        self.st.iu_per_device_unit = ius_per_decimil * 10000.0 / self.dpi as f64;
    }

    /// `PNG_PLOTTER::Rect` (`PNG_plotter.cpp:289`).
    fn rect(&mut self, p1: Vector2I, p2: Vector2I, fill: FillType, width: i32, _corner_radius: i32) {
        let start = self.utd(p1);
        let end = self.utd(p2);

        let path = vec![
            Vector2D::new(start.x.min(end.x), start.y.min(end.y)),
            Vector2D::new(start.x.max(end.x), start.y.min(end.y)),
            Vector2D::new(start.x.max(end.x), start.y.max(end.y)),
            Vector2D::new(start.x.min(end.x), start.y.max(end.y)),
        ];

        if fill == FillType::NoFill {
            self.set_current_line_width(width, None);
            let w = self.pen_width_px();
            let mut closed = path.clone();
            closed.push(path[0]);
            self.stroke_path_device(&closed, w);
        } else {
            self.fill_path_device(&path);
        }
    }

    /// `PNG_PLOTTER::Circle` (`PNG_plotter.cpp:314`).
    fn circle(&mut self, pos: Vector2I, diametre: i32, fill: FillType, width: i32) {
        let center = self.utd(pos);
        let radius = self.utd_size(diametre as f64 / 2.0);

        if fill == FillType::NoFill {
            self.set_current_line_width(width, None);
            let w = self.pen_width_px();
            let mut ring = self.circle_device_path(center, radius);

            if let Some(&first) = ring.first() {
                ring.push(first);
            }

            self.stroke_path_device(&ring, w);
        } else {
            self.fill_circle_device(center, radius);
        }
    }

    /// `PNG_PLOTTER::PenTo` (`PNG_plotter.cpp:363`).
    fn pen_to(&mut self, pos: Vector2I, plume: u8) {
        let p = self.utd(pos);

        match plume {
            b'U' => {
                self.flush_pen();
                self.pen_path.push(p);
                self.st.pen_state = b'U';
            }
            b'D' => {
                if self.st.pen_state == b'Z' {
                    self.flush_pen();
                }

                self.pen_path.push(p);
                self.st.pen_state = b'D';
            }
            _ => {
                if self.st.pen_state != b'Z' {
                    self.flush_pen();
                    self.st.pen_state = b'Z';
                    self.st.pen_lastpos = Vector2I::new(-1, -1);
                }
            }
        }
    }

    /// `PNG_PLOTTER::PlotPoly` (`PNG_plotter.cpp:401`).
    fn plot_poly(
        &mut self,
        corner_list: &[Vector2I],
        fill: FillType,
        width: i32,
        _data: Option<&PlotData>,
    ) {
        if corner_list.len() < 2 || self.pixels.is_empty() {
            return;
        }

        let path: Vec<Vector2D> = corner_list.iter().map(|&p| self.utd(p)).collect();

        if fill != FillType::NoFill {
            self.fill_path_device(&path);

            // Cairo fills with the current line width stroking the outline
            // only when width > 0 in the calling conventions; PNG_PLOTTER
            // does a plain fill (cairo_fill), so do the same.
        } else {
            self.set_current_line_width(width, None);
            let w = self.pen_width_px();
            self.stroke_path_device(&path, w);
        }
    }

    /// `PNG_PLOTTER::FlashPadCircle` (`PNG_plotter.cpp:511`).
    fn flash_pad_circle(&mut self, pad_pos: Vector2I, diameter: i32, _data: Option<&PlotData>) {
        self.circle(pad_pos, diameter, FillType::FilledShape, 0);
    }

    /// `PNG_PLOTTER::FlashPadOval` (`PNG_plotter.cpp:517`).
    fn flash_pad_oval(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let width = size.x.min(size.y);
        let len = size.x.max(size.y) - width;

        if len == 0 {
            self.flash_pad_circle(pad_pos, width, data);
            return;
        }

        let mut delta = if size.x > size.y {
            Vector2I::new(len / 2, 0)
        } else {
            Vector2I::new(0, len / 2)
        };

        rotate_point(&mut delta, pad_orient);

        let start = pad_pos - delta;
        let end = pad_pos + delta;

        // ThickSegment with an explicit width (filled stadium).
        let a = self.utd(start);
        let b = self.utd(end);
        let w = self.utd_size(width as f64);
        self.stroke_segment_device(a, b, w);
    }

    /// `PNG_PLOTTER::FlashPadRect` (`PNG_plotter.cpp:552`).
    fn flash_pad_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let dx = size.x / 2;
        let dy = size.y / 2;

        let mut corners = [
            Vector2I::new(-dx, -dy),
            Vector2I::new(-dx, dy),
            Vector2I::new(dx, dy),
            Vector2I::new(dx, -dy),
        ];

        for corner in corners.iter_mut() {
            rotate_point(corner, pad_orient);
            *corner += pad_pos;
        }

        self.plot_poly(&corners, FillType::FilledShape, 0, data);
    }

    /// `PNG_PLOTTER::FlashPadRoundRect` (`PNG_plotter.cpp:575`).
    fn flash_pad_round_rect(
        &mut self,
        pad_pos: Vector2I,
        size: Vector2I,
        corner_radius: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let mut outline = ShapePolySet::new();
        crate::convert_shapes::transform_round_chamfered_rect_to_polygon(
            &mut outline,
            pad_pos,
            size,
            orient,
            corner_radius,
            0.0,
            0,
            0,
            self.get_plotter_arc_high_def(),
            crate::convert_shapes::ErrorLoc::Inside,
        );

        if outline.outline_count() > 0 {
            let poly = outline.outline(0);
            let corners: Vec<Vector2I> = (0..poly.point_count()).map(|i| poly.cpoint(i)).collect();
            self.plot_poly(&corners, FillType::FilledShape, 0, data);
        }
    }

    /// `PNG_PLOTTER::FlashPadCustom` (`PNG_plotter.cpp:595`).
    fn flash_pad_custom(
        &mut self,
        _pad_pos: Vector2I,
        _size: Vector2I,
        _pad_orient: EdaAngle,
        polygons: &ShapePolySet,
        data: Option<&PlotData>,
    ) {
        for i in 0..polygons.outline_count() {
            let outline = polygons.outline(i);
            let corners: Vec<Vector2I> =
                (0..outline.point_count()).map(|j| outline.cpoint(j)).collect();

            if corners.len() >= 2 {
                self.plot_poly(&corners, FillType::FilledShape, 0, data);
            }
        }
    }

    /// `PNG_PLOTTER::FlashPadTrapez` (`PNG_plotter.cpp:614`).
    fn flash_pad_trapez(
        &mut self,
        pad_pos: Vector2I,
        corners: &[Vector2I; 4],
        pad_orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let mut pts = *corners;

        for corner in pts.iter_mut() {
            rotate_point(corner, pad_orient);
            *corner += pad_pos;
        }

        self.plot_poly(&pts, FillType::FilledShape, 0, data);
    }

    /// `PNG_PLOTTER::FlashRegularPolygon` (`PNG_plotter.cpp:631`).
    fn flash_regular_polygon(
        &mut self,
        shape_pos: Vector2I,
        diameter: i32,
        corner_count: i32,
        orient: EdaAngle,
        data: Option<&PlotData>,
    ) {
        let radius = diameter as f64 / 2.0;
        let delta = EdaAngle::from_degrees(360.0 / corner_count as f64);
        let mut corners = Vec::with_capacity(corner_count.max(0) as usize);

        for i in 0..corner_count {
            let angle = orient + delta * i as f64;
            let corner = Vector2I::new(
                (radius * angle.cos()) as i32,
                (radius * angle.sin()) as i32,
            ) + shape_pos;
            corners.push(corner);
        }

        self.plot_poly(&corners, FillType::FilledShape, 0, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_dims(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png[12..16], b"IHDR");
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        (w, h)
    }

    #[test]
    fn produces_valid_png_with_content() {
        let mut p = PngPlotter::new();
        p.set_pixel_size(100, 80);
        p.set_resolution(300);
        p.set_color_mode(true);
        p.set_viewport(Vector2I::new(0, 0), 1.0, 1.0, false);
        // 1 IU per decimil, dpi 300 → iu/device = 10000/300; draw a rect
        // covering most of the canvas in IU space.
        assert!(p.start_plot("1"));
        p.set_color(Color4D::new(1.0, 0.0, 0.0, 1.0));
        let scale = 10000.0 / 300.0;
        let to_iu = |px: f64| (px * scale) as i32;
        p.rect(
            Vector2I::new(to_iu(10.0), to_iu(10.0)),
            Vector2I::new(to_iu(90.0), to_iu(70.0)),
            FillType::FilledShape,
            0,
            0,
        );
        assert!(p.end_plot());

        let png = p.output().to_vec();
        assert_eq!(decode_dims(&png), (100, 80));

        // The pixel at (50, 40) must be red.
        let idx = (40 * 100 + 50) * 4;
        assert_eq!(p.pixels[idx], 255);
        assert_eq!(p.pixels[idx + 1], 0);
        assert_eq!(p.pixels[idx + 3], 255);
        // A corner pixel stays transparent.
        assert_eq!(p.pixels[3], 0);
    }

    #[test]
    fn start_plot_rejects_bad_dimensions() {
        let mut p = PngPlotter::new();
        p.set_pixel_size(0, 100);
        assert!(!p.start_plot("1"));
        p.set_pixel_size(40000, 100);
        assert!(!p.start_plot("1"));
    }

    #[test]
    fn stroke_and_circle_render() {
        let mut p = PngPlotter::new();
        p.set_pixel_size(64, 64);
        p.set_resolution(300);
        p.set_color_mode(true);
        p.set_viewport(Vector2I::new(0, 0), 1.0, 1.0, false);
        assert!(p.start_plot("1"));
        p.set_color(Color4D::BLACK);
        let scale = 10000.0 / 300.0;
        let to_iu = |px: f64| (px * scale) as i32;
        p.set_current_line_width(to_iu(4.0), None);
        p.move_to(Vector2I::new(to_iu(8.0), to_iu(32.0)));
        p.finish_to(Vector2I::new(to_iu(56.0), to_iu(32.0)));
        p.circle(
            Vector2I::new(to_iu(32.0), to_iu(32.0)),
            to_iu(40.0),
            FillType::NoFill,
            to_iu(2.0),
        );
        assert!(p.end_plot());

        // Midpoint of the stroked line is black/opaque.
        let idx = (32 * 64 + 32) * 4;
        assert_eq!(p.pixels[idx + 3], 255);
        let total: u64 = p.pixels.iter().map(|&v| v as u64).sum();
        assert!(total > 0);
    }
}
