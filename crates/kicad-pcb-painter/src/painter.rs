//! `KIGFX::PCB_PAINTER` (`pcbnew/pcb_painter.cpp`, 9.0.2 — the rendering
//! oracle; master deltas noted inline).
//!
//! Netname / pad-number rendering (the `IsNetnameLayer` branches) is fully
//! ported (M2): track/segment labels via `renderNetNameForSegment`, via
//! netname + layer-span labels, pad numbers + netnames. All of it rasterizes
//! through [`gal_bitmap_text`] — see its docs for what `GAL::BitmapText`
//! actually is on the Cairo canvas.

use kicad_font::{FontMetrics, TextAttributes};
use kicad_gal::Gal;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_collisions::OwnedShape;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::util::kiround_i32 as kiround;
use kicad_math::{Vector2D, Vector2I};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::PadAttrib;
use kicad_pcb::pcb_dimension::PcbDimensionBase;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::pcb_table::PcbTable;
use kicad_pcb::pcb_target::PcbTarget;
use kicad_pcb::pcb_text::PcbText;
use kicad_pcb::pcb_textbox::PcbTextbox;
use kicad_pcb::pcb_track::{PcbArc, PcbTrack, PcbVia, ViaType};
use kicad_pcb::zone::Zone;
use kicad_pcb::zone_settings::ZoneBorderDisplayStyle;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::stroke_params::LineStyle;
use kicad_pcb_plot::brditems_plotter::{
    arc_geom, corners_in_sequence, stroke_owned_shape, text_draw_rotation, textbox_draw_pos,
    textbox_shown_text,
};
use kicad_pcb_plot::dimension_shapes::{
    dim_aligned_shapes, dim_center_shapes, dim_leader_shapes, dim_orthogonal_shapes,
    dim_radial_shapes, eda_text_get_text_box, DimShape,
};
use kicad_pcb_plot::item_helpers::{
    pad_solder_mask_expansion, pad_solder_paste_margin, track_solder_mask_expansion,
    via_drill_value, via_solder_mask_expansion,
};
use kicad_pcb_plot::text_resolver::shown_text;
use kicad_settings::color4d::Color4d;
use kicad_view::painter::{Painter, RenderSettings};
use kicad_view::view_item::ViewItem;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::{
    pad_transform_shape_to_polygon, text_transform_text_to_polyset,
};

use crate::display_options::{PcbDisplayConfig, ZoneDisplayMode, SHOW_WITH_VIA_ALWAYS};
use crate::gal_layers::*;
use crate::items::{
    hole_plating_thickness, mm_to_iu, BoardCtx, ItemRef, PcbItem, ResolvedItem,
    HOLE_WALL_PAINTING_MULTIPLIER,
};
use crate::render_settings::{PcbRenderSettings, COLOR_CLEAR};
use crate::text_draw::stroke_text;
use crate::zone_hatch;

fn v2d(v: Vector2I) -> Vector2D {
    Vector2D::new(f64::from(v.x), f64::from(v.y))
}

/// `GAL::BitmapText` — what netname/pad-number labels actually are on the
/// Cairo canvas. `CAIRO_GAL` does **not** override `BitmapText` (no
/// override in cairo_gal.{h,cpp}); only `OPENGL_GAL` does (MSDF texture
/// font). The base-class implementation that Cairo therefore uses
/// (`common/gal/graphics_abstraction_layer.cpp:298` master, `:270` 9.0.2)
/// is `KIFONT::FONT::GetFont()` — the **newstroke stroke font**, laid out
/// through `FONT::Draw` — with two metric compensations: glyph height
/// × 0.95 and stroke width = `GetLineWidth() * 0.74` (both truncating
/// VECTOR2I/int casts). The Cairo references the T1 tier compares against
/// show exactly these stroked glyphs. kicad-gal keeps `Gal::bitmap_text` a
/// documented default stub (the GL backend will override it in M3); the
/// painter carries the port because the stroke-font layout lives in
/// kicad-font and every caller is in this crate.
fn gal_bitmap_text(gal: &mut dyn Gal, text: &str, position: Vector2I, angle: EdaAngle) {
    if text.is_empty() {
        return;
    }

    let font = crate::text_draw::stroke_font();

    let mut attrs = gal.state().attributes.clone();
    attrs.angle = angle;
    attrs.mirrored = gal.is_flipped_x(); // Prevent text flipping when view is flipped

    // Bitmap font has different metrics than the stroke font, so compensate
    // a bit before stroking (VECTOR2I casts truncate).
    attrs.size = Vector2I::new(attrs.size.x, (f64::from(attrs.size.y) * 0.95) as i32);
    attrs.stroke_width = (f64::from(gal.get_line_width()) * 0.74) as i32;

    crate::text_draw::font_draw(gal, font, text, position, &attrs, FontMetrics::default_metrics());
}

/// `GAL::ResetTextAttributes` + the common pad/via label setup.
fn reset_text_attributes(gal: &mut dyn Gal) {
    gal.state_mut().reset_text_attributes();
}

fn parent_fp_of(item: &PcbItem) -> &Footprint {
    item.parent_footprint().expect("pads always live in a footprint")
}

/// `PCB_PAINTER`.
pub struct PcbPainter {
    pub settings: PcbRenderSettings,
    /// The `pcbconfig()` / `viewer_settings()` display state.
    pub display: PcbDisplayConfig,
    max_error: i32,
    hole_plating_thickness: i32,
    locked_shadow_margin: i32,
}

impl Default for PcbPainter {
    fn default() -> Self {
        Self::new()
    }
}

impl PcbPainter {
    pub fn new() -> PcbPainter {
        PcbPainter {
            settings: PcbRenderSettings::new(),
            display: PcbDisplayConfig::default(),
            max_error: mm_to_iu(0.005), // ARC_HIGH_DEF
            hole_plating_thickness: 0,
            locked_shadow_margin: 0,
        }
    }

    /// `getLineThickness` — 0-thickness items draw with the outline width.
    fn line_thickness(&self, actual: i32) -> i32 {
        if actual == 0 {
            return self.settings.base.outline_width as i32;
        }
        actual
    }

    fn color(&self, item: &PcbItem, layer: i32) -> Color4d {
        self.settings.get_color(Some(item), layer)
    }

    // ------------------------------------------------------------------
    // PCB_TRACK
    // ------------------------------------------------------------------

    /// `PCB_PAINTER::renderNetNameForSegment` (pcb_painter.cpp:817-877,
    /// 9.0.2): the netname label(s) along a track/segment — repeated along
    /// long segments, clipped to the viewport, rotated with the segment.
    fn render_net_name_for_segment(
        &self,
        seg_a: Vector2I,
        seg_b: Vector2I,
        seg_width: i32,
        color: Color4d,
        netname: &str,
        gal: &mut dyn Gal,
    ) {
        // When drawing netnames, clip the track to the viewport.
        let screen_size = gal.get_screen_pixel_size();
        let matrix = gal.get_screen_world_matrix();

        let mut viewport = kicad_math::Box2D::default();
        viewport.set_origin(matrix * Vector2D::new(0.0, 0.0));
        viewport.set_end(
            matrix * Vector2D::new(f64::from(screen_size.x), f64::from(screen_size.y)),
        );
        viewport.normalize();

        let Some(plan) = net_name_label_plan(seg_a, seg_b, seg_width, &viewport, netname)
        else {
            return;
        };

        gal.set_is_stroke(true);
        gal.set_is_fill(false);
        gal.set_stroke_color(color);
        gal.set_line_width(plan.pen_width as f32);
        {
            let attrs = &mut gal.state_mut().attributes;
            attrs.bold = false;
            attrs.italic = false;
            attrs.underlined = false;
            attrs.mirrored = false;
            // SetGlyphSize( VECTOR2D( textSize * 0.55, ... ) ) — the GAL
            // setter takes VECTOR2I (truncating cast).
            attrs.size = Vector2I::new(
                (plan.text_size * 0.55) as i32,
                (plan.text_size * 0.55) as i32,
            );
            attrs.halign = kicad_font::GrTextHAlign::Center;
            attrs.valign = kicad_font::GrTextVAlign::Center;
        }

        for position in &plan.positions {
            gal_bitmap_text(gal, netname, *position, plan.orientation);
        }
    }

    fn draw_track(&self, item: &PcbItem, track: &PcbTrack, layer: i32, gal: &mut dyn Gal) {
        let start = v2d(track.start);
        let end = v2d(track.end);
        let mut track_width = track.width;
        let color = self.color(item, layer);

        if is_netname_layer(layer) {
            // if( !pcbconfig() || pcbconfig()->m_Display.m_NetNames < 2 )
            if self.display.net_names_mode < 2 {
                return;
            }

            // NETINFO_LIST::UNCONNECTED == 0.
            if track.connected.net_code <= 0 {
                return;
            }

            let netname =
                pad_display_netname_by_code(&item.ctx.board, track.connected.net_code);
            self.render_net_name_for_segment(
                track.start,
                track.end,
                track.width,
                color,
                &netname,
                gal,
            );
            return;
        } else if is_copper_layer(layer)
            || is_solder_mask_layer(layer)
            || layer == LAYER_LOCKED_ITEM_SHADOW
        {
            let outline_mode = !self.display.track_fill && layer != LAYER_LOCKED_ITEM_SHADOW;

            gal.set_stroke_color(color);
            gal.set_fill_color(color);
            gal.set_is_stroke(outline_mode);
            gal.set_is_fill(!outline_mode);
            gal.set_line_width(self.settings.base.outline_width);

            if is_solder_mask_layer(layer) {
                track_width += track_solder_mask_expansion(&item.ctx.board, track) * 2;
            }

            if layer == LAYER_LOCKED_ITEM_SHADOW {
                track_width += self.locked_shadow_margin;
            }

            gal.draw_segment(start, end, f64::from(track_width));
        }

        // Clearance lines.
        if is_clearance_layer(layer)
            && self.display.track_clearance_mode == SHOW_WITH_VIA_ALWAYS
            && !self.settings.base.is_printing
        {
            // M2: needs GetOwnClearance (DRC engine); clearance layers are
            // invisible in every M1 scenario (SyncLayersVisibility default).
        }
    }

