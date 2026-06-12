//! PNG rendering for gerber files and diffs.
//!
//! Ports `gerbview/gerber_to_png.cpp` (`CalculatePlotterViewport`,
//! `RenderGerberToPng`, `RenderItem`) and the `RenderDiffToPng` half of
//! `gerbview/gerber_diff.cpp`.

use kicad_math::box2::Box2I;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::vector2d::Vector2I;
use kicad_plot::png_plotter::PngPlotter;
use kicad_plot::types::{Color4D, FillType};
use kicad_plot::Plotter;

use super::geometry::{calculate_gerber_bounding_box, item_polygon, GerberDiffResult};
use super::image::{is_excellon_file, GerberFileImage, GERB_IU_PER_MM, GERB_IU_PER_MILS};

/// `MIN_PIXEL_SIZE` (`gerber_to_png.h`).
pub const MIN_PIXEL_SIZE: i32 = 10;

/// `GERBER_PLOTTER_VIEWPORT`.
pub struct GerberPlotterViewport {
    pub width: i32,
    pub height: i32,
    pub plot_scale: f64,
    pub iu_per_decimil: f64,
    pub offset: Vector2I,
}

/// `GERBER_RENDER_OPTIONS` (`gerber_to_png.h`).
pub struct GerberRenderOptions {
    pub dpi: i32,
    pub width: i32,
    pub height: i32,
    pub antialias: bool,
    pub foreground_color: Color4D,
    pub background_color: Color4D,
    pub origin_x_mm: f64,
    pub origin_y_mm: f64,
    pub window_width_mm: f64,
    pub window_height_mm: f64,
}

impl Default for GerberRenderOptions {
    fn default() -> Self {
        GerberRenderOptions {
            dpi: 300,
            width: 0,
            height: 0,
            antialias: true,
            foreground_color: Color4D::new(0.0, 0.0, 0.0, 1.0),
            // Transparent white.
            background_color: Color4D::new(1.0, 1.0, 1.0, 0.0),
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            window_width_mm: 0.0,
            window_height_mm: 0.0,
        }
    }
}

impl GerberRenderOptions {
    pub fn has_viewport_override(&self) -> bool {
        self.window_width_mm > 0.0 && self.window_height_mm > 0.0
    }
}

/// `LoadGerberOrExcellon` (`gerber_to_png.cpp:68`).
pub fn load_gerber_or_excellon(path: &str) -> Result<GerberFileImage, String> {
    if !std::path::Path::new(path).is_file() {
        return Err(format!(
            "Failed to load {} file: {}",
            if is_excellon_file(path) { "Excellon" } else { "Gerber" },
            path
        ));
    }
    if is_excellon_file(path) {
        GerberFileImage::load_excellon_file(path)
            .map_err(|_| format!("Failed to load Excellon file: {path}"))
    } else {
        GerberFileImage::load_gerber_file(path)
            .map_err(|_| format!("Failed to load Gerber file: {path}"))
    }
}

/// `CalculatePlotterViewport` (`gerber_to_png.cpp:203`).
pub fn calculate_plotter_viewport(
    bbox: &Box2I,
    dpi: i32,
    width: i32,
    height: i32,
) -> GerberPlotterViewport {
    let mut vp_width = width;
    let mut vp_height = height;

    let bb_w = bbox.get_width() as f64;
    let bb_h = bbox.get_height() as f64;

    if vp_width == 0 && vp_height == 0 {
        let iu_per_inch = GERB_IU_PER_MM * 25.4;
        let width_inches = bb_w / iu_per_inch;
        let height_inches = bb_h / iu_per_inch;

        vp_width = (width_inches * dpi as f64).ceil() as i32;
        vp_height = (height_inches * dpi as f64).ceil() as i32;

        vp_width = vp_width.max(MIN_PIXEL_SIZE);
        vp_height = vp_height.max(MIN_PIXEL_SIZE);
    } else if vp_width == 0 {
        let aspect = bb_w / bb_h;
        vp_width = (vp_height as f64 * aspect) as i32;
    } else if vp_height == 0 {
        let aspect = bb_h / bb_w;
        vp_height = (vp_width as f64 * aspect) as i32;
    }

    let iu_per_decimil = GERB_IU_PER_MILS / 10.0;

    let scale_x = vp_width as f64 * iu_per_decimil * 10000.0 / (bb_w * dpi as f64);
    let scale_y = vp_height as f64 * iu_per_decimil * 10000.0 / (bb_h * dpi as f64);

    GerberPlotterViewport {
        width: vp_width,
        height: vp_height,
        plot_scale: scale_x.min(scale_y),
        iu_per_decimil,
        offset: bbox.get_origin(),
    }
}

