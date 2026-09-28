//! `PlotDrawingSheet` (`common/plotters/common_plot_functions.cpp:53`).
//!
//! Plots the worksheet (page frame + title block) onto the active plotter.
//!
//! ## Status
//!
//! The C++ entry point delegates to `DS_DRAW_ITEM_LIST::BuildDrawItemsList`,
//! which expands the drawing-sheet *data model* into concrete
//! line/rect/text/poly draw items (`DS_DATA_ITEM*::SyncDrawItems`), performing
//! title-block text-variable substitution and repeated-item expansion.  That
//! expansion **is** ported, in `kicad-wks::ds_draw_item`
//! ([`kicad_wks::DsDrawItemList::build_draw_items_list`]); this module is the
//! plotter-side consumer of it, i.e. the `PlotDrawingSheet` body itself.
//!
//! The drawing-sheet *description* comes from
//! `DS_DATA_MODEL::SetDefaultLayout` (the built-in `defaultDrawingSheet`
//! S-expression string, `common/drawing_sheet/drawing_sheet_default_description.cpp`)
//! unless the caller names a `.kicad_wks` file through
//! [`crate::SchPlotOpts::drawing_sheet_file`] — so a schematic with no
//! worksheet file still gets the standard frame + title block, exactly as in
//! KiCad.  `BuildDrawItemsList` installs the default itself when the model is
//! empty (`ds_draw_item.cpp:546-570`).
//!
//! ## Deliberate gaps (each reported through the returned warnings)
//!
//! - `WSG_BITMAP_T` items (`BITMAP_BASE::PlotImage`): no plotter-side image
//!   blit exists in this workspace.  Neither built-in sheet contains one.
//! - Outline (`(font (face ...))`) fonts fall back to the stroke font, exactly
//!   like a KiCad host without that face installed.
//!
//! `${CURRENT_DATE}` resolves to the empty string rather than the wall clock
//! so that plots are reproducible (`TITLE_BLOCK::GetCurrentDate()` is
//! wall-clock in C++; no built-in sheet references it).
//!
//! See `crates/kicad-sch-plot/COVERAGE.md`.

use kicad_eda::title_block::TitleBlock;
use kicad_font::gr_text::{clamp_text_pen_size_v, get_pen_size_for_bold, get_pen_size_for_normal};
use kicad_font::Font;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::util::kiround_i32;
use kicad_math::Vector2I;
use kicad_plot::page_info::PageInfo;
use kicad_plot::types::{Color4D, FillType};
use kicad_plot::Plotter;
use kicad_settings::color4d::UNSPECIFIED;
use kicad_wks::{
    DsDataModel, DsDrawItem, DsDrawItemList, DsDrawText, DsProject, DsTextMeasure, WksError,
};

use crate::render_settings as rs;
use crate::text;

/// The `PlotDrawingSheet` argument bundle
/// (`common/plot_params.h` has no such struct; the C++ passes 14 positional
/// arguments — grouping them keeps the call sites readable).
#[derive(Debug, Clone)]
pub struct DrawingSheetCtx<'a> {
    /// `aPageInfo` — the page the sheet is laid out against.
    pub page_info: &'a PageInfo,
    /// `aTitleBlock` — `SCH_SCREEN::GetTitleBlock()`.
    pub title_block: &'a TitleBlock,
    /// `aSheetNumber` — `SCH_SCREEN::GetPageNumber()` (`${#}`).
    pub sheet_number: &'a str,
    /// `aSheetCount` — `SCH_SCREEN::GetPageCount()` (`${##}`).
    pub sheet_count: i32,
    /// `aSheetName` — `SCH_SHEET_PATH::Last()->GetName()` (`${SHEETNAME}`).
    pub sheet_name: &'a str,
    /// `aSheetPath` — `SCH_SHEET_PATH::PathHumanReadable()` (`${SHEETPATH}`).
    pub sheet_path: &'a str,
    /// `aFilename` — `SCH_SCREEN::GetFileName()` (`${FILENAME}`/`${FILEPATH}`).
    pub file_name: &'a str,
    /// `aColor` — `LAYER_SCHEMATIC_DRAWINGSHEET`.
    pub color: Color4D,
    /// `aIsFirstPage` — `SCH_SCREEN::GetVirtualPageNumber() == 1`.
    pub is_first_page: bool,
    /// `aProject` — `PROJECT::GetProjectName()` (`${PROJECTNAME}`) plus the
    /// `.kicad_pro` `text_variables`.
    pub project: Option<DsProject>,
    /// `GetBaseVersion()` for `${KICAD_VERSION}`; `None` leaves the reference
    /// verbatim (the C++ resolves it only when `PgmOrNull()` is non-null).
    pub kicad_version: Option<String>,
    /// A `.kicad_wks` to lay the page out with; empty = the built-in default
    /// sheet (`DS_DATA_MODEL::SetDefaultLayout`).
    pub drawing_sheet_file: &'a str,
}