    // ------------------------------------------------------------------
    // PCB_ARC
    // ------------------------------------------------------------------

    fn draw_arc_track(&self, item: &PcbItem, arc: &PcbArc, layer: i32, gal: &mut dyn Gal) {
        // VECTOR2D center( aArc->GetCenter() ) — the *rounded* int centre.
        let center_d = arc_geom::center(arc);
        let center = Vector2D::new(f64::from(kiround(center_d.x)), f64::from(kiround(center_d.y)));
        let mut width = arc.track.width;
        let color = self.color(item, layer);
        let radius = arc_geom::radius(arc);
        let start_angle = arc_geom::arc_angle_start(arc);
        let angle = arc_geom::angle(arc);

        if is_netname_layer(layer) {
            // Arc netnames not drawn (9.0.2 draws none for arcs here).
        } else if is_copper_layer(layer)
            || is_solder_mask_layer(layer)
            || layer == LAYER_LOCKED_ITEM_SHADOW
        {
            let outline_mode = !self.display.track_fill && layer != LAYER_LOCKED_ITEM_SHADOW;

            gal.set_stroke_color(color);
            gal.set_fill_color(color);
            gal.set_is_stroke(outline_mode);
            gal.set_is_fill(!outline_mode);
            gal.set_line_width(self.settings.base.outline_width);

            if is_solder_mask_layer(layer) {
                width += track_solder_mask_expansion(&item.ctx.board, &arc.track) * 2;
            }

            if layer == LAYER_LOCKED_ITEM_SHADOW {
                width += self.locked_shadow_margin;
            }

            gal.draw_arc_segment(
                center,
                radius,
                start_angle,
                angle,
                f64::from(width),
                f64::from(self.max_error),
            );
        }
        // Clearance lines: M2 (see draw_track).
    }

    // ------------------------------------------------------------------
    // PCB_VIA
    // ------------------------------------------------------------------

    fn draw_via(&self, item: &PcbItem, via: &PcbVia, layer: i32, gal: &mut dyn Gal) {
        let ctx = &item.ctx;
        let board = &ctx.board;
        let color = self.color(item, layer);
        let center = v2d(via.track.start);

        if color == COLOR_CLEAR {
            return;
        }

        let copper_layer = if is_via_copper_layer(layer) {
            layer - LAYER_VIA_COPPER_START
        } else {
            layer
        };
        let current_layer = PcbLayerId::from_i32(copper_layer).unwrap_or(PcbLayerId::FCu);

        let (layer_top, layer_bottom) = via.layer_pair();
        let layer_top = layer_top.unwrap_or(PcbLayerId::FCu);
        let layer_bottom = layer_bottom.unwrap_or(PcbLayerId::BCu);

        // Blind/buried vias (and microvias) use different hole rendering.
        let is_blind_buried = matches!(via.via_type, ViaType::Blind | ViaType::Buried)
            || (via.via_type == ViaType::Microvia
                && (layer_top != PcbLayerId::FCu || layer_bottom != PcbLayerId::BCu));

        if is_netname_layer(layer) {
            // Netname / layer-span labels (draw( PCB_VIA* ), 9.0.2). Vias
            // show the netname for any non-zero m_NetNames mode; the
            // layer-span text shows for blind/buried/micro vias regardless.
            let position = center;

            // showNets = m_Display.m_NetNames != 0 && !aVia->GetNetname().empty()
            let full_netname_empty = board
                .net_info
                .net_by_code(via.track.connected.net_code)
                .map(|n| n.net_name.is_empty())
                .unwrap_or(true);
            let show_nets = self.display.net_names_mode != 0 && !full_netname_empty;
            let show_layers = via.via_type != ViaType::Through;

            if !show_nets && !show_layers {
                return;
            }

            let max_size = crate::render_settings::MAX_FONT_SIZE;
            let mut size = f64::from(via.width(current_layer));

            if size > max_size {
                size = max_size;
            }

            gal.save();
            gal.translate(position);

            reset_text_attributes(gal);
            {
                let attrs = &mut gal.state_mut().attributes;
                attrs.halign = kicad_font::GrTextHAlign::Center;
                attrs.valign = kicad_font::GrTextVAlign::Center;
                attrs.bold = false;
                attrs.italic = false;
                attrs.underlined = false;
                attrs.mirrored = false;
            }
            gal.set_stroke_color(self.color(item, layer));
            gal.set_is_stroke(true);
            gal.set_is_fill(false);

            let mut textpos = Vector2D::new(0.0, 0.0);

            let netname = pad_display_netname_by_code(board, via.track.connected.net_code);

            let top_layer_num = copper_layer_number(board, layer_top);
            let bottom_layer_num = copper_layer_number(board, layer_bottom);
            let layer_ids = format!("{top_layer_num}-{bottom_layer_num}");

            let min_char_cnt = if show_layers { 6 } else { 3 };

            let char_cnt = kicad_pcb_plot::brditems_plotter::printable_char_count(&netname);
            let mut tsize = 1.5 * size / f64::from(char_cnt.max(min_char_cnt));
            tsize = tsize.min(size);
            tsize *= 0.75;
            let namesize = Vector2D::new(tsize, tsize);

            if show_layers && show_nets {
                textpos.y += tsize * 1.3 / 2.0;
            }

            gal.state_mut().attributes.size =
                Vector2I::new(namesize.x as i32, namesize.y as i32);
            gal.set_line_width((namesize.x / 10.0) as f32);

            if show_nets {
                gal_bitmap_text(
                    gal,
                    &netname,
                    Vector2I::new(textpos.x as i32, textpos.y as i32),
                    EdaAngle::from_degrees(0.0),
                );
            }

            if show_layers {
                if show_nets {
                    textpos.y -= tsize * 1.3;
                }
                gal_bitmap_text(
                    gal,
                    &layer_ids,
                    Vector2I::new(textpos.x as i32, textpos.y as i32),
                    EdaAngle::from_degrees(0.0),
                );
            }

            gal.restore();
            return;
        }

        let outline_mode = !self.display.via_fill;

        gal.set_stroke_color(color);
        gal.set_fill_color(color);
        gal.set_is_stroke(true);
        gal.set_is_fill(false);

        if outline_mode {
            gal.set_line_width(self.settings.base.outline_width);
        }

        let drill = via_drill_value(board, via);

        if layer == LAYER_VIA_HOLEWALLS {
            let thickness =
                f64::from(self.hole_plating_thickness) * HOLE_WALL_PAINTING_MULTIPLIER;
            let mut radius = f64::from(drill) / 2.0 + thickness;

            if !outline_mode {
                gal.set_line_width(thickness as f32);
                radius -= thickness / 2.0;
            }

            // Underpaint the hole so that there aren't artifacts at its edge.
            gal.set_is_fill(true);

            gal.draw_circle(center, radius);
        } else if layer == LAYER_VIA_HOLES {
            let radius = f64::from(drill) / 2.0;

            gal.set_is_stroke(false);
            gal.set_is_fill(true);

            if is_blind_buried && !self.settings.base.is_printing {
                gal.set_fill_color(self.color(item, layer_top.as_i32()));
                gal.draw_arc(
                    center,
                    radius,
                    EdaAngle::from_degrees(180.0),
                    EdaAngle::from_degrees(180.0),
                );

                gal.set_fill_color(self.color(item, layer_bottom.as_i32()));
                gal.draw_arc(
                    center,
                    radius,
                    EdaAngle::from_degrees(0.0),
                    EdaAngle::from_degrees(180.0),
                );
            } else {
                gal.draw_circle(center, radius);
            }
        } else if (layer == F_MASK && kicad_pcb_plot::item_helpers::via_is_on_layer(board, via, PcbLayerId::FMask))
            || (layer == B_MASK
                && kicad_pcb_plot::item_helpers::via_is_on_layer(board, via, PcbLayerId::BMask))
        {
            let margin = via_solder_mask_expansion(board);

            gal.set_is_fill(true);
            gal.set_is_stroke(false);

            gal.set_line_width(margin as f32);
            gal.draw_circle(
                center,
                f64::from(via.width(current_layer)) / 2.0 + f64::from(margin),
            );
        } else if self.settings.base.is_printing
            || PcbLayerId::from_i32(copper_layer).is_some_and(|l| l.is_copper())
        {
            let annular_width =
                ((f64::from(via.width(current_layer)) - f64::from(drill)) / 2.0) as i32;
            let mut radius = f64::from(via.width(current_layer)) / 2.0;
            let mut draw = false;

            let ItemRef::BoardTrack(track_idx) = item.item_ref else {
                return;
            };

            if self.settings.base.is_printing {
                // print-layer flash check (printing only)
            } else if ctx.via_flash_layer_set(
                track_idx,
                via,
                &(ctx.visible_layers & ctx.enabled_layers),
            ) {
                draw = true;
            }

            if !ctx.via_flash_layer(track_idx, via, current_layer) {
                draw = false;
            }

            if !outline_mode {
                gal.set_line_width(annular_width as f32);
                radius -= f64::from(annular_width) / 2.0;
            }

            if draw {
                gal.draw_circle(center, radius);
            }
        } else if layer == LAYER_LOCKED_ITEM_SHADOW {
            gal.set_line_width(self.locked_shadow_margin as f32);
            gal.draw_circle(
                center,
                f64::from(via.width(current_layer) + self.locked_shadow_margin) / 2.0,
            );
        }

        // Clearance lines: M2 (clearance layers invisible in M1).
    }

