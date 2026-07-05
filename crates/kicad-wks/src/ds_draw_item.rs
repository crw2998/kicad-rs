//! Port of the drawing-sheet **draw-list** layer:
//!
//! - `DS_DRAW_ITEM_LIST::BuildDrawItemsList` + the `DS_DRAW_ITEM_*`
//!   geometry (`common/drawing_sheet/ds_draw_item.{h,cpp}`),
//! - the `DS_DATA_ITEM*::SyncDrawItems` model→draw-item expansion
//!   (`common/drawing_sheet/ds_data_item.cpp:81-763`) — this closes the
//!   documented `SyncDrawItems` renderer no-op gap of this crate,
//! - `DS_DRAW_ITEM_LIST::BuildFullText` / `GetTextVars`
//!   (`common/drawing_sheet/ds_painter.cpp`, **9.0.2** token set — master's
//!   `VARIANT`/`VARIANT_DESC` tokens and the `@{...}` expression evaluator
//!   do not exist in 9.0.2 and are not ported),
//! - `ExpandTextVars` (`common/common.cpp:71-118`, 9.0.2),
//! - `TITLE_BLOCK::TextVarResolver` (`common/title_block.cpp:109-176`,
//!   9.0.2) and `PROJECT::TextVarResolver` (`common/project.cpp:73-92`,
//!   9.0.2).
//!
//! The C++ draw items are `EDA_ITEM`s living in a `KIGFX::VIEW`; here they
//! are plain geometry records (IU coordinates, i32 nanometres) that a GAL
//! painter (e.g. `kicad-pcb-painter`'s `ds_view`) or a plotter can consume.
//! Renderer-specific concerns (colors, fonts, GAL calls) stay out of this
//! crate.
//!
//! Text measurement: `DS_DATA_ITEM_TEXT::SetConstrainedTextSize` shrinks a
//! text to its `(maxlen ...)`/`(maxheight ...)` bounding box using
//! `EDA_TEXT::GetTextBox`, which needs font metrics. This crate stays
//! font-free: the caller may inject a measurer callback (see
//! [`DsTextMeasure`]); without one, texts keep their unconstrained size
//! (only texts with a `maxlen`/`maxheight` differ — neither builtin sheet
//! uses them).

use std::collections::BTreeMap;

use kicad_eda::title_block::TitleBlock;
use kicad_eda::{GrTextHAlign, GrTextVAlign, PageInfo};
use kicad_math::util::kiround_i32;
use kicad_math::{Box2I, Vector2D, Vector2I};

use crate::ds_data_item::{DsDataItem, DsItemKind, DsTextProps, PageOption};
use crate::ds_data_model::DsDataModel;

/// `DS_DRAW_ITEM_LINE`: a line from `GetStartPosIU` to `GetEndPosIU`.
#[derive(Debug, Clone, PartialEq)]
pub struct DsDrawLine {
    pub start: Vector2I,
    pub end: Vector2I,
    /// `m_penWidth` (IU).
    pub pen_width: i32,
}

/// `DS_DRAW_ITEM_RECT`: an outline rectangle (never filled).
#[derive(Debug, Clone, PartialEq)]
pub struct DsDrawRect {
    pub start: Vector2I,
    pub end: Vector2I,
    pub pen_width: i32,
}

/// `DS_DRAW_ITEM_POLYPOLYGONS`: filled polygons (one entry per outline,
/// duplicates of the previous point dropped exactly like
/// `SHAPE_POLY_SET::Append`'s default `aAllowDuplication = false`).
#[derive(Debug, Clone, PartialEq)]
pub struct DsDrawPolyPolygons {
    /// `m_pos` (the anchor position; the outlines are absolute).
    pub pos: Vector2I,
    pub outlines: Vec<Vec<Vector2I>>,
    pub pen_width: i32,
}

/// `DS_DRAW_ITEM_TEXT`: the EDA_TEXT subset a stroke-font painter needs.
#[derive(Debug, Clone, PartialEq)]
pub struct DsDrawText {
    /// `m_FullText` at draw-item creation time (variables expanded,
    /// `\n`-sequences replaced, repeat-label increments applied). The C++
    /// stores this in `EDA_TEXT::m_text`; painters should apply
    /// `UnescapeString` (`GetShownText`) before layout.
    pub text: String,
    /// `GetTextPos()` (IU).
    pub pos: Vector2I,
    /// `SetTextSize` — the constrained text size in IU.
    pub size: Vector2I,
    /// `SetTextThickness` (IU).
    pub pen_width: i32,
    /// `SetTextAngle` (degrees).
    pub angle_degrees: f64,
    pub hjustify: GrTextHAlign,
    pub vjustify: GrTextVAlign,
    pub italic: bool,
    pub bold: bool,
    /// `SetMultilineAllowed`.
    pub multiline: bool,
    /// `m_TextColor`; `COLOR4D::UNSPECIFIED` (= kicad_eda's sentinel) means
    /// "use the drawing-sheet layer color".
    pub text_color: kicad_eda::Color4d,
    /// `(font (face ...))` name, if any (outline fonts; painters without
    /// outline-font support fall back to the stroke font, like a KiCad
    /// build without the named font installed).
    pub font_face: Option<String>,
}