/// Plot the drawing sheet, returning any warnings about content that was
/// **not** drawn (so the caller can surface them instead of failing silently).
pub fn plot_drawing_sheet(plotter: &mut dyn Plotter, ctx: &DrawingSheetCtx<'_>) -> Vec<String> {
    let mut warnings: Vec<String> = Vec::new();

    // double iusPerMil = plotter->GetIUsPerDecimil() * 10.0;
    let ius_per_mil = plotter.get_ius_per_decimil() * 10.0;
    let color_mode = plotter.state().color_mode;

    // COLOR4D plotColor = plotter->GetColorMode() ? aColor : COLOR4D::BLACK;
    let mut plot_color = if color_mode { ctx.color } else { Color4D::BLACK };

    // if( plotColor == COLOR4D::UNSPECIFIED ) plotColor = COLOR4D( RED );
    if plot_color == Color4D::new(0.0, 0.0, 0.0, 0.0) {
        plot_color = Color4D::new(1.0, 0.0, 0.0, 1.0);
    }

    // int defaultPenWidth = settings->GetDefaultPenWidth();
    let default_pen_width = rs::default_pen_width();

    let mut model = DsDataModel::new();

    if !ctx.drawing_sheet_file.is_empty() {
        // `DS_DATA_MODEL::LoadDrawingSheet` falls back to the default layout
        // on any failure; unlike the GUI we have nowhere to pop a dialog, so
        // the reason is reported to the caller.
        if let Err(err) = model.load_drawing_sheet(ctx.drawing_sheet_file, false) {
            let reason = match err {
                WksError::Io(msg) => msg,
                other => other.to_string(),
            };
            warnings.push(format!(
                "drawing sheet '{}' could not be used ({reason}); \
                 falling back to the built-in default sheet",
                ctx.drawing_sheet_file
            ));
        }
    }

    let mut draw_list = DsDrawItemList::new(ius_per_mil);
    draw_list.default_pen_size = default_pen_width;
    draw_list.page_number = ctx.sheet_number.to_owned();
    draw_list.sheet_count = ctx.sheet_count;
    draw_list.file_name = ctx.file_name.to_owned();
    draw_list.sheet_name = ctx.sheet_name.to_owned();
    draw_list.sheet_path = ctx.sheet_path.to_owned();
    // SCH_RENDER_SETTINGS never sets a layer name (`GetLayerName()` → "").
    draw_list.sheet_layer = String::new();
    draw_list.title_block = Some(ctx.title_block.clone());
    draw_list.project = ctx.project.clone();
    draw_list.is_first_page = ctx.is_first_page;
    draw_list.kicad_version = ctx.kicad_version.clone();
    // m_properties is only consulted when there is no title block (see the
    // resolver chain in kicad-wks); a schematic screen always has one.
    draw_list.properties = None;

    let measurer = |req: &DsTextMeasure<'_>| ds_text_box_size(req);
    draw_list.build_draw_items_list(&mut model, ctx.page_info, Some(&measurer));

    // "Draw bitmaps first" — no plotter-side image blit exists here.
    let bitmaps = draw_list
        .items
        .iter()
        .filter(|i| matches!(i, DsDrawItem::Bitmap(_)))
        .count();
    if bitmaps > 0 {
        warnings.push(format!(
            "drawing sheet: {bitmaps} bitmap item(s) not plotted \
             (drawing-sheet images are not supported)"
        ));
    }

    for item in &draw_list.items {
        plotter.set_color(plot_color);

        match item {
            DsDrawItem::Line(line) => {
                plotter.set_current_line_width(line.pen_width.max(default_pen_width), None);
                plotter.move_to(line.start);
                plotter.finish_to(line.end);
            }
            DsDrawItem::Rect(rect) => {
                plotter.set_current_line_width(rect.pen_width.max(default_pen_width), None);
                plotter.move_to(rect.start);
                plotter.line_to(Vector2I::new(rect.end.x, rect.start.y));
                plotter.line_to(Vector2I::new(rect.end.x, rect.end.y));
                plotter.line_to(Vector2I::new(rect.start.x, rect.end.y));
                plotter.finish_to(rect.start);
            }
            DsDrawItem::PolyPolygons(poly) => {
                let pen_width = poly.pen_width.max(default_pen_width);

                for outline in &poly.outlines {
                    plotter.plot_poly(outline, FillType::FilledShape, pen_width, None);
                }
            }
            DsDrawItem::Text(t) => plot_text(plotter, t, plot_color, default_pen_width, color_mode),
            DsDrawItem::Bitmap(_) => {}
        }
    }

    warnings
}

