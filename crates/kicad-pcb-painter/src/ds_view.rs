//! Drawing-sheet rendering on the pcbnew canvas: the `DS_PROXY_VIEW_ITEM`
//! (`common/drawing_sheet/ds_proxy_view_item.cpp`, 9.0.2 behavior) plus the
//! GAL side of `KIGFX::DS_PAINTER` (`common/drawing_sheet/ds_painter.cpp`).
//!
//! The draw-list construction (`DS_DRAW_ITEM_LIST::BuildDrawItemsList`,
//! `SyncDrawItems`, title-block text-variable resolution) lives in
//! `kicad-wks::ds_draw_item`; this module supplies the pcbnew wiring:
//!
//! - the `VIEW_ITEM` on `LAYER_DRAWINGSHEET` (`ViewBBox` = the page,
//!   `ViewDraw` builds the list per frame and paints it, incl. the
//!   flipped-view transform),
//! - `DS_PAINTER::draw(...)` per item kind (line/rect/poly/text) and
//!   `DrawBorder` (the gray page-limits rectangle) — bitmaps have no GAL
//!   blit in this workspace and none of the shipped/builtin sheets carry
//!   one (documented in COVERAGE.md),
//! - the `EDA_TEXT::GetTextBox` measurer (`common/eda_text.cpp:723-849`,
//!   9.0.2) for `maxlen`/`maxheight`-constrained texts.
//!
//! pcbnew context values (verified against 9.0.2):
//! - `PCB_EDIT_FRAME::SetPageSettings` (pcb_edit_frame.cpp:900-935) creates
//!   the proxy with the board page/title-block/properties, sheet name/path
//!   from `GetScreenDesc`/`GetFullScreenDesc` (both empty — the PCB frames
//!   never override the `EDA_DRAW_FRAME` stubs), `SetIsFirstPage( true )`,
//!   page number "1" and sheet count 1.
//! - colors: `m_colorLayer` = `LAYER_DRAWINGSHEET`,
//!   `m_pageBorderColorLayer` = `LAYER_PAGE_LIMITS` (proxy ctor defaults —
//!   only eeschema/pl_editor override them).
//! - `RENDER_SETTINGS::GetDrawingSheetLineWidth()` = 100000 IU and
//!   `GetDefaultPenWidth()` = 0 (pcbnew never calls `SetDefaultPenWidth`
//!   on the canvas settings; render_settings.cpp:44-45).
//! - `GetShowPageLimits()` reads `PCBNEW_SETTINGS::m_ShowPageLimits`
//!   (`pcb_display.show_page_borders`); the headless render snapshots it
//!   at construction time.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use kicad_eda::title_block::TitleBlock;
use kicad_eda::PageInfo;
use kicad_font::font::{wx_string_split, Font};
use kicad_font::gr_text::{
    clamp_text_pen_size_v, get_pen_size_for_bold, get_pen_size_for_normal,
};
use kicad_font::{FontMetrics, TextAttributes};
use kicad_gal::Gal;
use kicad_math::box2::box2i_safe;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::util::kiround_i32;
use kicad_math::{Box2I, ShapeLineChain, Vector2D, Vector2I};
use kicad_settings::color4d::{Color4d, UNSPECIFIED};
use kicad_view::view::View;
use kicad_view::view_item::ViewItem;
use kicad_wks::{DsDataModel, DsDrawItem, DsDrawItemList, DsDrawText, DsProject, DsTextMeasure};

use crate::gal_layers::{LAYER_DRAWINGSHEET, LAYER_PAGE_LIMITS};
use crate::text_draw::{font_draw, stroke_font};

/// `pcbIUScale.IU_PER_MILS`.
const IU_PER_MILS: f64 = 25400.0;

/// `DS_PROXY_VIEW_ITEM` for the pcbnew canvas.
pub struct DsProxyViewItem {
    /// The parsed sheet description (`DS_DATA_MODEL`; the C++ singleton).
    /// `SyncDrawItems` mutates it (expanded texts), hence the cell.
    pub model: RefCell<DsDataModel>,
    /// `m_pageInfo` (the board's page settings).
    pub page_info: PageInfo,
    /// `m_titleBlock` (the board's title block).
    pub title_block: TitleBlock,
    /// `m_properties` (board text variables; see the resolver-chain note in
    /// kicad-wks — dead when a title block is present, kept for parity).
    pub properties: BTreeMap<String, String>,
    /// `m_project` (project name + `.kicad_pro` text_variables).
    pub project: Option<DsProject>,
    /// `m_fileName` (the board file path).
    pub file_name: String,
    /// `${KICAD_VERSION}` base version (`GetBaseVersion()`); `None` = no
    /// GUI Pgm (reference stays unexpanded).
    pub kicad_version: Option<String>,
    /// `PCB_RENDER_SETTINGS::GetShowPageLimits()` snapshot.
    pub show_page_limits: bool,
}