impl DsDrawText {
    /// `DS_DRAW_ITEM_TEXT::GetApproxBBox()` (ds_draw_item.cpp:185-219) — "a
    /// really dumb over-approximation" used for viewport culling only.
    ///
    /// NOTE(kicad parity): the C++ measures `GetShownText( true ).length()`
    /// (the unescaped text); this crate has no `UnescapeString`, so the raw
    /// text length is used. The bbox is deliberately sloppy ("it can be
    /// sloppy" — ds_draw_item.h:90) and only ever grows/shrinks by escape
    /// sequences.
    pub fn approx_bbox(&self) -> Box2I {
        let len = self.text.chars().count() as i64;
        let mut bbox = Box2I::from_pos_size(self.pos, Vector2I::new(0, 0));
        // bbox.SetWidth( KiROUND( (int) text.length() * attrs.m_Size.x * 1.3 ) )
        let width = kiround_i32(len as f64 * f64::from(self.size.x) * 1.3);
        let height = self.size.y;
        bbox.set_size(i64::from(width), i64::from(height));

        let mut offset = Vector2I::new(0, 0);
        match self.hjustify {
            GrTextHAlign::Left => {}
            GrTextHAlign::Center => offset.x = -width / 2,
            GrTextHAlign::Right => offset.x = -width,
            _ => {}
        }
        match self.vjustify {
            GrTextVAlign::Top => {}
            GrTextVAlign::Center => offset.y = -height / 2,
            GrTextVAlign::Bottom => offset.y = -height,
            _ => {}
        }
        bbox.set_origin(bbox.get_origin() + offset);
        bbox.inflate_xy(self.size.x, self.size.y / 2);
        bbox
    }
}

/// `DS_DRAW_ITEM_BITMAP` (position + the encoded image bytes; decoding and
/// blitting are painter concerns — see module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct DsDrawBitmap {
    pub pos: Vector2I,
    /// `BITMAP_BASE::m_scale`.
    pub scale: f64,
    pub image_data: Vec<u8>,
}

/// A `DS_DRAW_ITEM_BASE` node of the built draw list.
#[derive(Debug, Clone, PartialEq)]
pub enum DsDrawItem {
    Line(DsDrawLine),
    Rect(DsDrawRect),
    PolyPolygons(DsDrawPolyPolygons),
    Text(Box<DsDrawText>),
    Bitmap(DsDrawBitmap),
}

impl DsDrawItem {
    /// `GetApproxBBox()` — the base-class default is `GetBoundingBox()`
    /// (ds_draw_item.h:92-95); only texts approximate. Boxes may be
    /// un-normalized exactly like the C++ (`BOX2::Intersects` normalizes).
    pub fn approx_bbox(&self) -> Box2I {
        match self {
            // BOX2I( GetStart(), GetEnd() - GetStart() )
            DsDrawItem::Line(l) => Box2I::from_pos_size(l.start, l.end - l.start),
            DsDrawItem::Rect(r) => Box2I::from_pos_size(r.start, r.end - r.start),
            DsDrawItem::PolyPolygons(p) => {
                // SHAPE_POLY_SET::BBox() over all outlines.
                let mut bbox = Box2I::default();
                let mut first = true;
                for outline in &p.outlines {
                    for pt in outline {
                        if first {
                            bbox = Box2I::from_pos_size(*pt, Vector2I::new(0, 0));
                            first = false;
                        } else {
                            bbox.merge_point(*pt);
                        }
                    }
                }
                bbox
            }
            DsDrawItem::Text(t) => t.approx_bbox(),
            DsDrawItem::Bitmap(b) => {
                // Without decoding the image the size is unknown; a point
                // bbox never culls incorrectly larger, and the rig corpus
                // contains no sheet bitmaps.
                Box2I::from_pos_size(b.pos, Vector2I::new(0, 0))
            }
        }
    }
}

/// The `PROJECT` slice `PROJECT::TextVarResolver` needs (project.cpp:73-92).
#[derive(Debug, Clone, Default)]
pub struct DsProject {
    /// `GetProjectName()` — the project file stem.
    pub project_name: String,
    /// `PROJECT_FILE::m_TextVars` (`.kicad_pro` `text_variables`).
    pub text_vars: BTreeMap<String, String>,
}

/// `DS_DRAW_ITEM_LIST` — the build context plus the built draw list.
///
/// Field-for-field mirror of ds_draw_item.h:441-479 (9.0.2 members; the
/// master-only variant fields are omitted).
#[derive(Debug, Clone, Default)]
pub struct DsDrawItemList {
    /// The built list (`m_graphicList`).
    pub items: Vec<DsDrawItem>,