    // ------------------------------------------------------------------
    // PAD
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_lines)]
    fn draw_pad(&self, item: &PcbItem, pad: &Pad, layer: i32, gal: &mut dyn Gal) {
        let ctx = &item.ctx;
        let board = &ctx.board;
        let color = self.color(item, layer);
        let copper_layer = if is_pad_copper_layer(layer) {
            layer - LAYER_PAD_COPPER_START
        } else {
            layer
        };
        let pcb_layer = PcbLayerId::from_i32(copper_layer).unwrap_or(PcbLayerId::FCu);

        let ItemRef::FpPad(fp_idx, pad_idx) = item.item_ref else {
            return;
        };
        let key = (fp_idx, pad_idx);

        if is_netname_layer(layer) {
            // Netname / pad-number labels (pcb_painter.cpp draw( PAD* ),
            // 9.0.2). Pads show the netname for m_NetNames modes 1 and 3;
            // the no-connect "x" / free-pad "*" markers are NOT gated by
            // those options.
            let mut netname = String::new();
            let mut pad_number = String::new();

            if self.display.pad_numbers {
                pad_number =
                    kicad_pcb_plot::text_resolver::unescape_string(&pad.number);
            }

            {
                if self.display.net_names_mode == 1 || self.display.net_names_mode == 3 {
                    netname = pad_display_netname(&item.ctx.board, pad);
                }

                if pad.pin_type.contains("no_connect") {
                    netname = "x".to_owned();
                } else if pad_is_free_pad(&item.ctx.board, pad) {
                    netname = "*".to_owned();
                }
            }

            if netname.is_empty() && pad_number.is_empty() {
                return;
            }

            let pad_bbox = crate::bbox::pad_bounding_box(pad);
            let position = pad_bbox.centre();
            let mut padsize = Vector2D::new(
                pad_bbox.get_width() as f64,
                pad_bbox.get_height() as f64,
            );

            // (IsEntered number-box path: needs an entered group — never
            // headless. CUSTOM pad number-box search:)
            if pad.padstack.shape(pcb_layer) == kicad_pcb::padstack::PadShape::Custom {
                for primitive in &pad.padstack.copper_layer(pcb_layer).custom_shapes {
                    if primitive.shape.proxy_item
                        && primitive.shape.shape == ShapeT::Rectangle
                    {
                        // position/padsize from the proxy box.
                        let mut pos = primitive.shape.get_center();
                        kicad_math::trigo::rotate_point(&mut pos, pad.padstack.orientation);
                        // ShapePos( layer )
                        let shape_pos =
                            kicad_connectivity::effective_shape::pad_shape_pos(pad, pcb_layer);
                        let _ = shape_pos;
                        let br = Vector2I::new(
                            primitive.shape.start.x.max(primitive.shape.end.x),
                            primitive.shape.start.y.max(primitive.shape.end.y),
                        );
                        let tl = Vector2I::new(
                            primitive.shape.start.x.min(primitive.shape.end.x),
                            primitive.shape.start.y.min(primitive.shape.end.y),
                        );
                        padsize = Vector2D::new(
                            f64::from((br.x - tl.x).abs()),
                            f64::from((br.y - tl.y).abs()),
                        ) * 0.9;
                        break;
                    }
                }
            } else {
                // Don't let a 45° rotation bloat the bounding box.
                let size = pad.padstack.size(pcb_layer);
                let limit = f64::from(size.x.min(size.y)) * 1.1;

                if padsize.x > limit && padsize.y > limit {
                    padsize.x = limit;
                    padsize.y = limit;
                }
            }

            let max_size = crate::render_settings::MAX_FONT_SIZE;
            let mut size = padsize.y;

            gal.save();
            gal.translate(Vector2D::new(position.x as f64, position.y as f64));

            // Keep the size ratio for the font, but make it smaller.
            if padsize.x < padsize.y * 0.95 {
                gal.rotate(-std::f64::consts::FRAC_PI_2);
                size = padsize.x;
                std::mem::swap(&mut padsize.x, &mut padsize.y);
            }

            if size > max_size {
                size = max_size;
            }

            reset_text_attributes(gal);
            {
                let attrs = &mut gal.state_mut().attributes;
                attrs.halign = kicad_font::GrTextHAlign::Center;
                attrs.valign = kicad_font::GrTextVAlign::Center;
                attrs.bold = false;
                attrs.italic = false;
                attrs.underlined = false;
                attrs.mirrored = false;
            }
            gal.set_stroke_color(self.color(item, layer));
            gal.set_is_stroke(true);
            gal.set_is_fill(false);

            let mut textpos = Vector2I::new(0, 0);
            // int Y_offset_numpad / Y_offset_netname — the C++ truncates
            // the offsets to int here.
            let mut y_offset_numpad: i32 = 0;
            let mut y_offset_netname: i32 = 0;

            if !netname.is_empty() && !pad_number.is_empty() {
                size /= 2.5;
                y_offset_netname = (size / 1.4) as i32;
                y_offset_numpad = (size / 1.7) as i32;
            }

            const XSCALE_FOR_STROKED_FONT: f64 = 0.9;

            if !netname.is_empty() {
                let char_cnt = kicad_pcb_plot::brditems_plotter::printable_char_count(&netname);
                let mut tsize = 1.5 * padsize.x / f64::from((char_cnt + 1).max(5));
                tsize = tsize.min(size);
                tsize *= 0.85;

                let shape = pad.padstack.shape(pcb_layer);
                if shape == kicad_pcb::padstack::PadShape::Circle
                    || shape == kicad_pcb::padstack::PadShape::Oval
                {
                    tsize *= 0.9;
                }

                let namesize = Vector2D::new(tsize * XSCALE_FOR_STROKED_FONT, tsize);
                textpos.y = f64::min(tsize * 1.4, f64::from(y_offset_netname)) as i32;

                gal.state_mut().attributes.size =
                    Vector2I::new(namesize.x as i32, namesize.y as i32);
                gal.set_line_width((namesize.x / 6.0) as f32);
                gal.state_mut().attributes.bold = true;
                gal_bitmap_text(gal, &netname, textpos, EdaAngle::from_degrees(0.0));
            }

            if !pad_number.is_empty() {
                let char_cnt =
                    kicad_pcb_plot::brditems_plotter::printable_char_count(&pad_number);
                let mut tsize = 1.5 * padsize.x / f64::from(char_cnt.max(3));
                tsize = tsize.min(size);
                tsize *= 0.85;
                tsize = tsize.min(size);
                let numsize = Vector2D::new(tsize * XSCALE_FOR_STROKED_FONT, tsize);
                textpos.y = -y_offset_numpad;

                gal.state_mut().attributes.size =
                    Vector2I::new(numsize.x as i32, numsize.y as i32);
                gal.set_line_width((numsize.x / 6.0) as f32);
                gal.state_mut().attributes.bold = true;
                gal_bitmap_text(gal, &pad_number, textpos, EdaAngle::from_degrees(0.0));
            }

            gal.restore();
            return;
        } else if layer == LAYER_PAD_HOLEWALLS {
            gal.set_is_fill(true);
            gal.set_is_stroke(false);

            let mut line_width =
                HOLE_WALL_PAINTING_MULTIPLIER * f64::from(self.hole_plating_thickness);

            // Not too thin (2 px) and not thicker than the pad.
            line_width = line_width.max(2.0 / gal.get_world_scale());
            line_width = line_width.min(f64::from(pad.padstack.size(PcbLayerId::FCu).x) / 2.0);
            line_width = line_width.min(f64::from(pad.padstack.size(PcbLayerId::FCu).y) / 2.0);

            gal.set_fill_color(color);

            let (a, b, slot_width) = pad_hole_segment(pad);
            let hole_size = f64::from(slot_width) + 2.0 * line_width;

            if a == b {
                gal.draw_circle(v2d(a), f64::from(kiround(hole_size / 2.0)));
            } else {
                gal.draw_segment(v2d(a), v2d(b), hole_size);
            }

            return;
        }

        let mut outline_mode = !self.display.pad_fill;

        if self.settings.force_pad_sketch_mode_on {
            outline_mode = true;
        }

        if outline_mode {
            gal.set_is_fill(false);
            gal.set_is_stroke(true);
            gal.set_line_width(self.settings.base.outline_width);
            gal.set_stroke_color(color);
        } else {
            gal.set_is_fill(true);
            gal.set_is_stroke(false);
            gal.set_fill_color(color);
        }

        let mut draw_shape = false;

        if layer == LAYER_PAD_PLATEDHOLES || layer == LAYER_NON_PLATEDHOLES {
            let (a, b, slot_width) = pad_hole_segment(pad);

            if a == b {
                gal.draw_circle(v2d(a), f64::from(slot_width) / 2.0);
            } else {
                gal.draw_segment(v2d(a), v2d(b), f64::from(slot_width));
            }
        } else if self.settings.base.is_printing {
            // print-layer flash check
        } else if (layer < PCB_LAYER_ID_COUNT || is_pad_copper_layer(layer))
            && ctx.pad_flash_layer(key, pad, pcb_layer)
        {
            draw_shape = true;
        }

        if draw_shape {
            let pad_size = pad.padstack.size(pcb_layer);
            let mut margin = Vector2I::new(0, 0);

            match layer {
                F_MASK | B_MASK => {
                    let m = pad_solder_mask_expansion(board, parent_fp_of(item), pad, pcb_layer);
                    margin.x = m;
                    margin.y = m;
                }
                F_PASTE | B_PASTE => {
                    margin = pad_solder_paste_margin(board, parent_fp_of(item), pad, pcb_layer);
                }
                _ => {}
            }

            let mut dummy_pad: Option<Pad> = None;
            let mut simple_shapes = !outline_mode;
            let shapes: Vec<OwnedShape>;

            let pad_shape = pad.padstack.shape(pcb_layer);

            if simple_shapes {
                if (margin.x != margin.y
                    && pad_shape != kicad_pcb::padstack::PadShape::Custom)
                    || (pad_shape == kicad_pcb::padstack::PadShape::Roundrect
                        && (margin.x < 0 || margin.y < 0))
                {
                    // Our algorithms can't handle differential inflation
                    // along separate axes; build an inflated dummy pad.
                    if pad_size.x + 2 * margin.x <= 0 || pad_size.y + 2 * margin.y <= 0 {
                        return;
                    }

                    let mut dummy = pad.clone();
                    let initial_radius =
                        kicad_pcb_plot::item_helpers::pad_round_rect_corner_radius(
                            &dummy, pcb_layer,
                        );

                    let eff = dummy.padstack.effective_layer_for(pcb_layer);
                    dummy.padstack.copper_layer_mut(eff).shape.size =
                        pad_size + margin + margin;

                    if dummy.padstack.shape(pcb_layer)
                        == kicad_pcb::padstack::PadShape::Roundrect
                    {
                        let radius_margin = margin.x.max(margin.y); // < 0
                        kicad_pcb_plot::item_helpers::pad_set_round_rect_corner_radius(
                            &mut dummy,
                            pcb_layer,
                            (initial_radius + radius_margin).max(0),
                        );
                    }

                    dummy_pad = Some(dummy);
                    margin = Vector2I::new(0, 0);
                }

                let effective_pad: &Pad = dummy_pad.as_ref().unwrap_or(pad);
                shapes = crate::pad_shapes::pad_effective_shapes(effective_pad, pcb_layer, self.max_error);

                // No shape on this layer.
                if shapes.is_empty() {
                    return;
                }

                if pad_shape == kicad_pcb::padstack::PadShape::Custom
                    && (margin.x != 0 || margin.y != 0)
                {
                    // Margins on custom pads can't be drawn as shapes.
                    simple_shapes = false;
                }

                for shape in &shapes {
                    if !simple_shapes {
                        break;
                    }
                    match shape {
                        OwnedShape::Segment(_)
                        | OwnedShape::Circle(_)
                        | OwnedShape::Rect(_)
                        | OwnedShape::Simple(_) => {}
                        _ => simple_shapes = false,
                    }
                }
            } else {
                shapes = Vec::new();
            }

            if simple_shapes {
                for shape in &shapes {
                    self.draw_one_simple_shape(shape, margin, gal);
                }
            } else {
                // This is expensive. Avoid if possible.
                let mut poly_set = ShapePolySet::new();
                pad_transform_shape_to_polygon(
                    pad,
                    PcbLayerId::from_i32(layer).unwrap_or(pcb_layer),
                    &mut poly_set,
                    margin.x,
                    self.max_error,
                    ErrorLoc::Inside,
                );
                gal.draw_polygon(&poly_set, false);
            }
        }

        // Clearance lines (the active copper layer's clearance layer is
        // visible; PCB_EDIT_FRAME::SetActiveLayer).
        if is_clearance_layer(layer) && self.display.pad_clearance && !self.settings.base.is_printing
        {
            let clearance_layer = layer - LAYER_CLEARANCE_START;
            let Some(copper_for_clearance) = PcbLayerId::from_i32(clearance_layer) else {
                return;
            };

            let mut color = color;
            if pad.attribute == PadAttrib::Npth {
                color = self.settings.base.get_layer_color(LAYER_NON_PLATEDHOLES);
            }

            gal.set_line_width(self.settings.base.outline_width);
            gal.set_is_stroke(true);
            gal.set_is_fill(false);
            gal.set_stroke_color(color);

            let clearance = ctx.pad_own_clearance(key, copper_for_clearance);

            if ctx.pad_flash_layer(key, pad, copper_for_clearance) && clearance > 0 {
                let shapes = crate::pad_shapes::pad_effective_shapes(pad, pcb_layer, self.max_error);

                if shapes.len() == 1 {
                    if let OwnedShape::Segment(seg) = &shapes[0] {
                        gal.draw_segment(
                            v2d(seg.get_seg().a),
                            v2d(seg.get_seg().b),
                            f64::from(seg.get_width() + 2 * clearance),
                        );
                        return;
                    }
                    if let OwnedShape::Circle(circle) = &shapes[0] {
                        gal.draw_circle(
                            v2d(circle.get_center()),
                            f64::from(circle.get_radius() + clearance),
                        );
                        return;
                    }
                }

                let mut poly_set = ShapePolySet::new();
                pad_transform_shape_to_polygon(
                    pad,
                    copper_for_clearance,
                    &mut poly_set,
                    clearance,
                    self.max_error,
                    ErrorLoc::Inside,
                );

                if poly_set.outline_count() > 0 && poly_set.outline(0).point_count() > 2 {
                    gal.draw_polygon(&poly_set, false);
                }
            } else if pad.has_hole() && clearance > 0 {
                let (a, b, slot_width) = pad_hole_segment(pad);
                gal.draw_segment(v2d(a), v2d(b), f64::from(slot_width + 2 * clearance));
            }
        }
    }

    /// The `drawOneSimpleShape` lambda from `PCB_PAINTER::draw( PAD* )`.
    fn draw_one_simple_shape(&self, shape: &OwnedShape, margin: Vector2I, gal: &mut dyn Gal) {
        match shape {
            OwnedShape::Segment(seg) => {
                let effective_width = seg.get_width() + 2 * margin.x;
                if effective_width > 0 {
                    gal.draw_segment(
                        v2d(seg.get_seg().a),
                        v2d(seg.get_seg().b),
                        f64::from(effective_width),
                    );
                }
            }
            OwnedShape::Circle(circle) => {
                let effective_radius = circle.get_radius() + margin.x;
                if effective_radius > 0 {
                    gal.draw_circle(v2d(circle.get_center()), f64::from(effective_radius));
                }
            }
            OwnedShape::Rect(r) => {
                let pos = r.get_position();
                let size = r.get_size();
                let effective_margin = margin;

                if effective_margin.x < 0 {
                    // A negative margin just produces a smaller rect.
                    let effective_size = size + effective_margin;
                    if effective_size.x > 0 && effective_size.y > 0 {
                        gal.draw_rectangle(v2d(pos - effective_margin), v2d(pos + effective_size));
                    }
                } else if effective_margin.x > 0 {
                    // A positive margin produces a larger rect with rounded
                    // corners.
                    gal.draw_rectangle(v2d(pos), v2d(pos + size));

                    let w = Vector2I::new(size.x, 0);
                    let h = Vector2I::new(0, size.y);
                    let m = f64::from(effective_margin.x * 2);
                    gal.draw_segment(v2d(pos), v2d(pos + w), m);
                    gal.draw_segment(v2d(pos + w), v2d(pos + size), m);
                    gal.draw_segment(v2d(pos + size), v2d(pos + h), m);
                    gal.draw_segment(v2d(pos + h), v2d(pos), m);
                } else {
                    gal.draw_rectangle(v2d(pos), v2d(pos + size));
                }
            }
            OwnedShape::Simple(poly) => {
                if poly.point_count() < 2 {
                    return; // Careful of empty pads.
                }

                if margin.x < 0 {
                    // The poly shape must be deflated.
                    let mut outline = ShapePolySet::new();
                    outline.new_outline();
                    for i in 0..poly.point_count() {
                        outline.append(poly.cpoint(i));
                    }
                    outline.deflate(
                        -margin.x,
                        CornerStrategy::ChamferAllCorners,
                        self.max_error,
                    );
                    gal.draw_polygon(&outline, false);
                } else {
                    let pts: Vec<Vector2D> =
                        poly.vertices().cpoints().iter().map(|p| v2d(*p)).collect();
                    gal.draw_polygon_pointlist(&pts);
                }

                // Rounded margin (using segments) if margin > 0.
                if margin.x > 0 {
                    let n = poly.point_count();
                    for i in 0..n {
                        let a = poly.cpoint(i);
                        let b = poly.cpoint((i + 1) % n);
                        gal.draw_segment(v2d(a), v2d(b), f64::from(margin.x * 2));
                    }
                }
            }
            _ => {} // pre-flighted; unreachable
        }
    }

    // ------------------------------------------------------------------
    // PCB_SHAPE
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_lines)]
    fn draw_shape(&self, item: &PcbItem, shape: &PcbShape, layer: i32, gal: &mut dyn Gal) {
        let es = &shape.shape;
        let color = self.color(item, layer);
        let outline_mode = !self.display.graphics_fill;
        let mut thickness = self.line_thickness(es.stroke.width);
        let mut line_style = es.stroke.line_style;

        if line_style == LineStyle::Default {
            line_style = LineStyle::Solid;
        }

        if is_solder_mask_layer(layer)
            && shape.has_solder_mask
            && is_external_copper_layer(shape.item.layer.as_i32())
        {
            line_style = LineStyle::Solid;
            thickness +=
                kicad_pcb_plot::brditems_plotter::pcb_shape_solder_mask_expansion(
                    &item.ctx.board,
                    shape,
                ) * 2;
        }

        if is_netname_layer(layer) {
            // Net names are shown only in the board editor (m_frameType ==
            // FRAME_PCB_EDITOR — always true for this stack).
            if self.display.net_names_mode < 2 {
                return;
            }

            if shape.connected.net_code <= 0 {
                return;
            }

            let netname =
                pad_display_netname_by_code(&item.ctx.board, shape.connected.net_code);

            if netname.is_empty() {
                return;
            }

            if es.shape == ShapeT::Segment {
                self.render_net_name_for_segment(
                    es.start,
                    es.end,
                    es.stroke.width,
                    color,
                    &netname,
                    gal,
                );
            }

            // (Other shape types: "TODO: Maybe use some of the pad code?")
            return;
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            thickness += self.locked_shadow_margin;
            line_style = LineStyle::Solid;
        }

        if outline_mode {
            gal.set_is_fill(false);
            gal.set_is_stroke(true);
            gal.set_line_width(self.settings.base.outline_width);
        }

        gal.set_fill_color(color);
        gal.set_stroke_color(color);

        let is_solid = line_style == LineStyle::Solid;

        if is_solid || es.is_filled() {
            match es.shape {
                ShapeT::Segment => {
                    if es.proxy_item {
                        // Pad number boxes (custom pad helper lines).
                        let offset = perpendicular_resized(es.end - es.start, thickness / 2);

                        let pts = [
                            es.start + offset,
                            es.start - offset,
                            es.end - offset,
                            es.end + offset,
                        ];

                        gal.set_line_width(self.settings.base.outline_width);
                        gal.draw_line(v2d(pts[0]), v2d(pts[1]));
                        gal.draw_line(v2d(pts[1]), v2d(pts[2]));
                        gal.draw_line(v2d(pts[2]), v2d(pts[3]));
                        gal.draw_line(v2d(pts[3]), v2d(pts[0]));
                        gal.draw_line(v2d((pts[0] + pts[1]) / 2.0), v2d((pts[1] + pts[2]) / 2.0));
                        gal.draw_line(v2d((pts[1] + pts[2]) / 2.0), v2d((pts[2] + pts[3]) / 2.0));
                        gal.draw_line(v2d((pts[2] + pts[3]) / 2.0), v2d((pts[3] + pts[0]) / 2.0));
                        gal.draw_line(v2d((pts[3] + pts[0]) / 2.0), v2d((pts[0] + pts[1]) / 2.0));
                    } else if outline_mode {
                        gal.draw_segment(v2d(es.start), v2d(es.end), f64::from(thickness));
                    } else if is_solid {
                        gal.set_is_fill(true);
                        gal.set_is_stroke(false);
                        gal.draw_segment(v2d(es.start), v2d(es.end), f64::from(thickness));
                    }
                }

                ShapeT::Rectangle => {
                    let pts = rect_corners(es);

                    if es.proxy_item {
                        gal.set_line_width(self.settings.base.outline_width);
                        gal.draw_line(v2d(pts[0]), v2d(pts[1]));
                        gal.draw_line(v2d(pts[1]), v2d(pts[2]));
                        gal.draw_line(v2d(pts[2]), v2d(pts[3]));
                        gal.draw_line(v2d(pts[3]), v2d(pts[0]));
                        gal.draw_line(v2d(pts[0]), v2d(pts[2]));
                        gal.draw_line(v2d(pts[1]), v2d(pts[3]));
                    } else if outline_mode {
                        for i in 0..4 {
                            gal.draw_segment(
                                v2d(pts[i]),
                                v2d(pts[(i + 1) % 4]),
                                f64::from(thickness),
                            );
                        }
                    } else {
                        gal.set_is_fill(true);
                        gal.set_is_stroke(false);

                        if is_solid && thickness > 0 {
                            for i in 0..4 {
                                gal.draw_segment(
                                    v2d(pts[i]),
                                    v2d(pts[(i + 1) % 4]),
                                    f64::from(thickness),
                                );
                            }
                        }

                        if es.is_filled() {
                            let mut poly = ShapePolySet::new();
                            poly.new_outline();
                            for pt in &pts {
                                poly.append(*pt);
                            }

                            if thickness < 0 {
                                poly.inflate(
                                    thickness / 2,
                                    CornerStrategy::RoundAllCorners,
                                    self.max_error,
                                    false,
                                );
                            }

                            gal.draw_polygon(&poly, false);
                        }
                    }
                }

                ShapeT::Arc => {
                    let (start_angle, end_angle) = es.calc_arc_angles();

                    if outline_mode {
                        gal.draw_arc_segment(
                            v2d(es.get_center()),
                            f64::from(es.get_radius()),
                            start_angle,
                            end_angle - start_angle,
                            f64::from(thickness),
                            f64::from(self.max_error),
                        );
                    } else if is_solid {
                        gal.set_is_fill(true);
                        gal.set_is_stroke(false);
                        gal.draw_arc_segment(
                            v2d(es.get_center()),
                            f64::from(es.get_radius()),
                            start_angle,
                            end_angle - start_angle,
                            f64::from(thickness),
                            f64::from(self.max_error),
                        );
                    }
                }

                ShapeT::Circle => {
                    if outline_mode {
                        gal.draw_circle(
                            v2d(es.start),
                            f64::from(es.get_radius() - thickness / 2),
                        );
                        gal.draw_circle(
                            v2d(es.start),
                            f64::from(es.get_radius() + thickness / 2),
                        );
                    } else {
                        gal.set_is_fill(es.is_filled());
                        gal.set_is_stroke(is_solid && thickness > 0);
                        gal.set_line_width(thickness as f32);

                        let mut radius = es.get_radius();

                        if is_solid && thickness > 0 {
                            gal.draw_circle(v2d(es.start), f64::from(radius));
                        } else if es.is_filled() {
                            if thickness < 0 {
                                radius += thickness / 2;
                                radius = radius.max(0);
                            }
                            gal.draw_circle(v2d(es.start), f64::from(radius));
                        }
                    }
                }

                ShapeT::Poly => {
                    let poly = &es.poly;
                    if poly.outline_count() == 0 {
                        return;
                    }

                    if outline_mode {
                        for i in 0..poly.outline_count() {
                            gal.draw_segment_chain_shape(poly.outline(i), f64::from(thickness));
                        }
                    } else {
                        gal.set_is_fill(true);
                        gal.set_is_stroke(false);

                        if is_solid && thickness > 0 {
                            for i in 0..poly.outline_count() {
                                gal.draw_segment_chain_shape(
                                    poly.outline(i),
                                    f64::from(thickness),
                                );
                            }
                        }

                        if es.is_filled() {
                            if thickness < 0 {
                                let mut deflated = poly.clone();
                                deflated.inflate(
                                    thickness / 2,
                                    CornerStrategy::RoundAllCorners,
                                    self.max_error,
                                    false,
                                );
                                gal.draw_polygon(&deflated, false);
                            } else {
                                gal.draw_polygon(poly, false);
                            }
                        }
                    }
                }

                ShapeT::Bezier => {
                    if outline_mode {
                        let pts: Vec<Vector2D> =
                            es.bezier_points.iter().map(|p| v2d(*p)).collect();
                        gal.draw_segment_chain(&pts, f64::from(thickness));
                    } else {
                        gal.set_is_fill(es.is_filled());
                        gal.set_is_stroke(is_solid && thickness > 0);
                        gal.set_line_width(thickness as f32);

                        if es.bezier_points.len() > 2 {
                            let pts: Vec<Vector2D> =
                                es.bezier_points.iter().map(|p| v2d(*p)).collect();
                            gal.draw_polygon_pointlist(&pts);
                        } else {
                            gal.draw_curve(
                                v2d(es.start),
                                v2d(es.bezier_c1),
                                v2d(es.bezier_c2),
                                v2d(es.end),
                                f64::from(self.max_error),
                            );
                        }
                    }
                }

                _ => {}
            }
        }

        if line_style != LineStyle::Solid {
            if !outline_mode {
                gal.set_is_fill(true);
                gal.set_is_stroke(false);
            }

            let dashed_width = self.line_thickness(es.stroke.width);

            for owned in make_effective_shapes(es) {
                stroke_owned_shape(
                    &owned,
                    line_style,
                    dashed_width,
                    self.settings.base.dash_length_ratio,
                    self.settings.base.gap_length_ratio,
                    &mut |a, b| {
                        gal.draw_segment(v2d(a), v2d(b), f64::from(thickness));
                    },
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // PCB_TEXT / PCB_FIELD
    // ------------------------------------------------------------------

    fn draw_text(&self, item: &PcbItem, text: &PcbText, layer: i32, gal: &mut dyn Gal) {
        let parent_fp = item.parent_footprint();
        let resolved = shown_text(&item.ctx.board, parent_fp, &text.text.text);

        if resolved.is_empty() {
            return;
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            let color = self.color(item, layer);

            gal.set_is_fill(true);
            gal.set_is_stroke(true);
            gal.set_fill_color(color);
            gal.set_stroke_color(color);
            gal.set_line_width(self.locked_shadow_margin as f32);

            let mut poly = ShapePolySet::new();
            text_transform_text_to_polyset(
                text,
                0,
                self.max_error,
                ErrorLoc::Outside,
                &mut poly,
            );
            gal.draw_polygon(&poly, false);

            return;
        }

        let metrics = FontMetrics::default_metrics();
        let mut attrs: TextAttributes = text.text.attrs.clone();
        let color = self.color(item, layer);
        let outline_mode = !self.display.text_fill;

        gal.set_stroke_color(color);
        gal.set_fill_color(color);
        attrs.angle = text_draw_rotation(text, parent_fp.is_some());

        if text.item.is_knockout {
            let mut final_poly = ShapePolySet::new();
            text_transform_text_to_polyset(
                text,
                0,
                self.max_error,
                ErrorLoc::Inside,
                &mut final_poly,
            );
            final_poly.fracture(false);

            gal.set_is_stroke(false);
            gal.set_is_fill(true);
            gal.draw_polygon(&final_poly, false);
        } else {
            if outline_mode {
                attrs.stroke_width = self.settings.base.outline_width as i32;
            } else {
                attrs.stroke_width =
                    self.line_thickness(text.text.get_effective_text_pen_width(0));
            }

            // pcb_painter.cpp draw(PCB_TEXT) (9.0.2:2726): on a flipped
            // (mirrored-X) canvas, non-side-specific text is kept readable —
            // its m_Mirrored is toggled and the anchor shifted by the
            // (justify-signed, draw-rotated) text-box width so it stays put.
            // Side-specific text (copper + front/back tech) is left as-is.
            if gal.is_flipped_x() && !Lset::side_specific_mask().test(text.item.layer) {
                let width = eda_text_get_text_box(&text.text, Some(&resolved)).get_width() as i32;
                let mut text_width = Vector2I::new(width, 0);
                match text.text.attrs.halign {
                    kicad_font::GrTextHAlign::Right => text_width.x = -text_width.x,
                    kicad_font::GrTextHAlign::Center => text_width.x = 0,
                    _ => {}
                }
                kicad_math::trigo::rotate_point(&mut text_width, attrs.angle);

                let mut text_pos = text.text.pos;
                if attrs.mirrored {
                    text_pos -= text_width;
                } else {
                    text_pos += text_width;
                }

                attrs.mirrored = !attrs.mirrored;
                stroke_text(gal, &resolved, text_pos, &attrs, metrics);
                return;
            }

            // Outline fonts draw the render cache; the stroke fallback
            // covers stroke fonts and (unreachable on KiCad-written
            // files) stale caches — pcb_painter.cpp draw(PCB_TEXT).
            if let Some(glyphs) = crate::text_draw::render_cache_glyphs(
                text.render_cache.as_ref(),
                &text.text.attrs.font_name,
                &resolved,
                attrs.angle,
            ) {
                gal.set_line_width(attrs.stroke_width as f32);
                let _ = gal.draw_glyphs(&glyphs);
            } else {
                stroke_text(gal, &resolved, text.text.pos, &attrs, metrics);
            }
        }

        // Umbilical line: selected footprint text only.
    }

    // ------------------------------------------------------------------
    // PCB_TEXTBOX / PCB_TABLE
    // ------------------------------------------------------------------

    fn draw_textbox(&self, item: &PcbItem, tb: &PcbTextbox, layer: i32, gal: &mut dyn Gal) {
        let color = self.color(item, layer);
        let thickness = self.line_thickness(tb.shape.shape.stroke.width);
        let mut line_style = tb.shape.shape.stroke.line_style;
        let parent_fp = item.parent_footprint();
        let resolved = textbox_shown_text(&item.ctx.board, parent_fp, tb);

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            gal.set_is_fill(true);
            gal.set_is_stroke(false);
            gal.set_fill_color(color);
            gal.set_stroke_color(color);

            let pts = corners_in_sequence(&tb.shape.shape, tb.text.attrs.angle);
            let line_thickness = (thickness * 3).max(mm_to_iu(0.2));

            let mut dpts: Vec<Vector2D> = pts.iter().map(|p| v2d(*p)).collect();
            dpts.push(v2d(pts[0]));

            gal.set_is_stroke(true);
            gal.set_line_width(line_thickness as f32);
            gal.draw_polygon_pointlist(&dpts);
        }

        gal.set_fill_color(color);
        gal.set_stroke_color(color);
        gal.set_is_fill(true);
        gal.set_is_stroke(false);

        if tb.border_enabled {
            if line_style == LineStyle::Default {
                line_style = LineStyle::Solid;
            }

            if line_style == LineStyle::Solid {
                if thickness > 0 {
                    let pts = corners_in_sequence(&tb.shape.shape, tb.text.attrs.angle);
                    for i in 0..pts.len() {
                        gal.draw_segment(
                            v2d(pts[i]),
                            v2d(pts[(i + 1) % pts.len()]),
                            f64::from(thickness),
                        );
                    }
                }
            } else {
                for owned in make_effective_shapes(&tb.shape.shape) {
                    stroke_owned_shape(
                        &owned,
                        line_style,
                        thickness,
                        self.settings.base.dash_length_ratio,
                        self.settings.base.gap_length_ratio,
                        &mut |a, b| {
                            gal.draw_segment(v2d(a), v2d(b), f64::from(thickness));
                        },
                    );
                }
            }
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            // Thick text on the shadow layer is disabled in the C++ (#if 0).
            return;
        }

        if resolved.is_empty() {
            return;
        }

        let metrics = FontMetrics::default_metrics();
        let mut attrs = tb.text.attrs.clone();
        attrs.stroke_width = self.line_thickness(tb.text.get_effective_text_pen_width(0));

        // pcb_painter.cpp draw(PCB_TEXTBOX) (9.0.2:2893): flipped canvas,
        // non-side-specific textbox toggles m_Mirrored and strokes at the
        // flipped draw position (GetDrawPos(true)).
        if gal.is_flipped_x() && !Lset::side_specific_mask().test(tb.shape.item.layer) {
            attrs.mirrored = !attrs.mirrored;
            stroke_text(gal, &resolved, textbox_draw_pos(tb, true), &attrs, metrics);
            return;
        }

        // Outline fonts draw the render cache — pcb_painter.cpp
        // draw(PCB_TEXTBOX). PCB_TEXTBOX has no GetDrawRotation override,
        // so the cache angle compares against the raw text angle.
        if let Some(glyphs) = crate::text_draw::render_cache_glyphs(
            tb.render_cache.as_ref(),
            &tb.text.attrs.font_name,
            &resolved,
            tb.text.attrs.angle,
        ) {
            gal.set_line_width(attrs.stroke_width as f32);
            let _ = gal.draw_glyphs(&glyphs);
        } else {
            stroke_text(gal, &resolved, textbox_draw_pos(tb, false), &attrs, metrics);
        }
    }

    fn draw_table(&self, item: &PcbItem, table: &PcbTable, layer: i32, gal: &mut dyn Gal) {
        // PCB_PAINTER::draw( PCB_TABLE* ): cells are textboxes, then
        // DrawBorders. Tables are rare; the border callback is ported, the
        // per-cell span checks reduce to "draw all cells" for parsed boards.
        for cell in &table.cells {
            self.draw_textbox_cell(item, &cell.textbox, layer, gal);
        }

        let color = self.color(item, layer);

        for (a, b, width, style) in
            kicad_pcb_plot::brditems_plotter::table_border_strokes(table)
        {
            let line_width = self.line_thickness(width);
            let line_style = style;

            gal.set_is_fill(false);
            gal.set_is_stroke(true);
            gal.set_stroke_color(color);
            gal.set_line_width(line_width as f32);

            if line_style as i32 <= LineStyle::Solid as i32 {
                gal.draw_line(v2d(a), v2d(b));
            } else {
                let seg = OwnedShape::Segment(kicad_math::shape_segment::ShapeSegment::new(
                    a, b, line_width,
                ));
                stroke_owned_shape(
                    &seg,
                    line_style,
                    line_width,
                    self.settings.base.dash_length_ratio,
                    self.settings.base.gap_length_ratio,
                    &mut |sa, sb| {
                        if sa == sb {
                            gal.draw_line(
                                v2d(sa + Vector2I::new(1, 1)),
                                v2d(sb),
                            );
                        } else {
                            gal.draw_line(v2d(sa), v2d(sb));
                        }
                    },
                );
            }
        }
    }

    fn draw_textbox_cell(
        &self,
        item: &PcbItem,
        tb: &PcbTextbox,
        layer: i32,
        gal: &mut dyn Gal,
    ) {
        // Table cells draw like textboxes without borders.
        let color = self.color(item, layer);
        let parent_fp = item.parent_footprint();
        let resolved = textbox_shown_text(&item.ctx.board, parent_fp, tb);

        gal.set_fill_color(color);
        gal.set_stroke_color(color);
        gal.set_is_fill(true);
        gal.set_is_stroke(false);

        if resolved.is_empty() {
            return;
        }

        let metrics = FontMetrics::default_metrics();
        let mut attrs = tb.text.attrs.clone();
        attrs.stroke_width = self.line_thickness(tb.text.get_effective_text_pen_width(0));

        // Table cells go through draw(PCB_TEXTBOX) in the C++, so the
        // outline-font render cache applies here too.
        if let Some(glyphs) = crate::text_draw::render_cache_glyphs(
            tb.render_cache.as_ref(),
            &tb.text.attrs.font_name,
            &resolved,
            tb.text.attrs.angle,
        ) {
            gal.set_line_width(attrs.stroke_width as f32);
            let _ = gal.draw_glyphs(&glyphs);
        } else {
            stroke_text(gal, &resolved, textbox_draw_pos(tb, false), &attrs, metrics);
        }
    }

    // ------------------------------------------------------------------
    // FOOTPRINT / PCB_GROUP
    // ------------------------------------------------------------------

    fn draw_footprint(&self, item: &PcbItem, fp: &Footprint, layer: i32, gal: &mut dyn Gal) {
        if layer == LAYER_ANCHOR {
            let color = self.color(item, layer);

            // Keep the size and width constant, not related to the scale.
            let anchor_size = 5.0 / gal.get_world_scale(); // 5 pixels
            let anchor_thickness = 1.0 / gal.get_world_scale(); // 1 pixel

            gal.set_is_fill(false);
            gal.set_is_stroke(true);
            gal.set_stroke_color(color);
            gal.set_line_width(anchor_thickness as f32);

            let center = v2d(fp.pos);
            gal.draw_line(
                center - Vector2D::new(anchor_size, 0.0),
                center + Vector2D::new(anchor_size, 0.0),
            );
            gal.draw_line(
                center - Vector2D::new(0.0, anchor_size),
                center + Vector2D::new(0.0, anchor_size),
            );
        }

        if layer == LAYER_LOCKED_ITEM_SHADOW {
            let color = self.color(item, layer);

            gal.set_is_fill(true);
            gal.set_is_stroke(false);
            gal.set_fill_color(color);

            let bbox = crate::bbox::footprint_bounding_box(&item.ctx, fp, false);
            let top_left = bbox.get_position();
            let bot_right = bbox.get_end();

            gal.draw_rectangle(v2d(top_left), v2d(bot_right));

            let m = f64::from(self.locked_shadow_margin);
            gal.draw_segment(v2d(top_left), Vector2D::new(f64::from(bot_right.x), f64::from(top_left.y)), m);
            gal.draw_segment(Vector2D::new(f64::from(bot_right.x), f64::from(top_left.y)), v2d(bot_right), m);
            gal.draw_segment(v2d(bot_right), Vector2D::new(f64::from(top_left.x), f64::from(bot_right.y)), m);
            gal.draw_segment(Vector2D::new(f64::from(top_left.x), f64::from(bot_right.y)), v2d(top_left), m);
        }

        // LAYER_CONFLICTS_SHADOW: courtyard conflicts never happen headless.
    }

    // ------------------------------------------------------------------
    // ZONE
    // ------------------------------------------------------------------

    fn draw_zone(&self, item: &PcbItem, zone: &Zone, layer: i32, gal: &mut dyn Gal) {
        // aLayer is either the board copper layer or the virtual
        // ZONE_LAYER_FOR() fill layer.
        let board_layer = if is_zone_fill_layer(layer) {
            layer - LAYER_ZONE_START
        } else {
            layer
        };

        let Some(pcb_layer) = PcbLayerId::from_i32(board_layer) else {
            return;
        };

        if !zone.layer_set.test(pcb_layer) {
            return;
        }

        let color = self.color(item, board_layer);
        let mut display_mode = self.settings.zone_display_mode;

        if zone.is_teardrop_area() {
            display_mode = ZoneDisplayMode::ShowFilled;
        }

        // Draw the outline.
        if !is_zone_fill_layer(layer) {
            let outline = &zone.poly;
            let allow_draw_outline = zone.border_style != ZoneBorderDisplayStyle::InvisibleBorder;

            if allow_draw_outline
                && !self.settings.base.is_printing
                && outline.outline_count() > 0
            {
                gal.set_stroke_color(if color.a > 0.0 {
                    crate::render_settings::with_alpha(color, 1.0)
                } else {
                    color
                });
                gal.set_is_fill(false);
                gal.set_is_stroke(true);
                gal.set_line_width(self.settings.base.outline_width);

                for i in 0..outline.outline_count() {
                    gal.draw_polyline_chain(outline.outline(i));

                    for j in 0..outline.hole_count(i) {
                        gal.draw_polyline_chain(outline.hole(i, j));
                    }
                }

                // Draw hatch lines.
                for seg in zone_hatch::hatch_lines(zone) {
                    gal.draw_line(v2d(seg.0), v2d(seg.1));
                }
            }
        }

        // Draw the filling.
        if is_zone_fill_layer(layer)
            && (display_mode == ZoneDisplayMode::ShowFilled
                || display_mode == ZoneDisplayMode::ShowFractureBorders
                || display_mode == ZoneDisplayMode::ShowTriangulation)
        {
            let Some(poly_set) = zone.filled_polys_list.get(&pcb_layer) else {
                return;
            };

            if poly_set.outline_count() == 0 {
                return;
            }

            gal.set_stroke_color(color);
            gal.set_fill_color(color);
            gal.set_line_width(0.0);

            if display_mode == ZoneDisplayMode::ShowFilled {
                gal.set_is_fill(true);
                gal.set_is_stroke(false);
            } else {
                gal.set_is_fill(false);
                gal.set_is_stroke(true);
            }

            gal.draw_polygon(poly_set, display_mode == ZoneDisplayMode::ShowTriangulation);
        }
    }

    // ------------------------------------------------------------------
    // PCB_DIMENSION_BASE
    // ------------------------------------------------------------------

    fn draw_dimension(
        &self,
        item: &PcbItem,
        dim: &PcbDimensionBase,
        shapes: &[DimShape],
        layer: i32,
        gal: &mut dyn Gal,
    ) {
        let color = self.color(item, layer);

        gal.set_stroke_color(color);
        gal.set_fill_color(color);
        gal.set_is_fill(false);
        gal.set_is_stroke(true);

        let outline_mode = !self.display.graphics_fill;

        if outline_mode {
            gal.set_line_width(self.settings.base.outline_width);
        } else {
            gal.set_line_width(self.line_thickness(dim.line_thickness) as f32);
        }

        for shape in shapes {
            match shape {
                DimShape::Segment(seg) => {
                    gal.draw_line(v2d(seg.a), v2d(seg.b));
                }
                DimShape::Circle(center, radius) => {
                    gal.draw_circle(v2d(*center), f64::from(*radius));
                }
            }
        }

        // Draw text: dimensions store their formatted text in the
        // PCB_TEXT they embed.
        let resolved = shown_text(&item.ctx.board, item.parent_footprint(), &dim.text.text.text);
        let mut attrs = dim.text.text.attrs.clone();

        // pcb_painter.cpp draw(PCB_DIMENSION_BASE) (9.0.2:3300): on a flipped
        // canvas, non-side-specific dimension text just toggles m_Mirrored
        // (no anchor shift — dimension text is centre-justified).
        if gal.is_flipped_x() && !Lset::side_specific_mask().test(dim.text.item.layer) {
            attrs.mirrored = !attrs.mirrored;
        }

        if outline_mode {
            attrs.stroke_width = self.settings.base.outline_width as i32;
        } else {
            attrs.stroke_width =
                self.line_thickness(dim.text.text.get_effective_text_pen_width(0));
        }

        let metrics = FontMetrics::default_metrics();
        stroke_text(gal, &resolved, dim.text.text.pos, &attrs, metrics);
    }

    // ------------------------------------------------------------------
    // PCB_TARGET
    // ------------------------------------------------------------------

    fn draw_target(&self, item: &PcbItem, target: &PcbTarget, gal: &mut dyn Gal) {
        let stroke_color = self.color(item, target.item.layer.as_i32());

        gal.set_line_width(self.line_thickness(target.line_width) as f32);
        gal.set_stroke_color(stroke_color);
        gal.set_is_fill(false);
        gal.set_is_stroke(true);

        gal.save();
        gal.translate(v2d(target.pos));

        let size;
        let radius;

        if target.shape != 0 {
            // shape x
            gal.rotate(std::f64::consts::PI / 4.0);
            size = 2.0 * f64::from(target.size) / 3.0;
            radius = f64::from(target.size) / 2.0;
        } else {
            // shape +
            size = f64::from(target.size) / 2.0;
            radius = f64::from(target.size) / 3.0;
        }

        gal.draw_line(Vector2D::new(-size, 0.0), Vector2D::new(size, 0.0));
        gal.draw_line(Vector2D::new(0.0, -size), Vector2D::new(0.0, size));
        gal.draw_circle(Vector2D::new(0.0, 0.0), radius);

        gal.restore();
    }
}

/// The placement plan of one `renderNetNameForSegment` call: everything the
/// C++ derives before touching the GAL (pcb_painter.cpp:817-877, 9.0.2),
/// exposed as pure data for unit tests.
#[derive(Debug, Clone)]
pub struct NetLabelPlan {
    /// The label rotation (`textOrientation`).
    pub orientation: EdaAngle,
    /// `textSize` = the segment width; the glyph size the GAL receives is
    /// `textSize * 0.55` (truncated to int per axis).
    pub text_size: f64,
    /// `penWidth` = `textSize / 12`.
    pub pen_width: f64,
    /// The repeated label positions, already filtered to the viewport
    /// (`viewport.Contains( textPosition )`).
    pub positions: Vec<Vector2I>,
}

/// The pure math of `renderNetNameForSegment` (9.0.2): `None` when the
/// segment is too short for the name; otherwise the (viewport-filtered)
/// label positions along the segment.
pub fn net_name_label_plan(
    seg_a: Vector2I,
    seg_b: Vector2I,
    seg_width: i32,
    viewport: &kicad_math::Box2D,
    netname: &str,
) -> Option<NetLabelPlan> {
    // int num_char = aNetName.size();
    let num_char = netname.chars().count() as i64;

    // Check if the track is long enough to have a netname displayed.
    let seg_minlength = i64::from(seg_width) * num_char;
    let seg = kicad_math::Seg::new(seg_a, seg_b);

    if seg.squared_length() < seg_minlength * seg_minlength {
        return None;
    }

    let text_size = f64::from(seg_width);
    let pen_width = text_size / 12.0;
    let orientation;
    let mut num_names: i32 = 1;

    let start = seg_a;
    let end = seg_b;
    let seg_v = Vector2D::new(f64::from(end.x - start.x), f64::from(end.y - start.y));
    // SEG::Length() = (B-A).EuclideanNorm() (KiROUND'd hypot).
    let seg_len = f64::from(seg.length());

    if end.y == start.y {
        // horizontal
        orientation = kicad_math::eda_angle::ANGLE_HORIZONTAL;
        num_names = num_names.max(kiround(seg_len / viewport.get_width()));
    } else if end.x == start.x {
        // vertical
        orientation = kicad_math::eda_angle::ANGLE_VERTICAL;
        num_names = num_names.max(kiround(seg_len / viewport.get_height()));
    } else {
        orientation = (-EdaAngle::from_vector2d(seg_v)).normalize90();

        let min_size = viewport.get_width().min(viewport.get_height());
        num_names =
            num_names.max(kiround(seg_len / (std::f64::consts::SQRT_2 * min_size)));
    }

    let divisions = num_names + 1;
    let mut positions = Vec::new();

    for ii in 1..divisions {
        let t = f64::from(ii) / f64::from(divisions);
        // VECTOR2I textPosition = start + segV * t (truncating cast).
        let text_position = Vector2I::new(
            (f64::from(start.x) + seg_v.x * t) as i32,
            (f64::from(start.y) + seg_v.y * t) as i32,
        );

        if viewport.contains(Vector2D::new(
            f64::from(text_position.x),
            f64::from(text_position.y),
        )) {
            positions.push(text_position);
        }
    }

    Some(NetLabelPlan {
        orientation,
        text_size,
        pen_width,
        positions,
    })
}

/// `(aShape->GetEnd() - aShape->GetStart()).Perpendicular().Resize( t/2 )`.
fn perpendicular_resized(v: Vector2I, new_len: i32) -> Vector2I {
    let perp = Vector2I::new(-v.y, v.x);
    let len = (f64::from(perp.x) * f64::from(perp.x) + f64::from(perp.y) * f64::from(perp.y))
        .sqrt();
    if len == 0.0 {
        return Vector2I::new(0, 0);
    }
    Vector2I::new(
        kiround(f64::from(perp.x) * f64::from(new_len) / len),
        kiround(f64::from(perp.y) * f64::from(new_len) / len),
    )
}

/// `EDA_SHAPE::GetRectCorners()` for axis-aligned PCB_SHAPE rectangles.
fn rect_corners(es: &kicad_eda::eda_shape::EdaShape) -> [Vector2I; 4] {
    let tl = Vector2I::new(es.start.x.min(es.end.x), es.start.y.min(es.end.y));
    let br = Vector2I::new(es.start.x.max(es.end.x), es.start.y.max(es.end.y));
    [
        tl,
        Vector2I::new(br.x, tl.y),
        br,
        Vector2I::new(tl.x, br.y),
    ]
}

/// `PCB_SHAPE::MakeEffectiveShapes( true )` subset for stroke dashing —
/// mirrors the private helper in kicad-pcb-plot's brditems_plotter.
fn make_effective_shapes(es: &kicad_eda::eda_shape::EdaShape) -> Vec<OwnedShape> {
    let mut out = Vec::new();

    match es.shape {
        ShapeT::Segment => out.push(OwnedShape::Segment(
            kicad_math::shape_segment::ShapeSegment::new(es.start, es.end, es.stroke.width.max(0)),
        )),
        ShapeT::Rectangle => {
            let pts = rect_corners(es);
            for i in 0..4 {
                out.push(OwnedShape::Segment(
                    kicad_math::shape_segment::ShapeSegment::new(
                        pts[i],
                        pts[(i + 1) % 4],
                        es.stroke.width.max(0),
                    ),
                ));
            }
        }
        ShapeT::Circle => {
            let center = es.get_center();
            let r = es.get_radius();
            let start = Vector2I::new(center.x + r, center.y);
            let mid = Vector2I::new(center.x - r, center.y);
            out.push(OwnedShape::Arc(kicad_math::shape_arc::ShapeArc::from_three_points(
                start,
                mid,
                start,
                es.stroke.width.max(0),
            )));
        }
        ShapeT::Arc => {
            out.push(OwnedShape::Arc(kicad_math::shape_arc::ShapeArc::from_three_points(
                es.start,
                es.get_arc_mid(),
                es.end,
                es.stroke.width.max(0),
            )));
        }
        ShapeT::Poly if es.poly.outline_count() > 0 => {
            let chain = es.poly.outline(0);
            let n = chain.segment_count();
            for i in 0..n {
                let seg = chain.csegment(i);
                out.push(OwnedShape::Segment(
                    kicad_math::shape_segment::ShapeSegment::new(
                        seg.a,
                        seg.b,
                        es.stroke.width.max(0),
                    ),
                ));
            }
        }
        _ => {}
    }

    out
}

/// `BOARD_CONNECTED_ITEM::GetDisplayNetname()` — the unescaped short net
/// name (netname display options are off in M1; full-name mode is an M2
/// concern).
fn pad_display_netname(board: &kicad_pcb::board::Board, pad: &Pad) -> String {
    pad_display_netname_by_code(board, pad.connected.net_code)
}

fn pad_display_netname_by_code(board: &kicad_pcb::board::Board, net_code: i32) -> String {
    board
        .net_info
        .net_by_code(net_code)
        .map(|n| kicad_pcb_plot::text_resolver::unescape_string(n.short_netname()))
        .unwrap_or_default()
}

/// `PAD::IsFreePad()`.
fn pad_is_free_pad(board: &kicad_pcb::board::Board, pad: &Pad) -> bool {
    board
        .net_info
        .net_by_code(pad.connected.net_code)
        .map(|n| n.short_netname().starts_with("unconnected-("))
        .unwrap_or(false)
        && pad.pin_type == "free"
}

/// The via layer number shown in blind/buried labels (1-based from the top).
fn copper_layer_number(board: &kicad_pcb::board::Board, layer: PcbLayerId) -> i32 {
    match layer {
        PcbLayerId::FCu => 1,
        PcbLayerId::BCu => board.copper_layer_count(),
        other => (other.as_i32() - PcbLayerId::BCu.as_i32()) / 2 + 1,
    }
}

/// The pad's effective hole segment (`PAD::GetEffectiveHoleShape`).
fn pad_hole_segment(pad: &Pad) -> (Vector2I, Vector2I, i32) {
    let half_size = Vector2I::new(pad.padstack.drill.size.x / 2, pad.padstack.drill.size.y / 2);
    let half_width;
    let mut half_len = Vector2I::new(0, 0);

    if pad.padstack.drill.shape == kicad_pcb::padstack::PadDrillShape::Circle {
        half_width = half_size.x;
    } else {
        half_width = half_size.x.min(half_size.y);
        half_len = Vector2I::new(half_size.x - half_width, half_size.y - half_width);
    }

    kicad_math::trigo::rotate_point(&mut half_len, pad.padstack.orientation);

    (pad.pos - half_len, pad.pos + half_len, half_width * 2)
}

impl Painter for PcbPainter {
    fn get_settings(&self) -> &RenderSettings {
        &self.settings.base
    }

    fn get_settings_mut(&mut self) -> &mut RenderSettings {
        &mut self.settings.base
    }

    fn get_color(&self, item: Option<&dyn ViewItem>, layer: i32) -> Color4d {
        let pcb_item = item.and_then(|i| i.as_any().downcast_ref::<PcbItem>());
        self.settings.get_color(pcb_item, layer)
    }

    /// `PCB_PAINTER::Draw( const VIEW_ITEM*, int )`.
    fn draw(&mut self, item: &dyn ViewItem, layer: i32, gal: &mut dyn Gal) -> bool {
        let Some(pcb_item) = item.as_any().downcast_ref::<PcbItem>() else {
            return false;
        };

        let ctx: &BoardCtx = &pcb_item.ctx;

        // if( const BOARD* board = item->GetBoard() ) — always true here.
        self.max_error = ctx.max_error;
        self.hole_plating_thickness = hole_plating_thickness();
        self.locked_shadow_margin = ctx.locked_shadow_margin;

        // Footprint-private-layer filtering.
        if let Some(parent) = pcb_item.parent_footprint() {
            if parent.private_layers.count() > 0 {
                let layers = pcb_item.view_get_layers();
                if layers.len() > 1 {
                    if is_pcb_layer(layer)
                        && parent
                            .private_layers
                            .test(PcbLayerId::from_i32(layer).unwrap_or(PcbLayerId::UndefinedLayer))
                    {
                        return false;
                    }
                } else if let Some(single) = layers.first() {
                    if PcbLayerId::from_i32(*single)
                        .map(|l| parent.private_layers.test(l))
                        .unwrap_or(false)
                    {
                        return false;
                    }
                }
            }
        }

        match pcb_item.resolve() {
            ResolvedItem::Track(t) => self.draw_track(pcb_item, t, layer, gal),
            ResolvedItem::TrackArc(a) => self.draw_arc_track(pcb_item, a, layer, gal),
            ResolvedItem::Via(v) => self.draw_via(pcb_item, v, layer, gal),
            ResolvedItem::Pad(p) => self.draw_pad(pcb_item, p, layer, gal),
            ResolvedItem::Shape(s) => self.draw_shape(pcb_item, s, layer, gal),
            ResolvedItem::Field(f) => {
                // PCB_PAINTER::draw( PCB_FIELD* ): only when visible.
                if f.text.text.visible {
                    self.draw_text(pcb_item, &f.text, layer, gal);
                }
            }
            ResolvedItem::Text(t) => self.draw_text(pcb_item, t, layer, gal),
            ResolvedItem::Textbox(tb) => self.draw_textbox(pcb_item, tb, layer, gal),
            ResolvedItem::Table(t) => self.draw_table(pcb_item, t, layer, gal),
            ResolvedItem::Footprint(f) => self.draw_footprint(pcb_item, f, layer, gal),
            ResolvedItem::Group(_) => {
                // draw( PCB_GROUP* ): only when selected/entered.
            }
            ResolvedItem::Zone(z) => self.draw_zone(pcb_item, z, layer, gal),
            ResolvedItem::DimAligned(d) => {
                self.draw_dimension(pcb_item, &d.dim, &dim_aligned_shapes(d), layer, gal)
            }
            ResolvedItem::DimOrthogonal(d) => self.draw_dimension(
                pcb_item,
                &d.aligned.dim,
                &dim_orthogonal_shapes(d),
                layer,
                gal,
            ),
            ResolvedItem::DimRadial(d) => {
                self.draw_dimension(pcb_item, &d.dim, &dim_radial_shapes(d), layer, gal)
            }
            ResolvedItem::DimLeader(d) => {
                self.draw_dimension(pcb_item, &d.dim, &dim_leader_shapes(d), layer, gal)
            }
            ResolvedItem::DimCenter(d) => {
                self.draw_dimension(pcb_item, &d.dim, &dim_center_shapes(d), layer, gal)
            }
            ResolvedItem::Target(t) => self.draw_target(pcb_item, t, gal),
            ResolvedItem::Unsupported => return false,
        }

        // Bounding-box debug drawing (GetDrawBoundingBoxes) not ported.
        true
    }
}

/// keep Lset referenced for signatures above
#[allow(dead_code)]
fn _lset_used(l: Lset) -> Lset {
    l
}

/// keep FillT referenced (documentation of is_filled semantics)
#[allow(dead_code)]
fn _fill_used(f: FillT) -> FillT {
    f
}
