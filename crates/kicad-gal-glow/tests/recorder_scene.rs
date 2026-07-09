//! Headless recorder smoke — exercises the full primitive-decomposition path
//! (no GL) and checks the vertex counts a small "board" scene produces, so the
//! CPU pipeline is covered end-to-end without a GPU.

use kicad_gal::gal_display_options::GalDisplayOptions;
use kicad_gal::RenderTarget;
use kicad_gal_glow::recorder::Recorder;
use kicad_math::{EdaAngle, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;

#[test]
fn small_board_scene_vertex_counts() {
    let mut r = Recorder::new(GalDisplayOptions::default());
    r.set_target(RenderTarget::Noncached);
    r.state.stroke_color = Color4d::new(1.0, 1.0, 1.0, 1.0);
    r.state.fill_color = Color4d::new(0.2, 0.6, 0.9, 1.0);
    r.state.line_width = 2.0;

    // 3 track segments (filled -> 6 verts each)
    r.state.is_fill_enabled = true;
    r.state.is_stroke_enabled = false;
    r.draw_segment(Vector2D::new(0.0, 0.0), Vector2D::new(100.0, 0.0), 5.0);
    r.draw_segment(Vector2D::new(100.0, 0.0), Vector2D::new(100.0, 100.0), 5.0);
    r.draw_segment(Vector2D::new(100.0, 100.0), Vector2D::new(0.0, 100.0), 5.0);

    // 2 pads as filled circles (3 verts each)
    r.draw_circle(Vector2D::new(0.0, 0.0), 8.0);
    r.draw_circle(Vector2D::new(100.0, 100.0), 8.0);

    // a via hole wall (3 verts)
    r.draw_hole_wall(Vector2D::new(50.0, 50.0), 4.0, 1.0);

    let n = r.managers[1].upload_slice().len();
    // 3*6 + 2*3 + 3 = 27
    assert_eq!(n, 27);
}

#[test]
fn cached_groups_persist_across_frames() {
    let mut r = Recorder::new(GalDisplayOptions::default());
    r.set_target(RenderTarget::Cached);

    r.state.is_fill_enabled = true;
    r.state.is_stroke_enabled = false;
    let g1 = r.begin_group();
    r.draw_circle(Vector2D::new(0.0, 0.0), 1.0);
    r.end_group();
    let g2 = r.begin_group();
    r.draw_rectangle(Vector2D::new(0.0, 0.0), Vector2D::new(1.0, 1.0));
    r.end_group();

    let id1 = r.group_item(g1).unwrap();
    let id2 = r.group_item(g2).unwrap();
    assert_eq!(r.managers[0].item_range(id1).unwrap().size, 3); // circle
    assert_eq!(r.managers[0].item_range(id2).unwrap().size, 6); // rect (2 tris)

    // deleting g1 frees its range; g2 survives
    r.delete_group(g1);
    assert!(r.group_item(g1).is_none());
    assert_eq!(r.managers[0].item_range(id2).unwrap().size, 6);
}

#[test]
fn bitmap_text_netname_records_font_quads() {
    let mut r = Recorder::new(GalDisplayOptions::default());
    r.set_target(RenderTarget::Overlay);
    r.state.attributes.size = Vector2I::new(500_000, 500_000);
    r.state.stroke_color = Color4d::new(1.0, 1.0, 1.0, 1.0);
    r.bitmap_text("GND", Vector2I::new(1000, 2000), EdaAngle::from_radians(0.0));
    // 3 glyphs * 6 verts
    assert_eq!(r.managers[2].upload_slice().len(), 18);
    // every emitted vertex is a FONT-mode vertex
    for v in r.managers[2].upload_slice() {
        assert_eq!(v.shader[0], kicad_gal_glow::vertex::shader_mode::FONT);
    }
}