    /// `m_milsToIu`: the IU scale (25400.0 for pcbnew).
    pub mils_to_iu: f64,
    /// `m_penSize`: pen size to draw items with a pen size = 0.
    pub default_pen_size: i32,
    /// `m_isFirstPage`.
    pub is_first_page: bool,
    /// `m_properties`: board text-variables (only consulted when
    /// `title_block` is `None`, exactly like the C++ resolver chain).
    pub properties: Option<BTreeMap<String, String>>,
    /// `m_pageNumber` (a string: "1", "i", ...).
    pub page_number: String,
    /// `m_sheetCount`.
    pub sheet_count: i32,
    /// `m_sheetLayer` (`RENDER_SETTINGS::GetLayerName()`; pcbnew never sets
    /// it → empty).
    pub sheet_layer: String,
    /// `m_fileName`.
    pub file_name: String,
    /// `m_sheetName` (pcbnew: `GetScreenDesc()` → empty).
    pub sheet_name: String,
    /// `m_sheetPath` (pcbnew: `GetFullScreenDesc()` → empty).
    pub sheet_path: String,
    /// `m_paperFormat` (set from the page info by the build).
    pub paper_format: String,
    /// `m_titleBlock`.
    pub title_block: Option<TitleBlock>,
    /// `m_project`.
    pub project: Option<DsProject>,

    /// `${KICAD_VERSION}` expansion: the C++ resolves it to
    /// `"KiCad E.D.A. " + GetBaseVersion()` only when `PgmOrNull()` is
    /// non-null (a GUI app). `Some(base_version)` reproduces the GUI
    /// behavior; `None` leaves the reference unexpanded (kicad-cli
    /// behavior).
    pub kicad_version: Option<String>,
    /// `TITLE_BLOCK::GetCurrentDate()` is wall-clock in C++; deterministic
    /// consumers inject it. Empty by default (no corpus sheet uses
    /// `${CURRENT_DATE}`).
    pub current_date: String,
}

/// The measurement request `SetConstrainedTextSize` issues for texts with a
/// `maxlen`/`maxheight` box: the C++ builds a dummy `DS_DRAW_ITEM_TEXT` with
/// the size scaled to microns (`FSCALE = 1000`) and asks
/// `EDA_TEXT::GetTextBox( nullptr )` for its size (ds_data_item.cpp:674-714).
/// The callback must return `(GetWidth(), GetHeight())` of that box.
#[derive(Debug, Clone)]
pub struct DsTextMeasure<'a> {
    /// `m_FullText`.
    pub text: &'a str,
    /// `size_micron` (constrained size × 1000, KiROUNDed).
    pub size_micron: Vector2I,
    pub bold: bool,
    pub italic: bool,
    pub hjustify: GrTextHAlign,
    pub vjustify: GrTextVAlign,
    pub orient_degrees: f64,
    pub font_face: Option<&'a str>,
}

/// The measurer callback type (see [`DsTextMeasure`]).
pub type DsTextMeasurer<'a> = dyn Fn(&DsTextMeasure<'_>) -> Vector2I + 'a;

impl DsDrawItemList {
    /// `DS_DRAW_ITEM_LIST( const EDA_IU_SCALE& )`: pcbnew passes
    /// `pcbIUScale` (25400 IU/mil).
    pub fn new(mils_to_iu: f64) -> Self {
        DsDrawItemList {
            mils_to_iu,
            page_number: "1".to_owned(),
            sheet_count: 1,
            is_first_page: false,
            ..Default::default()
        }
    }

    /// `DS_DRAW_ITEM_LIST::BuildDrawItemsList( const PAGE_INFO&, const
    /// TITLE_BLOCK& )` (ds_draw_item.cpp:546-570). The title block is taken
    /// from `self.title_block` (the C++ stores the reference the same way).
    ///
    /// `measure` implements the `EDA_TEXT::GetTextBox` measurement for
    /// `maxlen`/`maxheight`-constrained texts (see [`DsTextMeasure`]).
    pub fn build_draw_items_list(
        &mut self,
        model: &mut DsDataModel,
        page_info: &PageInfo,
        measure: Option<&DsTextMeasurer<'_>>,
    ) {
        self.items.clear();
        self.paper_format = page_info.get_type_as_string().to_owned();

        // Build the basic layout shape, if the layout list is empty.
        if model.count() == 0 && !model.allow_void_list {
            model.set_default_layout();
        }

        model.setup_draw_environment(page_info, self.mils_to_iu);

        for idx in 0..model.items.len() {
            // Generate it only if the page option allows this.
            match model.items[idx].page_option {
                PageOption::FirstPageOnly if !self.is_first_page => continue,
                PageOption::SubsequentPages if self.is_first_page => continue,
                _ => {}
            }

            self.sync_draw_items(model, idx, measure);
        }
    }