impl DsProxyViewItem {
    /// The `PCB_EDIT_FRAME::SetPageSettings` construction for a loaded
    /// board (see module docs for the constant context values).
    #[allow(clippy::too_many_arguments)] // mirrors the C++ proxy/frame context bundle
    pub fn new(
        model: DsDataModel,
        page_info: PageInfo,
        title_block: TitleBlock,
        properties: BTreeMap<String, String>,
        project: Option<DsProject>,
        file_name: String,
        kicad_version: Option<String>,
        show_page_limits: bool,
    ) -> Rc<DsProxyViewItem> {
        Rc::new(DsProxyViewItem {
            model: RefCell::new(model),
            page_info,
            title_block,
            properties,
            project,
            file_name,
            kicad_version,
            show_page_limits,
        })
    }

    /// `DS_PROXY_VIEW_ITEM::buildDrawList` (ds_proxy_view_item.cpp:80-105).
    fn build_draw_list(&self, view: &View) -> DsDrawItemList {
        let painter_rc = view.painter_rc();
        let painter = painter_rc.borrow();
        let settings = painter.get_settings();

        let mut list = DsDrawItemList::new(IU_PER_MILS);
        // SetDefaultPenSize( (int) settings->GetDrawingSheetLineWidth() )
        list.default_pen_size = settings.get_drawing_sheet_line_width() as i32;
        // pcbnew: SetIsFirstPage( true ), page "1", count 1 (BASE_SCREEN).
        list.is_first_page = true;
        list.page_number = "1".to_owned();
        list.sheet_count = 1;
        list.file_name = self.file_name.clone();
        list.sheet_name = String::new(); // GetScreenDesc()
        list.sheet_path = String::new(); // GetFullScreenDesc()
        list.sheet_layer = settings.layer_name.clone();
        list.title_block = Some(self.title_block.clone());
        list.properties = Some(self.properties.clone());
        list.project = self.project.clone();
        list.kicad_version = self.kicad_version.clone();
        drop(painter);

        let measurer = |req: &DsTextMeasure<'_>| ds_text_box_size(req);
        list.build_draw_items_list(&mut self.model.borrow_mut(), &self.page_info, Some(&measurer));
        list
    }
}

impl ViewItem for DsProxyViewItem {
    /// `DS_PROXY_VIEW_ITEM::ViewBBox()` (ds_proxy_view_item.cpp:61-77).
    fn view_bbox(&self) -> Box2I {
        let mut bbox = Box2I::default();
        bbox.set_origin(Vector2I::new(0, 0));
        bbox.set_end(Vector2I::new(
            kiround_i32(self.page_info.get_width_mils() * IU_PER_MILS),
            kiround_i32(self.page_info.get_height_mils() * IU_PER_MILS),
        ));
        bbox
    }

    fn view_get_layers(&self) -> Vec<i32> {
        vec![LAYER_DRAWINGSHEET]
    }