/// `RenderItem` (`gerber_to_png.cpp:114`).
fn render_item(
    item: &super::image::GerberDrawItem,
    image: &GerberFileImage,
    plotter: &mut PngPlotter,
    color: Color4D,
) {
    let (item_poly, needs_flash_offset) = item_polygon(item, image);

    if item_poly.outline_count() == 0 {
        return;
    }

    let offset = if needs_flash_offset { item.start } else { Vector2I::new(0, 0) };

    plotter.set_color(color);

    for i in 0..item_poly.outline_count() {
        let outline = item_poly.outline(i);
        let mut pts: Vec<Vector2I> = Vec::with_capacity(outline.point_count() as usize);
        for j in 0..outline.point_count() {
            pts.push(item.ab_position(image, outline.cpoint(j) + offset));
        }
        if pts.len() >= 3 {
            plotter.plot_poly(&pts, FillType::FilledShape, 0, None);
        }
    }
}

/// `RenderGerberToPng` (`gerber_to_png.cpp:246`).  Returns the PNG bytes.
pub fn render_gerber_to_png(
    input_path: &str,
    options: &GerberRenderOptions,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let image = load_gerber_or_excellon(input_path)?;
    let messages = image.messages.clone();

    if image.items_count() == 0 {
        return Err("Gerber file contains no draw items".into());
    }

    let bbox = if options.has_viewport_override() {
        // Gerber-native coordinates: Y negated, window flipped vertically.
        let iu_per_mm = GERB_IU_PER_MM;
        let ox = (options.origin_x_mm * iu_per_mm).round() as i32;
        let oy = (-(options.origin_y_mm + options.window_height_mm) * iu_per_mm).round() as i32;
        let w = (options.window_width_mm * iu_per_mm).round() as i64;
        let h = (options.window_height_mm * iu_per_mm).round() as i64;
        Box2I::new(Vector2I::new(ox, oy), kicad_math::vector2d::Vector2L::new(w, h))
    } else {
        calculate_gerber_bounding_box(&image)
    };

    if bbox.get_width() == 0 || bbox.get_height() == 0 {
        return Err("Gerber file has zero-size bounding box".into());
    }

    let mut req_width = options.width;
    let mut req_height = options.height;
    if options.has_viewport_override() && req_width == 0 && req_height == 0 {
        req_width = (options.window_width_mm / 25.4 * options.dpi as f64).ceil() as i32;
        req_height = (options.window_height_mm / 25.4 * options.dpi as f64).ceil() as i32;
    }

    let vp = calculate_plotter_viewport(&bbox, options.dpi, req_width, req_height);

    let mut plotter = PngPlotter::new();
    plotter.set_color_mode(true);
    plotter.set_pixel_size(vp.width, vp.height);
    plotter.set_resolution(options.dpi);
    plotter.set_antialias(options.antialias);
    plotter.set_background_color(options.background_color);
    plotter.set_viewport(vp.offset, vp.iu_per_decimil, vp.plot_scale, false);
    plotter.open_file("");
    if !plotter.start_plot("") {
        return Err("Failed to start PNG plotter".into());
    }

    // NOTE(kicad parity): negative (clear) items are drawn with the
    // background colour; on transparent exports the C++ switches the cairo
    // compositing operator to CLEAR — our rasterizer paints the background
    // colour instead (only differs for negative items over transparency).
    for item in &image.items {
        if item.layer_negative {
            render_item(item, &image, &mut plotter, options.background_color);
        } else {
            render_item(item, &image, &mut plotter, options.foreground_color);
        }
    }

    plotter.end_plot();
    Ok((plotter.into_output(), messages))
}