    /// `DS_DATA_ITEM::SyncDrawItems` dispatch (the collector arm; the
    /// VIEW-add arm has no analogue — items live in `self.items`).
    fn sync_draw_items(
        &mut self,
        model: &mut DsDataModel,
        idx: usize,
        measure: Option<&DsTextMeasurer<'_>>,
    ) {
        // The C++ mutates the data item in place (m_FullText,
        // m_ConstrainedTextSize); clone-out/write-back keeps the same
        // observable state without aliasing &model.
        let mut item = model.items[idx].clone();

        match &item.kind {
            DsItemKind::Segment | DsItemKind::Rect => self.sync_line_rect(model, &item),
            DsItemKind::Polygons(_) => self.sync_polygons(model, &item),
            DsItemKind::Text(_) => self.sync_text(model, &mut item, measure),
            DsItemKind::Bitmap(_) => self.sync_bitmap(model, &item),
        }

        model.items[idx] = item;
    }

    /// `DS_DATA_ITEM::SyncDrawItems` (ds_data_item.cpp:81-131).
    fn sync_line_rect(&mut self, model: &DsDataModel, item: &DsDataItem) {
        let mut pensize = item.get_pen_size_iu(model);

        if pensize == 0 {
            pensize = self.default_pen_size;
        }

        for j in 0..item.repeat_count {
            if j > 0 && !item.is_inside_page(model, j) {
                continue;
            }

            let start = item.get_start_pos_iu(model, j);
            let end = item.get_end_pos_iu(model, j);

            let draw = match item.kind {
                DsItemKind::Segment => DsDrawItem::Line(DsDrawLine {
                    start,
                    end,
                    pen_width: pensize,
                }),
                DsItemKind::Rect => DsDrawItem::Rect(DsDrawRect {
                    start,
                    end,
                    pen_width: pensize,
                }),
                _ => unreachable!("sync_line_rect on non line/rect"),
            };
            self.items.push(draw);
        }
    }

    /// `DS_DATA_ITEM_POLYGONS::SyncDrawItems` (ds_data_item.cpp:381-433).
    fn sync_polygons(&mut self, model: &DsDataModel, item: &DsDataItem) {
        let DsItemKind::Polygons(poly) = &item.kind else {
            return;
        };

        for j in 0..item.repeat_count {
            if j > 0 && !item.is_inside_page(model, j) {
                continue;
            }

            let pensize = item.get_pen_size_iu(model);
            let mut outlines: Vec<Vec<Vector2I>> = Vec::with_capacity(poly.poly_count());

            for kk in 0..poly.poly_count() {
                let ist = poly.poly_index_start(kk);
                let iend = poly.poly_index_end(kk);

                let mut outline: Vec<Vector2I> = Vec::with_capacity(iend - ist + 1);
                for corner in ist..=iend {
                    if let Some(pt) = item.get_corner_position_iu(model, corner, j) {
                        // SHAPE_POLY_SET::Append drops a point equal to the
                        // previous one (aAllowDuplication = false).
                        if outline.last() != Some(&pt) {
                            outline.push(pt);
                        }
                    }
                }
                outlines.push(outline);
            }

            self.items.push(DsDrawItem::PolyPolygons(DsDrawPolyPolygons {
                pos: item.get_start_pos_iu(model, j),
                outlines,
                pen_width: pensize,
            }));
        }
    }

    /// `DS_DATA_ITEM_TEXT::SyncDrawItems` (ds_data_item.cpp:531-606).
    fn sync_text(
        &mut self,
        model: &DsDataModel,
        item: &mut DsDataItem,
        measure: Option<&DsTextMeasurer<'_>>,
    ) {
        let mut pensize = item.get_pen_size_iu(model);
        let repeat_count = item.repeat_count;
        let increment_label_step = item.increment_label;
        let pos_list: Vec<(i32, Vector2I)> = (0..repeat_count)
            .filter(|&j| j == 0 || item.is_inside_page(model, j))
            .map(|j| (j, item.get_start_pos_iu(model, j)))
            .collect();

        let DsItemKind::Text(text) = &mut item.kind else {
            return;
        };

        let multilines;
        if model.edit_mode {
            text.full_text = text.text_base.clone();
            multilines = false;
        } else {
            text.full_text = self.build_full_text(&text.text_base);
            multilines = text.replace_anti_slash_sequence();
        }

        if pensize == 0 {
            pensize = self.default_pen_size;
        }

        set_constrained_text_size(text, model, measure);

        let textsize = Vector2I::new(
            kiround_i32(text.constrained_text_size.x * model.ws_units_to_iu),
            kiround_i32(text.constrained_text_size.y * model.ws_units_to_iu),
        );

        if text.bold {
            // GetPenSizeForBold( std::min( textsize.x, textsize.y ) )
            // (gr_text.cpp: KiROUND( aTextSize / 5.0 )).
            pensize = kiround_i32(f64::from(textsize.x.min(textsize.y)) / 5.0);
        }

        for (j, pos) in pos_list {
            self.items.push(DsDrawItem::Text(Box::new(DsDrawText {
                text: text.full_text.clone(),
                pos,
                size: textsize,
                pen_width: pensize,
                angle_degrees: text.orient,
                hjustify: text.hjustify,
                vjustify: text.vjustify,
                italic: text.italic,
                bold: text.bold,
                multiline: multilines,
                text_color: text.text_color,
                font_face: text.font_face.clone(),
            })));

            // Increment label for the next text (has no meaning for
            // multiline texts).
            if repeat_count > 1 && !multilines {
                text.increment_label((j + 1) * increment_label_step);
            }
        }
    }

