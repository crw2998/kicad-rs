//! Diagnostic dump (ignored by default): render primitive shapes through the
//! RasterGal exactly as the painter would, for comparison against a pycairo
//! replica of the Cairo GAL pipeline (harness/gui-parity/tmp/micro).
use std::path::Path;

use kicad_gal::{Gal, GalDisplayOptions, RasterGal};
use kicad_math::{EdaAngle, Vector2D};
use kicad_settings::color4d::Color4d;

fn new_gal() -> RasterGal {
    let mut g = RasterGal::new(64, 64, &GalDisplayOptions::default()).unwrap();
    if let Some(off) = std::env::var("MICRO_OFFSET").ok().and_then(|v| v.parse::<f64>().ok()) {
        g.conventions.odd_width_center_offset = off;
    }
    // identity-ish view: world unit = 1 px
    g.set_world_unit_length(1.0);
    g.set_screen_dpi(1.0);
    g.set_zoom_factor(1.0);
    g.set_look_at_point(Vector2D::new(32.0, 32.0));
    g.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));
    g
}

fn save(g: &RasterGal, name: &str) {
    let dir = Path::new("../../harness/gui-parity/tmp/micro");
    std::fs::create_dir_all(dir).unwrap();
    g.save_png(&dir.join(name)).unwrap();
}

#[test]
fn dump_micro_shapes() {
    if std::env::var("MICRO_DUMP").is_err() {
        return;
    }

    let white = Color4d::new(1.0, 1.0, 1.0, 1.0);

    // Filled segments at various widths / offsets.
    for (i, (y, w)) in [(20.0, 4.0), (30.25, 4.0), (20.0, 5.0), (30.25, 5.0), (40.5, 3.0)]
        .iter()
        .enumerate()
    {
        let mut g = new_gal();
        g.begin_drawing();
        g.set_is_fill(true);
        g.set_is_stroke(false);
        g.set_fill_color(white);
        g.draw_segment(Vector2D::new(10.3, *y), Vector2D::new(50.7, *y + 2.0), *w);
        g.end_drawing();
        save(&g, &format!("seg{i}-ours.png"));
    }

    // Filled circles.
    for (i, (cx, cy, r)) in [(32.0, 32.0, 5.0), (32.5, 32.25, 5.2), (20.1, 40.7, 7.7)]
        .iter()
        .enumerate()
    {
        let mut g = new_gal();
        g.begin_drawing();
        g.set_is_fill(true);
        g.set_is_stroke(false);
        g.set_fill_color(white);
        g.draw_circle(Vector2D::new(*cx, *cy), *r);
        g.end_drawing();
        save(&g, &format!("circ{i}-ours.png"));
    }

    // Hairline stroked circles (clearance rings).
    for (i, (cx, cy, r)) in [(32.0, 32.0, 9.0), (32.5, 32.25, 9.4)].iter().enumerate() {
        let mut g = new_gal();
        g.begin_drawing();
        g.set_is_fill(false);
        g.set_is_stroke(true);
        g.set_stroke_color(white);
        g.set_line_width(1.0);
        g.draw_circle(Vector2D::new(*cx, *cy), *r);
        g.end_drawing();
        save(&g, &format!("ring{i}-ours.png"));
    }

    // Filled arc-segment (track arc).
    let mut g = new_gal();
    g.begin_drawing();
    g.set_is_fill(true);
    g.set_is_stroke(false);
    g.set_fill_color(white);
    g.draw_arc_segment(
        Vector2D::new(32.0, 32.0),
        15.0,
        EdaAngle::from_degrees(20.0),
        EdaAngle::from_degrees(120.0),
        4.0,
        0.005,
    );
    g.end_drawing();
    save(&g, "arc0-ours.png");
}

#[test]
fn dump_micro_polygon() {
    if std::env::var("MICRO_DUMP").is_err() {
        return;
    }

    let offset: f64 = std::env::var("MICRO_OFFSET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.5);

    let white = Color4d::new(1.0, 1.0, 1.0, 1.0);

    // Filled rectangle polygon with all vertices on pixel centers (the
    // zone-fill situation after roundp).
    let _ = offset;
    let mut g = new_gal();
    g.begin_drawing();
    g.set_is_fill(true);
    g.set_is_stroke(false);
    g.set_fill_color(white);
    let pts = [
        Vector2D::new(10.5, 10.5),
        Vector2D::new(30.5, 10.5),
        Vector2D::new(30.5, 20.5),
        Vector2D::new(10.5, 20.5),
        Vector2D::new(10.5, 10.5),
    ];
    g.draw_polygon_pointlist(&pts);
    g.end_drawing();
    save(&g, "poly0-ours.png");

    // Diagonal polygon.
    let mut g = new_gal();
    g.begin_drawing();
    g.set_is_fill(true);
    g.set_is_stroke(false);
    g.set_fill_color(white);
    let pts = [
        Vector2D::new(5.5, 5.5),
        Vector2D::new(35.5, 20.5),
        Vector2D::new(5.5, 35.5),
        Vector2D::new(5.5, 5.5),
    ];
    g.draw_polygon_pointlist(&pts);
    g.end_drawing();
    save(&g, "poly1-ours.png");
}