/// The `WSG_TEXT_T` arm of `PlotDrawingSheet`
/// (`common_plot_functions.cpp:134-176`).
fn plot_text(
    plotter: &mut dyn Plotter,
    t: &DsDrawText,
    plot_color: Color4D,
    default_pen_width: i32,
    color_mode: bool,
) {
    // if( plotter->GetColorMode() && text->GetTextColor() != COLOR4D::UNSPECIFIED )
    let color = if color_mode && t.text_color != UNSPECIFIED {
        crate::convert::color(t.text_color)
    } else {
        plot_color
    };

    let pen_width = effective_text_pen_width(t.pen_width, t.size, t.bold).max(default_pen_width);
    let angle = EdaAngle::from_degrees(t.angle_degrees);
    // GetShownText( true ): EDA_TEXT caches UnescapeString( m_text ).
    let shown = text::unescape_string(&t.text);
    let font = text::stroke_font();

    // "Some plotters (PDF plotter) do not handle multiline very well. So
    // handle them here" (common_plot_functions.cpp:150).
    if t.multiline && shown.contains('\n') {
        let lines = text::split_lines(&shown);
        let positions =
            text::line_positions(t.pos, angle, t.vjustify, t.size.y, lines.len() as i32);

        for (line, pos) in lines.iter().zip(positions) {
            plotter.text(
                pos,
                color,
                line,
                angle,
                t.size,
                t.hjustify,
                t.vjustify,
                pen_width,
                t.italic,
                t.bold,
                false,
                Some(font),
                text::metrics(),
                None,
            );
        }
    } else {
        plotter.text(
            t.pos,
            color,
            &shown,
            angle,
            t.size,
            t.hjustify,
            t.vjustify,
            pen_width,
            t.italic,
            t.bold,
            t.multiline,
            Some(font),
            text::metrics(),
            None,
        );
    }
}

/// `EDA_TEXT::GetEffectiveTextPenWidth( 0 )` (`common/eda_text.cpp:443`) for a
/// `DS_DRAW_ITEM_TEXT` (whose `m_StrokeWidth` is the sync'ed pen width).
fn effective_text_pen_width(stroke_width: i32, size: Vector2I, bold: bool) -> i32 {
    let mut pen_width = stroke_width;

    if pen_width <= 1 {
        // aDefaultPenWidth = 0 at every PlotDrawingSheet call site.
        pen_width = 0;

        if bold {
            pen_width = get_pen_size_for_bold(size.x);
        } else if pen_width <= 1 {
            pen_width = get_pen_size_for_normal(size.x);
        }
    }

    // Clip pen size for small texts.
    clamp_text_pen_size_v(pen_width, size, false)
}

/// The `SetConstrainedTextSize` measurer: the size part of
/// `EDA_TEXT::GetTextBox( -1 )` (`common/eda_text.cpp:723-795`) for the
/// micron-scaled dummy `DS_DRAW_ITEM_TEXT` (multiline allowed, thickness 0 →
/// auto pen).  Returns `(GetWidth(), GetHeight())`.
///
/// Mirrors `kicad-pcb-painter::ds_view::ds_text_box_size`; duplicated rather
/// than shared because the schematic plot path must not depend on the pcbnew
/// painter.
fn ds_text_box_size(req: &DsTextMeasure<'_>) -> Vector2I {
    let font = text::stroke_font();
    let metrics = text::metrics();

    let shown = text::unescape_string(req.text);
    let thickness = effective_text_pen_width(0, req.size_micron, req.bold);

    // IsMultilineAllowed() is true on the dummy.
    let strings = text::split_lines(&shown);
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