    /// `DS_DATA_ITEM_BITMAP::SyncDrawItems` (ds_data_item.cpp:717-763); the
    /// pixel-size bookkeeping (`SetPixelSizeIu`) is a decode-time concern of
    /// the painter.
    fn sync_bitmap(&mut self, model: &DsDataModel, item: &DsDataItem) {
        let DsItemKind::Bitmap(bitmap) = &item.kind else {
            return;
        };

        // if( !m_ImageBitmap->GetOriginalImageData() ) return;
        let Some(data) = &bitmap.image_data else {
            return;
        };

        for j in 0..item.repeat_count {
            if j > 0 && !item.is_inside_page(model, j) {
                continue;
            }

            self.items.push(DsDrawItem::Bitmap(DsDrawBitmap {
                pos: item.get_start_pos_iu(model, j),
                scale: bitmap.scale,
                image_data: data.clone(),
            }));
        }
    }

    /// `DS_DRAW_ITEM_LIST::BuildFullText` (ds_painter.cpp:116-206, 9.0.2).
    pub fn build_full_text(&self, text_base: &str) -> String {
        self.expand_with_ws_resolver(text_base, true)
    }

    fn expand_with_ws_resolver(&self, source: &str, use_title_block: bool) -> String {
        expand_text_vars(source, &mut |token| self.ws_resolve(token, use_title_block))
    }

    /// The `wsResolver` lambda body. Returns `Some(replacement)` when the
    /// token resolved (C++ `return true`).
    fn ws_resolve(&self, token: &str, use_title_block: bool) -> Option<String> {
        let mut resolved: Option<String> = None;

        if token == "KICAD_VERSION" {
            // && PgmOrNull(): only a GUI app resolves the version.
            if let Some(version) = &self.kicad_version {
                resolved = Some(format!("KiCad E.D.A. {version}"));
            }
        } else if token == "#" {
            resolved = Some(self.page_number.clone());
        } else if token == "##" {
            resolved = Some(format!("{}", self.sheet_count));
        } else if token == "SHEETNAME" {
            resolved = Some(self.sheet_name.clone());
        } else if token == "SHEETPATH" {
            resolved = Some(self.sheet_path.clone());
        } else if token == "FILENAME" {
            // wxFileName( m_fileName ).GetFullName(): basename with ext.
            let base = self
                .file_name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(self.file_name.as_str());
            resolved = Some(base.to_owned());
        } else if token == "FILEPATH" {
            // NOTE: the C++ returns true here directly, skipping the
            // project re-expansion the other tokenUpdated branches get.
            return Some(self.file_name.clone());
        } else if token == "PAPER" {
            resolved = Some(self.paper_format.clone());
        } else if token == "LAYER" {
            resolved = Some(self.sheet_layer.clone());
        } else if use_title_block && self.title_block.is_some() {
            let tb = self.title_block.as_ref().unwrap();
            if let Some(value) = self.title_block_resolve(tb, token) {
                // "the title block may have variables in it itself, so we
                // need to run the worksheet resolver again" — with the
                // title block temporarily nulled.
                return Some(self.expand_with_ws_resolver(&value, false));
            }
        } else if !use_title_block || self.title_block.is_none() {
            if let Some(props) = &self.properties {
                if let Some(value) = props.get(token) {
                    resolved = Some(value.clone());
                }
            }
        }

        if let Some(value) = resolved {
            // *token = ExpandTextVars( *token, m_project, m_flags )
            let expanded = match &self.project {
                Some(project) => {
                    expand_text_vars(&value, &mut |t| self.project_resolve(project, t))
                }
                None => value,
            };
            return Some(expanded);
        }

        // if( m_project && m_project->TextVarResolver( token ) )
        if let Some(project) = &self.project {
            if let Some(value) = self.project_resolve(project, token) {
                return Some(value);
            }
        }

        None
    }

