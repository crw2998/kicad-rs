//! Shared test fixtures: a fake rectangle item, a recording painter and a
//! frame-render helper mimicking `EDA_DRAW_PANEL_GAL::DoRePaint`
//! (`common/draw_panel_gal.cpp:250-408`, Cairo branch).
//!
//! Compiled into every integration-test binary; not all of them use every
//! helper.
#![allow(dead_code)]

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use kicad_gal::{Gal, GalDisplayOptions, RasterGal, RenderTarget};
use kicad_math::{Box2I, Vector2D, Vector2I};
use kicad_settings::color4d::Color4d;
use kicad_view::painter::{Painter, RenderSettings};
use kicad_view::view::View;
use kicad_view::view_item::{LOD_SHOW, ViewItem};

/// A fake item: an axis-aligned filled rectangle on a set of layers.
pub struct RectItem {
    pub id: usize,
    pub bbox: Cell<Box2I>,
    pub layers: RefCell<Vec<i32>>,
    pub lod: Cell<f64>,
    pub color: Cell<Color4d>,
    pub forced_transparency: Cell<f64>,
}

impl RectItem {
    pub fn new(id: usize, bbox: Box2I, layers: &[i32]) -> Rc<RectItem> {
        Rc::new(RectItem {
            id,
            bbox: Cell::new(bbox),
            layers: RefCell::new(layers.to_vec()),
            lod: Cell::new(LOD_SHOW),
            color: Cell::new(Color4d::new(1.0, 1.0, 1.0, 1.0)),
            forced_transparency: Cell::new(0.0),
        })
    }
}

impl ViewItem for RectItem {
    fn view_bbox(&self) -> Box2I {
        self.bbox.get()
    }

    fn view_get_layers(&self) -> Vec<i32> {
        self.layers.borrow().clone()
    }

    fn view_get_lod(&self, _layer: i32, _view: &View) -> f64 {
        self.lod.get()
    }

    fn forced_transparency(&self) -> f64 {
        self.forced_transparency.get()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Convenience `Box2I` constructor.
pub fn rect(x: i32, y: i32, w: i32, h: i32) -> Box2I {
    Box2I::from_pos_size(Vector2I::new(x, y), Vector2I::new(w, h))
}

/// A painter that records every `Draw` call and (optionally) fills the
/// item's rectangle into the GAL.
pub struct RecordingPainter {
    pub settings: RenderSettings,
    pub log: Vec<(usize, i32)>,
    pub paint_pixels: bool,
}

impl RecordingPainter {
    pub fn new(paint_pixels: bool) -> Self {
        RecordingPainter {
            settings: RenderSettings::new(),
            log: Vec::new(),
            paint_pixels,
        }
    }
}

impl Painter for RecordingPainter {
    fn get_settings(&self) -> &RenderSettings {
        &self.settings
    }

    fn get_settings_mut(&mut self) -> &mut RenderSettings {
        &mut self.settings
    }

    fn get_color(&self, _item: Option<&dyn ViewItem>, _layer: i32) -> Color4d {
        Color4d::new(1.0, 1.0, 1.0, 1.0)
    }

    fn draw(&mut self, item: &dyn ViewItem, layer: i32, gal: &mut dyn Gal) -> bool {
        let Some(rect_item) = item.as_any().downcast_ref::<RectItem>() else {
            return false; // let the view fall back to ViewItem::view_draw
        };

        self.log.push((rect_item.id, layer));

        if self.paint_pixels {
            gal.set_is_fill(true);
            gal.set_is_stroke(false);
            gal.set_fill_color(rect_item.color.get());

            let b = rect_item.bbox.get();
            gal.draw_rectangle(
                Vector2D::new(f64::from(b.get_x()), f64::from(b.get_y())),
                Vector2D::new(f64::from(b.get_right()), f64::from(b.get_bottom())),
            );
        }

        true
    }
}

pub type SharedRecordingPainter = Rc<RefCell<RecordingPainter>>;
pub type SharedRasterGal = Rc<RefCell<RasterGal>>;

/// Build a view over a `RasterGal` in "unit" mode (1 world unit == 1 pixel
/// at scale 1.0, view centered on the canvas), like kicad-gal's own tests.
pub fn make_unit_view(
    width: u32,
    height: u32,
    paint_pixels: bool,
) -> (View, SharedRasterGal, SharedRecordingPainter) {
    let mut raster = RasterGal::new(width, height, &GalDisplayOptions::default()).unwrap();
    raster.set_world_unit_length(1.0);
    raster.set_screen_dpi(1.0);
    raster.set_clear_color(Color4d::new(0.0, 0.0, 0.0, 1.0));

    let gal: SharedRasterGal = Rc::new(RefCell::new(raster));
    let painter: SharedRecordingPainter = Rc::new(RefCell::new(RecordingPainter::new(paint_pixels)));

    let mut view = View::new();
    view.set_gal(gal.clone());
    view.set_painter(painter.clone());
    view.set_scale(1.0);
    view.set_center(Vector2D::new(f64::from(width) / 2.0, f64::from(height) / 2.0));

    (view, gal, painter)
}

/// Build a view over a `RasterGal` with pcbnew units (nm internal units,
/// DPI 91) for viewport / zoom-fit math tests.
pub fn make_pcbnew_view(width: u32, height: u32) -> (View, SharedRasterGal, SharedRecordingPainter) {
    let raster = RasterGal::new(width, height, &GalDisplayOptions::default()).unwrap();
    let gal: SharedRasterGal = Rc::new(RefCell::new(raster));
    let painter: SharedRecordingPainter = Rc::new(RefCell::new(RecordingPainter::new(false)));

    let mut view = View::new();
    view.set_gal(gal.clone());
    view.set_painter(painter.clone());

    (view, gal, painter)
}

/// One frame, in the `EDA_DRAW_PANEL_GAL::DoRePaint` order for a Cairo-like
/// backend: UpdateItems → BeginDrawing → ClearScreen (when NONCACHED dirty)
/// → ClearTargets → Redraw → EndDrawing.
pub fn render_frame(view: &mut View, gal: &SharedRasterGal) {
    view.update_items();

    gal.borrow_mut().begin_drawing();

    if view.is_dirty() && view.is_target_dirty(RenderTarget::Noncached) {
        gal.borrow_mut().clear_screen();
    }

    view.clear_targets();
    view.redraw();

    gal.borrow_mut().end_drawing();
}

/// Straight RGBA readback of one pixel from the raster GAL's screen surface.
pub fn pixel(gal: &SharedRasterGal, x: u32, y: u32) -> [u8; 4] {
    let gal = gal.borrow();
    let pixmap = gal.screen_pixmap();
    let idx = ((y * pixmap.width() + x) * 4) as usize;
    let data = pixmap.data();
    [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]]
}

/// Drain the painter's draw log.
pub fn take_log(painter: &SharedRecordingPainter) -> Vec<(usize, i32)> {
    std::mem::take(&mut painter.borrow_mut().log)
}