    /// `DS_PROXY_VIEW_ITEM::ViewDraw` (ds_proxy_view_item.cpp:108-156).
    fn view_draw(&self, _layer: i32, view: &View) {
        let draw_list = self.build_draw_list(view);

        // Color context from the PCB render settings.
        let painter_rc = view.painter_rc();
        let painter = painter_rc.borrow();
        let settings = painter.get_settings();
        let color_map = &settings.layer_colors;
        let normal_color = color_map.get(&LAYER_DRAWINGSHEET).copied().unwrap_or(UNSPECIFIED);
        let page_border_color = color_map.get(&LAYER_PAGE_LIMITS).copied().unwrap_or(UNSPECIFIED);
        let default_pen_width = settings.get_default_pen_width();
        drop(painter);

        let mut viewport = box2i_safe(&view.get_viewport());

        let gal_rc = view.gal_rc();
        let mut gal = gal_rc.borrow_mut();
        let gal: &mut dyn Gal = &mut *gal;

        // Draw the title block normally even if the view is flipped.
        let flipped = gal.is_flipped_x();

        if flipped {
            let page_width = kiround_i32(self.page_info.get_width_mils() * IU_PER_MILS);

            gal.save();
            gal.translate(Vector2D::new(f64::from(page_width), 0.0));
            gal.scale(Vector2D::new(-1.0, 1.0));

            let right = i64::from(page_width) - i64::from(viewport.get_left());
            let left = right - viewport.get_width();
            viewport.set_origin(Vector2I::new(left as i32, viewport.get_top()));
        }

        for item in &draw_list.items {
            if viewport.intersects(&item.approx_bbox()) {
                draw_item(gal, item, normal_color, default_pen_width);
            }
        }

        // Draw gray line that outlines the sheet size.
        if self.show_page_limits {
            draw_border(gal, &self.page_info, page_border_color, default_pen_width);
        }

        if flipped {
            gal.restore();
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// `KIGFX::DS_PAINTER::Draw` + the per-type `draw(...)` overloads
/// (ds_painter.cpp:233-354).
fn draw_item(gal: &mut dyn Gal, item: &DsDrawItem, normal_color: Color4d, default_pen: i32) {
    match item {
        DsDrawItem::Line(line) => {
            gal.set_is_stroke(true);
            gal.set_is_fill(false);
            gal.set_stroke_color(normal_color);
            gal.set_line_width(line.pen_width.max(default_pen) as f32);
            gal.draw_line(to_v2d(line.start), to_v2d(line.end));
        }
        DsDrawItem::Rect(rect) => {
            gal.set_is_stroke(true);
            gal.set_is_fill(false);
            gal.set_stroke_color(normal_color);
            gal.set_line_width(rect.pen_width.max(default_pen) as f32);
            gal.draw_rectangle(to_v2d(rect.start), to_v2d(rect.end));
        }
        DsDrawItem::PolyPolygons(poly) => {
            gal.set_fill_color(normal_color);
            gal.set_is_fill(true);
            gal.set_is_stroke(false);

            for outline in &poly.outlines {
                let chain = ShapeLineChain::from_points(outline, true);
                gal.draw_polygon_chain(&chain);
            }
        }
        DsDrawItem::Text(text) => draw_text(gal, text, normal_color, default_pen),
        // DS_DRAW_ITEM_BITMAP: no GAL bitmap blit in this workspace; no
        // builtin or corpus sheet contains one (see COVERAGE.md).
        DsDrawItem::Bitmap(_) => {}
    }
}

/// `DS_PAINTER::draw( const DS_DRAW_ITEM_TEXT*, int )`
/// (ds_painter.cpp:291-312). Only the stroke font exists in this
/// workspace; named `(font (face ...))` faces fall back to it, exactly
/// like a KiCad host without that font installed.
fn draw_text(gal: &mut dyn Gal, text: &DsDrawText, normal_color: Color4d, default_pen: i32) {
    // DS_RENDER_SETTINGS::GetColor: the text's own color wins.
    let color = if text.text_color != UNSPECIFIED {
        text.text_color
    } else {
        normal_color
    };

    gal.set_stroke_color(color);
    gal.set_fill_color(color);

    let attrs = TextAttributes {
        size: text.size,
        angle: EdaAngle::from_degrees(text.angle_degrees),
        halign: text.hjustify,
        valign: text.vjustify,
        italic: text.italic,
        bold: text.bold,
        multiline: text.multiline,
        // attrs.m_StrokeWidth = std::max( GetEffectiveTextPenWidth(),
        //                                 GetDefaultPenWidth() )
        stroke_width: effective_text_pen_width(text.pen_width, text.size, text.bold, 0)
            .max(default_pen),
        ..TextAttributes::default()
    };

    // GetShownText( true ): EDA_TEXT caches UnescapeString( m_text ).
    let shown = kicad_pcb_plot::text_resolver::unescape_string(&text.text);

    font_draw(
        gal,
        stroke_font(),
        &shown,
        text.pos,
        &attrs,
        FontMetrics::default_metrics(),
    );
}

/// `DS_PAINTER::DrawBorder( const PAGE_INFO*, int )`
/// (ds_painter.cpp:387-400): the gray page-limits rectangle.
pub fn draw_border(
    gal: &mut dyn Gal,
    page_info: &PageInfo,
    border_color: Color4d,
    default_pen: i32,
) {
    let origin = Vector2D::new(0.0, 0.0);
    let end = Vector2D::new(
        page_info.get_width_mils() * IU_PER_MILS,
        page_info.get_height_mils() * IU_PER_MILS,
    );

    gal.set_is_stroke(true);
    gal.set_stroke_color(border_color);
    gal.set_is_fill(false);
    gal.set_line_width(default_pen as f32);
    gal.draw_rectangle(origin, end);
}

/// `EDA_TEXT::GetEffectiveTextPenWidth( int )` (common/eda_text.cpp, 9.0.2)
/// for a DS draw text (`m_StrokeWidth` = the sync'ed pen width).
fn effective_text_pen_width(stroke_width: i32, size: Vector2I, bold: bool, default_pen: i32) -> i32 {
    let mut pen_width = stroke_width;

    if pen_width <= 1 {
        pen_width = default_pen;

        if bold {
            pen_width = get_pen_size_for_bold(size.x);
        } else if pen_width <= 1 {
            pen_width = get_pen_size_for_normal(size.x);
        }
    }

    // Clip pen size for small texts:
    clamp_text_pen_size_v(pen_width, size, false)
}

/// The `SetConstrainedTextSize` measurer: the size part of
/// `EDA_TEXT::GetTextBox( -1 )` (common/eda_text.cpp:723-795, 9.0.2) for
/// the micron-scaled dummy `DS_DRAW_ITEM_TEXT` (multiline allowed,
/// thickness 0 → auto pen). Returns `(GetWidth(), GetHeight())`.
pub fn ds_text_box_size(req: &DsTextMeasure<'_>) -> Vector2I {
    let font = stroke_font();
    let metrics = FontMetrics::default_metrics();

    // GetShownText( true ) on the dummy.
    let shown = kicad_pcb_plot::text_resolver::unescape_string(req.text);
    let thickness = effective_text_pen_width(0, req.size_micron, req.bold, 0);

    // IsMultilineAllowed() is true on the dummy.
    let strings = wx_string_split(&shown, '\n');
    let first = if strings.is_empty() {
        shown.clone()
    } else {
        strings[0].clone()
    };

    let mut extents = font.string_boundary_limits(
        &first,
        req.size_micron,
        thickness,
        req.bold,
        req.italic,
        metrics,
    );

    let mut textsize = extents;

    // if( font->IsStroke() ) textsize.y += fudgeFactor;
    textsize.y += kiround_i32(f64::from(extents.y) * 0.17);

    let overbar_offset = if first.contains("~{") { extents.y / 6 } else { 0 };

    if strings.len() > 1 {
        for s in strings.iter().skip(1) {
            extents = font.string_boundary_limits(
                s,
                req.size_micron,
                thickness,
                req.bold,
                req.italic,
                metrics,
            );
            textsize.x = textsize.x.max(extents.x);
        }

        textsize.y += kiround_i32(
            (strings.len() as f64 - 1.0)
                * font.get_interline(f64::from(req.size_micron.y), metrics),
        );
    }

    textsize.y += overbar_offset;

    // BOX2I::Normalize() makes the sizes >= 0.
    Vector2I::new(textsize.x.abs(), textsize.y.abs())
}

fn to_v2d(v: Vector2I) -> Vector2D {
    Vector2D::new(f64::from(v.x), f64::from(v.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The measurer matches `StringBoundaryLimits` + the stroke fudge for a
    /// single line, and stacks interline for multiline text.
    #[test]
    fn text_box_size_multiline_stacks_interline() {
        let size = Vector2I::new(1500, 1500);
        let single = ds_text_box_size(&DsTextMeasure {
            text: "abc",
            size_micron: size,
            bold: false,
            italic: false,
            hjustify: kicad_eda::GrTextHAlign::Left,
            vjustify: kicad_eda::GrTextVAlign::Center,
            orient_degrees: 0.0,
            font_face: None,
        });

        let double = ds_text_box_size(&DsTextMeasure {
            text: "abc\nabc",
            size_micron: size,
            bold: false,
            italic: false,
            hjustify: kicad_eda::GrTextHAlign::Left,
            vjustify: kicad_eda::GrTextVAlign::Center,
            orient_degrees: 0.0,
            font_face: None,
        });

        assert_eq!(single.x, double.x);
        let interline = kiround_i32(
            stroke_font().get_interline(1500.0, FontMetrics::default_metrics()),
        );
        assert_eq!(double.y, single.y + interline);
        assert!(single.x > 0 && single.y > 0);
    }

    /// ViewBBox is the page rectangle in IU.
    #[test]
    fn view_bbox_is_page() {
        use kicad_eda::page_info::PageSizeType;

        let item = DsProxyViewItem::new(
            DsDataModel::new(),
            PageInfo::new(PageSizeType::A4, false),
            TitleBlock::default(),
            BTreeMap::new(),
            None,
            String::new(),
            None,
            true,
        );

        let bbox = item.view_bbox();
        assert_eq!(bbox.get_origin(), Vector2I::new(0, 0));
        // A4 landscape = 11693 x 8268 mils.
        assert_eq!(
            bbox.get_end(),
            Vector2I::new(11693 * 25400, 8268 * 25400)
        );
        assert_eq!(item.view_get_layers(), vec![LAYER_DRAWINGSHEET]);
    }
}