    /// `TITLE_BLOCK::TextVarResolver` (title_block.cpp:109-176, 9.0.2).
    fn title_block_resolve(&self, tb: &TitleBlock, token: &str) -> Option<String> {
        let mut value: Option<String> = None;

        if token == "ISSUE_DATE" {
            value = Some(tb.date.clone());
        } else if token == "CURRENT_DATE" {
            value = Some(self.current_date.clone());
        } else if token == "REVISION" {
            value = Some(tb.revision.clone());
        } else if token == "TITLE" {
            value = Some(tb.title.clone());
        } else if token == "COMPANY" {
            value = Some(tb.company.clone());
        } else if let Some(rest) = token.strip_prefix("COMMENT") {
            // aToken->Left( len - 1 ).IsSameAs( "COMMENT" ) + last char
            // in '1'..'9'.
            let mut chars = rest.chars();
            if let (Some(c @ '1'..='9'), None) = (chars.next(), chars.next()) {
                value = Some(tb.comment(c as usize - '1' as usize).to_owned());
            }
        }

        let mut resolved = value?;

        // if( aToken->IsSameAs( "CURRENT_DATE" ) ) → GetCurrentDate()
        if resolved == "CURRENT_DATE" {
            resolved = self.current_date.clone();
        } else if let Some(project) = &self.project {
            resolved = expand_text_vars(&resolved, &mut |t| self.project_resolve(project, t));
        }

        // "This is the default fallback, so don't claim we resolved it".
        if resolved == format!("${{{token}}}") {
            return None;
        }

        Some(resolved)
    }

    /// `PROJECT::TextVarResolver` (project.cpp:73-92, 9.0.2).
    fn project_resolve(&self, project: &DsProject, token: &str) -> Option<String> {
        if token == "PROJECTNAME" {
            Some(project.project_name.clone())
        } else if token == "CURRENT_DATE" {
            Some(self.current_date.clone())
        } else {
            project.text_vars.get(token).cloned()
        }
    }
}

/// `DS_DATA_ITEM_TEXT::SetConstrainedTextSize` (ds_data_item.cpp:674-714):
/// the default-size substitution plus the bounding-box shrink through the
/// injected measurer.
fn set_constrained_text_size(
    text: &mut DsTextProps,
    model: &DsDataModel,
    measure: Option<&DsTextMeasurer<'_>>,
) {
    text.set_constrained_text_size(model.default_text_size);

    if text.bounding_box_size.x > 0.0 || text.bounding_box_size.y > 0.0 {
        let Some(measure) = measure else {
            return; // no font metrics available — see module docs
        };

        // "to avoid truncations with our unit in mm, use microns".
        const FSCALE: f64 = 1000.0;

        let size_micron = Vector2I::new(
            kiround_i32(text.constrained_text_size.x * FSCALE),
            kiround_i32(text.constrained_text_size.y * FSCALE),
        );

        let rect = measure(&DsTextMeasure {
            text: &text.full_text,
            size_micron,
            bold: text.bold,
            italic: text.italic,
            hjustify: text.hjustify,
            vjustify: text.vjustify,
            orient_degrees: text.orient,
            font_face: text.font_face.as_deref(),
        });

        // size.x = KiROUND( (int) rect.GetWidth() / FSCALE ) — the C++
        // rounds to whole millimetres here (assigning KiROUND to a double).
        let size = Vector2D::new(
            f64::from(kiround_i32(f64::from(rect.x) / FSCALE)),
            f64::from(kiround_i32(f64::from(rect.y) / FSCALE)),
        );

        if text.bounding_box_size.x > 0.0 && size.x > text.bounding_box_size.x {
            text.constrained_text_size.x *= text.bounding_box_size.x / size.x;
        }

        if text.bounding_box_size.y > 0.0 && size.y > text.bounding_box_size.y {
            text.constrained_text_size.y *= text.bounding_box_size.y / size.y;
        }
    }
}