/// `DIFF_RENDER_OPTIONS` (`gerber_diff.h:130`).
pub struct DiffRenderOptions {
    pub dpi: i32,
    pub width: i32,
    pub height: i32,
    pub antialias: bool,
    pub color_overlap: Color4D,
    pub color_additions: Color4D,
    pub color_removals: Color4D,
    pub color_background: Color4D,
}

impl Default for DiffRenderOptions {
    fn default() -> Self {
        DiffRenderOptions {
            dpi: 300,
            width: 0,
            height: 0,
            antialias: true,
            color_overlap: Color4D::new(0.5, 0.5, 0.5, 1.0),
            color_additions: Color4D::new(0.0, 1.0, 0.0, 1.0),
            color_removals: Color4D::new(1.0, 0.0, 0.0, 1.0),
            color_background: Color4D::new(1.0, 1.0, 1.0, 1.0),
        }
    }
}

/// `RenderPolySet` (`gerber_diff.cpp:193`).
fn render_poly_set(plotter: &mut PngPlotter, poly: &ShapePolySet, color: Color4D) {
    plotter.set_color(color);
    for i in 0..poly.outline_count() {
        let pts = poly.outline(i).cpoints().to_vec();
        if pts.len() >= 3 {
            plotter.plot_poly(&pts, FillType::FilledShape, 0, None);
        }
    }
}

/// `RenderDiffToPng` (`gerber_diff.cpp:209`).  Returns the PNG bytes.
pub fn render_diff_to_png(
    result: &GerberDiffResult,
    options: &DiffRenderOptions,
) -> Result<Vec<u8>, String> {
    let mut bbox = Box2I::new(Vector2I::new(0, 0), kicad_math::vector2d::Vector2L::new(0, 0));
    let mut first = true;

    for poly in [&result.overlap, &result.additions, &result.removals] {
        if poly.outline_count() > 0 {
            let pb = poly.bbox(0);
            if first {
                bbox = pb;
                first = false;
            } else {
                bbox.merge(&pb);
            }
        }
    }

    if first || bbox.get_width() == 0 || bbox.get_height() == 0 {
        return Err("empty diff bounding box".into());
    }

    let vp = calculate_plotter_viewport(&bbox, options.dpi, options.width, options.height);

    let mut plotter = PngPlotter::new();
    plotter.set_color_mode(true);
    plotter.set_pixel_size(vp.width, vp.height);
    plotter.set_resolution(options.dpi);
    plotter.set_antialias(options.antialias);
    plotter.set_background_color(options.color_background);
    plotter.set_viewport(vp.offset, vp.iu_per_decimil, vp.plot_scale, false);
    plotter.open_file("");
    if !plotter.start_plot("") {
        return Err("Failed to start PNG plotter".into());
    }

    render_poly_set(&mut plotter, &result.overlap, options.color_overlap);
    render_poly_set(&mut plotter, &result.additions, options.color_additions);
    render_poly_set(&mut plotter, &result.removals, options.color_removals);

    plotter.end_plot();
    Ok(plotter.into_output())
}

/// Parse a `#RRGGBB` / `#RRGGBBAA` hex colour (wx `COLOR4D( wxString )`).
pub fn parse_hex_color(s: &str) -> Option<Color4D> {
    let hex = s.strip_prefix('#')?;
    let parse2 = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    match hex.len() {
        6 => Some(Color4D::new(
            parse2(0)? as f64 / 255.0,
            parse2(2)? as f64 / 255.0,
            parse2(4)? as f64 / 255.0,
            1.0,
        )),
        8 => Some(Color4D::new(
            parse2(0)? as f64 / 255.0,
            parse2(2)? as f64 / 255.0,
            parse2(4)? as f64 / 255.0,
            parse2(6)? as f64 / 255.0,
        )),
        _ => None,
    }
}

/// Allow `kiround` linkage parity with the C++ rounding in this module.
#[allow(dead_code)]
fn _round(v: f64) -> i32 {
    kiround(v)
}