/// `ExpandTextVars( const wxString&, const std::function<bool(wxString*)>* )`
/// (common/common.cpp:71-118, 9.0.2): `${TOKEN}` references are replaced by
/// the resolver's answer; unresolved references stay verbatim; user-defined
/// `ERC_*`/`DRC_*` warning/error tokens are dropped outside ERC/DRC (the
/// `FOR_ERC_DRC` flag is never set on the drawing-sheet path).
pub fn expand_text_vars(
    source: &str,
    resolver: &mut dyn FnMut(&str) -> Option<String>,
) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;

    while i < chars.len() {
        if chars[i] == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
            let mut token = String::new();
            i += 2;
            while i < chars.len() && chars[i] != '}' {
                token.push(chars[i]);
                i += 1;
            }

            if token.is_empty() {
                i += 1;
                continue;
            }

            // wxRegEx( "^(ERC|DRC)_(WARNING|ERROR).*$" )
            let is_user_warning_error = ["ERC_WARNING", "ERC_ERROR", "DRC_WARNING", "DRC_ERROR"]
                .iter()
                .any(|p| token.starts_with(p));

            if is_user_warning_error {
                // Only shown during ERC/DRC: dropped here.
            } else if let Some(value) = resolver(&token) {
                out.push_str(&value);
            } else {
                // Token not resolved: leave the reference unchanged.
                out.push_str(&format!("${{{token}}}"));
            }
        } else {
            out.push(chars[i]);
        }
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_eda::page_info::PageSizeType;

    const PCB_IU_PER_MILS: f64 = 25400.0;

    fn a4_landscape() -> PageInfo {
        PageInfo::new(PageSizeType::A4, false)
    }

    fn build_default(list: &mut DsDrawItemList) -> DsDataModel {
        let mut model = DsDataModel::new();
        list.build_draw_items_list(&mut model, &a4_landscape(), None);
        model
    }

    fn texts(list: &DsDrawItemList) -> Vec<&DsDrawText> {
        list.items
            .iter()
            .filter_map(|i| match i {
                DsDrawItem::Text(t) => Some(t.as_ref()),
                _ => None,
            })
            .collect()
    }

    /// The default sheet expands to the exact C++ geometry on A4 landscape.
    #[test]
    fn default_sheet_geometry_on_a4() {
        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.default_pen_size = 100_000; // GetDrawingSheetLineWidth()
        list.is_first_page = true;
        build_default(&mut list);

        // First item: rect (start 110 34)(end 2 2), RB anchors. KiCad's A4
        // is 11693x8268 **mils** = 297.0022 x 210.0072 mm, so with 10mm
        // margins LT = (10,10) and RB = (287.0022, 200.0072) — the odd
        // 2200/7200nm tails are C++-exact.
        let DsDrawItem::Rect(rect) = &list.items[0] else {
            panic!("first default-sheet item is the title block rect");
        };
        assert_eq!(rect.start, Vector2I::new(177_002_200, 166_007_200));
        assert_eq!(rect.end, Vector2I::new(285_002_200, 198_007_200));
        // default linewidth 0.15mm.
        assert_eq!(rect.pen_width, 150_000);

        // Second item: rect (start 0 0 ltcorner)(end 0 0)(repeat 2)
        // (incrx 2)(incry 2) → the page frame + the inner frame.
        let DsDrawItem::Rect(frame) = &list.items[1] else {
            panic!("second item is the outer frame rect");
        };
        assert_eq!(frame.start, Vector2I::new(10_000_000, 10_000_000));
        assert_eq!(frame.end, Vector2I::new(287_002_200, 200_007_200));
        let DsDrawItem::Rect(inner) = &list.items[2] else {
            panic!("third item is the inner frame rect (repeat 1)");
        };
        assert_eq!(inner.start, Vector2I::new(12_000_000, 12_000_000));
        assert_eq!(inner.end, Vector2I::new(285_002_200, 198_007_200));

        // line (start 50 2 ltcorner)(end 50 0 ltcorner)(repeat 30)(incrx 50):
        // x = 10 + 50 + 50j <= 287 → j = 0..4 (5 ticks).
        let top_ticks: Vec<&DsDrawLine> = list
            .items
            .iter()
            .filter_map(|i| match i {
                DsDrawItem::Line(l) if l.start.y == 12_000_000 && l.end.y == 10_000_000 => Some(l),
                _ => None,
            })
            .collect();
        assert_eq!(top_ticks.len(), 5);
        assert_eq!(top_ticks[0].start.x, 60_000_000);
        assert_eq!(top_ticks[4].start.x, 260_000_000);
    }

    /// Repeated coordinate labels increment ("1", "2", ... / "A", "B", ...).
    #[test]
    fn default_sheet_labels_increment() {
        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.default_pen_size = 100_000;
        list.is_first_page = true;
        build_default(&mut list);

        let texts = texts(&list);
        // tbtext "1" (pos 25 1 ltcorner)(repeat 100)(incrx 50):
        // x = 10 + 25 + 50j <= 287 → 6 labels "1".."6".
        let numbers: Vec<&str> = texts
            .iter()
            .filter(|t| t.pos.y == 11_000_000 && t.hjustify == GrTextHAlign::Left)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(numbers, ["1", "2", "3", "4", "5", "6"]);

        // tbtext "A" (pos 1 25 ltcorner)(justify center)(repeat 100)
        // (incry 50): y = 10 + 25 + 50j <= 200 → "A".."D".
        let letters: Vec<&str> = texts
            .iter()
            .filter(|t| t.pos.x == 11_000_000)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(letters, ["A", "B", "C", "D"]);
    }

    /// Title-block + list vars resolve like a fresh pcbnew session.
    #[test]
    fn full_text_resolution() {
        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.file_name = "/tmp/proj/interf_u.kicad_pcb".to_owned();
        list.kicad_version = Some("9.0.2".to_owned());
        list.paper_format = "A4".to_owned();
        list.sheet_count = 1;
        list.page_number = "1".to_owned();

        list.title_block = Some(TitleBlock {
            title: "Demo".to_owned(),
            revision: "2.C".to_owned(),
            company: "Kicad".to_owned(),
            ..Default::default()
        });

        assert_eq!(list.build_full_text("Title: ${TITLE}"), "Title: Demo");
        assert_eq!(list.build_full_text("Rev: ${REVISION}"), "Rev: 2.C");
        assert_eq!(list.build_full_text("${COMPANY}"), "Kicad");
        assert_eq!(list.build_full_text("Date: ${ISSUE_DATE}"), "Date: ");
        assert_eq!(list.build_full_text("${COMMENT1}"), "");
        assert_eq!(list.build_full_text("Id: ${#}/${##}"), "Id: 1/1");
        assert_eq!(list.build_full_text("Size: ${PAPER}"), "Size: A4");
        assert_eq!(list.build_full_text("Sheet: ${SHEETPATH}"), "Sheet: ");
        assert_eq!(
            list.build_full_text("File: ${FILENAME}"),
            "File: interf_u.kicad_pcb"
        );
        assert_eq!(
            list.build_full_text("${KICAD_VERSION}"),
            "KiCad E.D.A. 9.0.2"
        );

        // kicad-cli-like context: no Pgm → the reference stays.
        list.kicad_version = None;
        assert_eq!(list.build_full_text("${KICAD_VERSION}"), "${KICAD_VERSION}");

        // Unknown token stays verbatim; ERC/DRC user tokens are dropped.
        assert_eq!(list.build_full_text("${NOPE}!"), "${NOPE}!");
        assert_eq!(list.build_full_text("x${DRC_ERROR foo}y"), "xy");
    }

    /// Nested expansion: title-block values may reference project vars and
    /// worksheet vars.
    #[test]
    fn nested_expansion() {
        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.title_block = Some(TitleBlock {
            title: "proj ${PROJECTNAME} rev ${REVISION}".to_owned(),
            revision: "1.0".to_owned(),
            ..Default::default()
        });
        list.project = Some(DsProject {
            project_name: "interf_u".to_owned(),
            text_vars: BTreeMap::from([("FOO".to_owned(), "bar".to_owned())]),
        });

        // ${PROJECTNAME} resolves through the project inside
        // TITLE_BLOCK::TextVarResolver. ${REVISION} does NOT: the C++ nulls
        // m_titleBlock during the re-entrant worksheet pass
        // (ds_painter.cpp:190-196), so title-block self-references stay.
        assert_eq!(
            list.build_full_text("${TITLE}"),
            "proj interf_u rev ${REVISION}"
        );
        // Project text_variables reachable from a plain token.
        assert_eq!(list.build_full_text("${FOO}"), "bar");
    }

    /// Texts outside the page (repeat) are clipped; page-1-only options are
    /// honored.
    #[test]
    fn page_option_filtering() {
        let mut model = DsDataModel::new();
        model.set_default_layout();

        let mut item = DsDataItem::new_text("x");
        item.page_option = PageOption::SubsequentPages;
        model.append(item);
        let n_items = model.count();

        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.default_pen_size = 100_000;
        list.is_first_page = true;
        list.build_draw_items_list(&mut model, &a4_landscape(), None);
        let first_page_texts = texts(&list).len();

        list.is_first_page = false;
        list.build_draw_items_list(&mut model, &a4_landscape(), None);
        assert_eq!(
            texts(&list).len(),
            first_page_texts + 1,
            "notonpage1 text appears only on subsequent pages"
        );
        assert_eq!(model.count(), n_items);
    }

    /// The measurer shrinks constrained texts exactly like
    /// SetConstrainedTextSize.
    #[test]
    fn constrained_text_size_shrink() {
        let mut model = DsDataModel::new();
        model.set_empty_layout();
        let mut item = DsDataItem::new_text("wide text");
        if let DsItemKind::Text(t) = &mut item.kind {
            t.bounding_box_size = Vector2D::new(10.0, 0.0); // maxlen 10mm
        }
        model.append(item);

        let mut list = DsDrawItemList::new(PCB_IU_PER_MILS);
        list.default_pen_size = 100_000;
        list.is_first_page = true;

        // Measurer reports a 20mm-wide box (20000 microns) → shrink ×0.5.
        let measurer = |req: &DsTextMeasure<'_>| -> Vector2I {
            assert_eq!(req.text, "wide text");
            // 1.5mm default size → 1500 microns.
            assert_eq!(req.size_micron, Vector2I::new(1500, 1500));
            Vector2I::new(20_000, 2_000)
        };
        list.build_draw_items_list(&mut model, &a4_landscape(), Some(&measurer));

        let t = texts(&list);
        let text = t.last().expect("text draw item");
        // constrained x = 1.5 * (10/20) = 0.75mm → 750000 IU; y unchanged.
        assert_eq!(text.size, Vector2I::new(750_000, 1_500_000));

        // Without a measurer the size stays unconstrained.
        list.build_draw_items_list(&mut model, &a4_landscape(), None);
        let t = texts(&list);
        assert_eq!(t.last().unwrap().size, Vector2I::new(1_500_000, 1_500_000));
    }
}
