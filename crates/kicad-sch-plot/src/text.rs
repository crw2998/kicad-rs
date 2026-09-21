//! Schematic stroke-text plotting (`EDA_TEXT::GetTextBox` + the per-item
//! `Plot` text passes for `SCH_TEXT`, `SCH_FIELD`, pin name/number text and
//! the label kinds).
//!
//! The font-measurement helpers (`get_text_box`) mirror
//! `common/eda_text.cpp::EDA_TEXT::GetTextBox`; the positioning helpers mirror
//! `eeschema/sch_text.cpp` / `sch_field.cpp` / `sch_pin.cpp`.  All measurement
//! uses the embedded newstroke font via `string_boundary_limits`, so the
//! results are byte-for-byte against `kicad-cli` (which also uses the stroke
//! font headless).

use kicad_eda::EdaText;
use kicad_font::{
    Font, FontMetrics, GrTextHAlign, GrTextVAlign, StrokeFont, TextAttributes, ITALIC_TILT,
};
use kicad_math::eda_angle::{EdaAngle, ANGLE_HORIZONTAL, ANGLE_VERTICAL};
use kicad_math::trigo::{rotate_point, rotate_point_about};
use kicad_math::util::kiround_i32;
use kicad_math::vector2d::Vector2I;
use kicad_math::Box2I;
use kicad_plot::types::{Color4D, PlotData};
use kicad_plot::Plotter;

use crate::render_settings as rs;

/// The embedded newstroke font (the only headless font).
pub fn stroke_font() -> &'static StrokeFont {
    kicad_plot::plotter::default_stroke_font()
}

/// `KIFONT::METRICS::Default()` — interline pitch 1.68.
pub fn metrics() -> &'static FontMetrics {
    FontMetrics::default_metrics()
}

/// `wxStringSplit( text, '\n' )` semantics used throughout the SCH plot path.
pub fn split_lines(text: &str) -> Vec<String> {
    kicad_font::font::wx_string_split(text, '\n')
}

/// `GetInterline( aSettings )` for a stroke-font text of `size_y`.
fn interline(size_y: i32) -> i32 {
    stroke_font().get_interline(size_y as f64, metrics()) as i32
}

/// `EDA_TEXT::GetTextBox( aSettings, aLine )` (`common/eda_text.cpp:775`).
///
/// `text` is the *shown* text (variables already resolved).  `draw_pos` is the
/// `GetDrawPos()` anchor.  Returns the (normalized) bounding box in the same IU
/// frame as `draw_pos`, before any parent transform.
#[allow(clippy::too_many_arguments)]
pub fn get_text_box(
    text: &str,
    draw_pos: Vector2I,
    size: Vector2I,
    thickness: i32,
    bold: bool,
    italic: bool,
    halign: GrTextHAlign,
    valign: GrTextVAlign,
    mirrored: bool,
    multiline_allowed: bool,
    line: i32,
) -> Box2I {
    let font = stroke_font();
    let m = metrics();

    let mut strings: Vec<String> = Vec::new();
    let mut work = text.to_string();

    if multiline_allowed {
        strings = split_lines(text);
        if !strings.is_empty() {
            if line >= 0 && (line as usize) < strings.len() {
                work = strings[line as usize].clone();
            } else {
                work = strings[0].clone();
            }
        }
    }

    let font_size = size;
    let mut extents = font.string_boundary_limits(&work, font_size, thickness, bold, italic, m);

    let mut textsize = Vector2I::new(extents.x, extents.y);
    let mut pos = draw_pos;
    let fudge_factor = kiround_i32(extents.y as f64 * 0.17);

    // font->IsStroke() is always true here.
    textsize.y += fudge_factor;

    if multiline_allowed && line > 0 && (line as usize) < strings.len() {
        pos.y -= kiround_i32(line as f64 * font.get_interline(font_size.y as f64, m));
    }

    let mut overbar_offset = 0;
    if work.contains("~{") {
        overbar_offset = extents.y / 6;
    }

    // Mirror the C++ `int`-based BOX2I arithmetic exactly (origin + size as
    // i32; `BOX2I::Get{Width,Height}` are int there even though the Rust
    // `Box2I` widens to i64).
    let mut org = pos; // bbox origin
    if multiline_allowed && line < 0 && strings.len() > 1 {
        for s in strings.iter().skip(1) {
            extents = font.string_boundary_limits(s, font_size, thickness, bold, italic, m);
            textsize.x = textsize.x.max(extents.x);
        }
        textsize.y += kiround_i32(
            (strings.len() as f64 - 1.0) * font.get_interline(font_size.y as f64, m),
        );
    }

    textsize.y += overbar_offset;

    let mut width = textsize.x;
    let mut height = textsize.y;

    let italic_offset = if italic {
        kiround_i32(font_size.y as f64 * ITALIC_TILT)
    } else {
        0
    };

    match halign {
        GrTextHAlign::Left => {
            if mirrored {
                org.x -= width - italic_offset;
            }
        }
        GrTextHAlign::Center => {
            org.x -= (width - italic_offset) / 2;
        }
        GrTextHAlign::Right => {
            if !mirrored {
                org.x -= width - italic_offset;
            }
        }
        GrTextHAlign::Indeterminate => {}
    }

    match valign {
        GrTextVAlign::Top => {
            org.y -= fudge_factor;
        }
        GrTextVAlign::Center => {
            org.y -= height / 2;
        }
        GrTextVAlign::Bottom => {
            org.y -= height;
            org.y += fudge_factor;
        }
        GrTextVAlign::Indeterminate => {}
    }

    // BOX2I::Normalize: make width/height >= 0 by adjusting the origin.
    if width < 0 {
        org.x += width;
        width = -width;
    }
    if height < 0 {
        org.y += height;
        height = -height;
    }

    Box2I::new(org, kicad_math::vector2d::Vector2L::new(width as i64, height as i64))
}

/// Effective text pen width clamped to `min`, mirroring the schematic items'
/// `max(GetEffectiveTextPenWidth(default), minPenWidth)`.
pub fn eff_pen_width(eda: &EdaText) -> i32 {
    eda.get_effective_text_pen_width(rs::default_pen_width())
        .max(rs::min_pen_width())
}

/// Build a single-line `TextAttributes` for a `PlotText` call.
#[allow(clippy::too_many_arguments)]
pub fn attrs_single(
    size: Vector2I,
    angle: EdaAngle,
    halign: GrTextHAlign,
    valign: GrTextVAlign,
    pen: i32,
    bold: bool,
    italic: bool,
    mirrored: bool,
) -> TextAttributes {
    TextAttributes {
        size,
        angle,
        halign,
        valign,
        stroke_width: pen,
        bold,
        italic,
        mirrored,
        multiline: false,
        ..TextAttributes::default()
    }
}

/// `PLOTTER::PlotText` wrapper — emits one (single-line) text run.
#[allow(clippy::too_many_arguments)]
pub fn plot_one_text(
    plotter: &mut dyn Plotter,
    pos: Vector2I,
    color: Color4D,
    text: &str,
    attrs: &TextAttributes,
) {
    let font: &dyn Font = stroke_font();
    let data: Option<&PlotData> = None;
    plotter.set_current_line_width(attrs.stroke_width, None);
    plotter.plot_text(pos, color, text, attrs, Some(font), metrics(), data);
}

/// `SCH_TEXT::GetSchematicTextOffset` (`sch_text.cpp:124`) — the KiCad-6 fudge.
pub const SCH_TEXT_FUDGE_Y: i32 = -2500;

/// `wxStringSplit` shaped result for multiline rotation layout via
/// `EDA_TEXT::GetLinePositions` (`common/eda_text.cpp:945`).
///
/// `draw_pos` is `GetDrawPos()`, `draw_rotation` the `GetDrawRotation()`.
pub fn line_positions(
    draw_pos: Vector2I,
    draw_rotation: EdaAngle,
    valign: GrTextVAlign,
    size_y: i32,
    line_count: i32,
) -> Vec<Vector2I> {
    let mut pos = draw_pos;
    let mut offset = Vector2I::new(0, interline(size_y));

    if line_count > 1 {
        match valign {
            GrTextVAlign::Top => {}
            GrTextVAlign::Center => pos.y -= (line_count - 1) * offset.y / 2,
            GrTextVAlign::Bottom => pos.y -= (line_count - 1) * offset.y,
            GrTextVAlign::Indeterminate => {}
        }
    }

    rotate_point_about(&mut pos, draw_pos, draw_rotation);
    rotate_point(&mut offset, draw_rotation);

    let mut out = Vec::with_capacity(line_count as usize);
    for _ in 0..line_count {
        out.push(pos);
        pos += offset;
    }
    out
}

// ===========================================================================
// GetShownText: `EDA_TEXT::cacheShownText` applies `UnescapeString`
// (`common/string_utils.cpp:313`) to every EDA_TEXT.  Text-variable
// resolution (`${...}`) remains a documented gap (left verbatim).
// ===========================================================================

/// `UnescapeString` (`common/string_utils.cpp:313`) — `{slash}`/`{colon}`/…
/// escape tokens become their literal characters; `${…}`, `~{…}`, `^{…}`,
/// `_{…}` markup braces are preserved (recursively unescaped inside).
pub fn unescape_string(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let source_len = chars.len();

    // smallest escape string is three characters, shortcut everything else
    if source_len <= 2 {
        return source.to_owned();
    }

    let mut newbuf = String::with_capacity(source_len);
    let mut ch: char = '\0';
    let mut i = 0usize;

    while i < source_len {
        let prev = ch;
        ch = chars[i];

        if ch == '{' {
            let mut token = String::new();
            let mut depth = 1;
            let mut terminated = false;

            i += 1;
            while i < source_len {
                ch = chars[i];

                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                }

                if depth <= 0 {
                    terminated = true;
                    break;
                } else {
                    token.push(ch);
                }

                i += 1;
            }

            if !terminated {
                newbuf.push('{');
                newbuf.push_str(&unescape_string(&token));
            } else if prev == '$' || prev == '~' || prev == '^' || prev == '_' {
                newbuf.push('{');
                newbuf.push_str(&unescape_string(&token));
                newbuf.push('}');
            } else {
                match token.as_str() {
                    "dblquote" => newbuf.push('"'),
                    "quote" => newbuf.push('\''),
                    "lt" => newbuf.push('<'),
                    "gt" => newbuf.push('>'),
                    "backslash" => newbuf.push('\\'),
                    "slash" => newbuf.push('/'),
                    "bar" => newbuf.push('|'),
                    "comma" => newbuf.push(','),
                    "colon" => newbuf.push(':'),
                    "space" => newbuf.push(' '),
                    "dollar" => newbuf.push('$'),
                    "tab" => newbuf.push('\t'),
                    "return" => newbuf.push('\n'),
                    "brace" => newbuf.push('{'),
                    _ => {
                        newbuf.push('{');
                        newbuf.push_str(&unescape_string(&token));
                        newbuf.push('}');
                    }
                }
            }
        } else {
            newbuf.push(ch);
        }

        i += 1;
    }

    newbuf
}

/// `GetShownText`: unescape; `${...}` variable references are left verbatim
/// (documented gap; the verified corpus does not depend on resolution).
pub fn get_shown_text(raw: &str) -> String {
    unescape_string(raw)
}

// ===========================================================================
// SCH_TEXT::Plot (schematic-layer branch) — `eeschema/sch_text.cpp:643`.
// The LAYER_DEVICE (library private text) branch is handled by the symbol
// path; here we cover free schematic text / local labels' base text.
// ===========================================================================

/// `SCH_TEXT::Plot` (non-`LAYER_DEVICE`).  `color` is resolved by the caller
/// (layer or override colour).
pub fn plot_sch_text(
    plotter: &mut dyn Plotter,
    background: bool,
    eda: &EdaText,
    color: Color4D,
    schematic_text_offset: Vector2I,
) {
    if background {
        return;
    }

    let shown = get_shown_text(&eda.text);
    if shown.is_empty() {
        return;
    }

    let pen = eff_pen_width(eda);
    let lines = split_lines(&shown);
    let line_count = lines.len() as i32;

    // GetOffsetToMatchSCH_FIELD is {0,0} for stroke fonts.
    let positions = line_positions(
        eda.pos,
        eda.attrs.angle,
        eda.attrs.valign,
        eda.attrs.size.y,
        line_count,
    );

    let attrs = attrs_single(
        eda.attrs.size,
        eda.attrs.angle,
        eda.attrs.halign,
        eda.attrs.valign,
        pen,
        eda.attrs.bold,
        eda.attrs.italic,
        eda.attrs.mirrored,
    );

    for (i, line) in lines.iter().enumerate() {
        let textpos = positions[i] + schematic_text_offset;
        plot_one_text(plotter, textpos, color, line, &attrs);
    }
}

/// `SCH_FIELD::Plot` for a symbol/lib field (`eeschema/sch_field.cpp:1335`):
/// for a symbol parent the justification is forced CENTER/CENTER and the
/// anchor is the field's bounding-box centre under the parent transform.
///
/// `transform_y1` mirrors `renderSettings->m_Transform.y1` (non-zero swaps the
/// text orientation).  `parent_pos` is `GetParentPosition()` (the symbol
/// origin).  `xf` maps a model point through the symbol transform + offset.
#[allow(clippy::too_many_arguments)]
pub fn plot_symbol_field(
    plotter: &mut dyn Plotter,
    background: bool,
    field: &EdaText,
    visible: bool,
    color: Color4D,
    transform_y1: i32,
    parent_pos: Vector2I,
    sym_transform: &kicad_sch::transform::Transform,
) {
    let shown = get_shown_text(&field.text);
    if (!visible) || shown.is_empty() || background {
        return;
    }

    let mut pen = field
        .get_effective_text_pen_width(rs::default_pen_width())
        .max(rs::min_pen_width());
    // clamp the pen width to be sure the text is readable
    pen = pen.min(field.attrs.size.x.min(field.attrs.size.y) / 4);

    // Calculate the text orientation, according to the symbol orientation/mirror.
    let mut orient = field.attrs.angle;
    if transform_y1 != 0 {
        orient = if orient.is_horizontal() { ANGLE_VERTICAL } else { ANGLE_HORIZONTAL };
    }

    // Symbol field: forced CENTER/CENTER, anchored on the bbox centre.
    let textpos = symbol_field_bbox_centre(field, parent_pos, sym_transform);

    let attrs = attrs_single(
        field.attrs.size,
        orient,
        GrTextHAlign::Center,
        GrTextVAlign::Center,
        pen,
        field.attrs.bold,
        field.attrs.italic,
        false,
    );

    plot_one_text(plotter, textpos, color, &shown, &attrs);
}

/// `SCH_FIELD::GetShownText( aPath, /* aAllowExtraText */ true, … )`
/// (`eeschema/sch_field.cpp:277`) for a **sheet** field.
///
/// Two prefixes exist, and only these two:
///
/// * `sch_field.cpp:282-283` — `GetShownName() << ": " << text` when the field
///   is flagged to show its name.  `GetShownName()` is `GetName()`
///   (`sch_field.cpp:271`), which for a mandatory field is the *canonical*
///   name (`sch_field.cpp:1220-1221`) — i.e. `Sheetname` / `Sheetfile`, not
///   `Sheet` / `File`.
/// * `sch_field.cpp:288-289` — an unconditional `"File: "` on
///   `FIELD_T::SHEET_FILENAME` when the name is *not* shown.
///
/// So a sheet name plots bare unless `show_name` is set (there is no
/// unconditional `"Sheet: "` prefix), while a sheet filename always plots as
/// `File: <filename>`.  9.0.2 (`sch_field.cpp:318-322`) is equivalent: it
/// reaches the same `File:` prefix through an `m_parent->Type() ==
/// SCH_SHEET_T` branch.
///
/// NOTE(kicad parity): `ResolveText` (`${...}` text variables) is the same
/// documented gap as everywhere else in this crate.
pub fn sheet_field_shown_text(field: &kicad_sch::sch_field::SchField) -> String {
    let mut text = get_shown_text(&field.text.text);

    if field.show_name {
        // `GetShownName()`: the generated-field display name, else GetName().
        let name = if field.is_generated_field {
            field.name.trim_start_matches("${").trim_end_matches('}').to_owned()
        } else {
            field.get_canonical_name()
        };

        text = format!("{name}: {text}");
    } else if field.id == kicad_sch::FieldT::SheetFilename {
        text = format!("File: {text}");
    }

    text
}

/// `SCH_FIELD::Plot` (`eeschema/sch_field.cpp:1335`) for a field whose parent
/// is **not** a symbol / lib symbol / global or directive label — i.e. a sheet
/// field.  None of the `m_parent->Type()` branches at `sch_field.cpp:1386-1425`
/// apply, so the field's own position and justification are used verbatim and
/// the text is emitted as a single run (`attrs.m_Multiline = false`,
/// `sch_field.cpp:1432`).
///
/// `shown` is [`sheet_field_shown_text`]; `color` is resolved by the caller
/// (`renderSettings->GetLayerColor( GetLayer() )` with the text-colour
/// override, `sch_field.cpp:1347-1354`).
pub fn plot_sheet_field(
    plotter: &mut dyn Plotter,
    background: bool,
    field: &EdaText,
    visible: bool,
    shown: &str,
    color: Color4D,
) {
    // sch_field.cpp:1343 — hidden / empty / background pass: nothing to plot.
    // (`IsForceVisible` and `m_ShowHiddenFields` are both false headless.)
    if background || !visible || shown.is_empty() {
        return;
    }

    // sch_field.cpp:1349-1369.
    let mut pen = field
        .get_effective_text_pen_width(rs::default_pen_width())
        .max(rs::min_pen_width());
    // "clamp the pen width to be sure the text is readable"
    pen = pen.min(field.attrs.size.x.min(field.attrs.size.y) / 4);

    let attrs = attrs_single(
        field.attrs.size,
        field.attrs.angle,
        field.attrs.halign,
        field.attrs.valign,
        pen,
        field.attrs.bold,
        field.attrs.italic,
        field.attrs.mirrored,
    );

    plot_one_text(plotter, field.pos, color, shown, &attrs);
}

/// `SCH_FIELD::GetBoundingBox().Centre()` for a symbol field
/// (`eeschema/sch_field.cpp:505`).
fn symbol_field_bbox_centre(
    field: &EdaText,
    parent_pos: Vector2I,
    sym_transform: &kicad_sch::transform::Transform,
) -> Vector2I {
    let shown = get_shown_text(&field.text);
    // `GetTextBox( nullptr )` → `GetEffectiveTextPenWidth()` with default
    // pen 0 (falls back to size/8), *not* the schematic default pen width.
    let thickness = field.get_effective_text_pen_width(0);

    // NOTE(kicad parity): the C++ parser stores symbol-field `m_Pos` in the
    // symbol's *inverse-transformed* frame (`SCH_FIELD::SetPosition`,
    // sch_field.cpp) and `GetBoundingBox` re-applies the parent transform.
    // Our model keeps the file's absolute position, so reconstruct the C++
    // in-memory `m_Pos` here before running the same math.
    let mem_pos =
        sym_transform.inverse_transform().transform_coordinate(field.pos - parent_pos) + parent_pos;

    let bbox = get_text_box(
        &shown,
        mem_pos,
        field.attrs.size,
        thickness,
        field.attrs.bold,
        field.attrs.italic,
        field.attrs.halign,
        field.attrs.valign,
        field.attrs.mirrored,
        true, // SCH_FIELD allows multiline
        -1,
    );

    // Position relative to the parent, rotate about the text pos by the field
    // angle, then apply the symbol transform.
    let origin = parent_pos;
    let pos = mem_pos - origin;
    let mut begin = bbox.get_origin() - origin;
    let mut end = bbox.get_end() - origin;
    rotate_point_about(&mut begin, pos, field.attrs.angle);
    rotate_point_about(&mut end, pos, field.attrs.angle);

    let begin = sym_transform.transform_coordinate(begin);
    let end = sym_transform.transform_coordinate(end);

    let mut out = Box2I::new(begin, kicad_math::vector2d::Vector2L::new(0, 0));
    out.set_end(end);
    out.move_by(origin);
    out.normalize();
    let c = out.centre();
    Vector2I::new(c.x, c.y)
}

// ===========================================================================
// SCH_PIN::PlotPinTexts — `eeschema/sch_pin.cpp:965`.
//
// The master `plotMultiLineWithBraces` helper degrades to a single centred
// number unless the number is bracketed-and-multiline (a master stacked-pin
// feature 9.0.2 does not have).  For the oracle (9.0.2) path we always take the
// plain centred branch; stacked-pin braces are a documented master-only gap.
// ===========================================================================

/// `PIN_TEXT_MARGIN` (`sch_pin.cpp:93`) = 4 mils.
const PIN_TEXT_MARGIN_MILS: i32 = 4;

/// Orientation as resolved by `PinDrawOrient` (already transform-applied).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PinTextOrient {
    Left,
    Right,
    Up,
    Down,
}

/// `SCH_PIN::PlotPinTexts` (`sch_pin.cpp:965`).  `pin_pos` is the screen pin
/// position (transform + offset already applied); `length` the pin length;
/// `text_inside` = `LIB_SYMBOL::GetPinNameOffset()` (0 → names above the line);
/// `draw_num`/`draw_name` the symbol show flags.
#[allow(clippy::too_many_arguments)]
pub fn plot_pin_texts(
    plotter: &mut dyn Plotter,
    pin_pos: Vector2I,
    orient: PinTextOrient,
    length: i32,
    text_inside: i32,
    mut draw_num: bool,
    mut draw_name: bool,
    name: &str,
    number: &str,
    name_size: i32,
    num_size: i32,
    name_color: Color4D,
    num_color: Color4D,
) {
    use kicad_core::base_units::SCH_IU_SCALE;

    let name = get_shown_text(name);
    let number = get_shown_text(number);

    if name.is_empty() || name_size == 0 {
        draw_name = false;
    }
    if number.is_empty() || num_size == 0 {
        draw_num = false;
    }
    if !draw_num && !draw_name {
        return;
    }

    let name_pen = rs::default_pen_width();
    let num_pen = rs::default_pen_width();
    let margin = SCH_IU_SCALE.mils_to_iu(PIN_TEXT_MARGIN_MILS);
    let name_offset = margin + name_pen;
    let num_offset = margin + num_pen;

    let (mut x1, mut y1) = (pin_pos.x, pin_pos.y);
    match orient {
        PinTextOrient::Up => y1 -= length,
        PinTextOrient::Down => y1 += length,
        PinTextOrient::Left => x1 -= length,
        PinTextOrient::Right => x1 += length,
    }

    let simple = |plotter: &mut dyn Plotter,
                      x: i32,
                      y: i32,
                      angle: EdaAngle,
                      h: GrTextHAlign,
                      v: GrTextVAlign,
                      txt: &str,
                      size: i32,
                      pen: i32,
                      col: Color4D| {
        let attrs = attrs_single(
            Vector2I::new(size, size),
            angle,
            h,
            v,
            pen,
            false,
            false,
            false,
        );
        plot_one_text(plotter, Vector2I::new(x, y), col, txt, &attrs);
    };

    let horiz = matches!(orient, PinTextOrient::Left | PinTextOrient::Right);

    if text_inside != 0 {
        if horiz {
            if draw_name {
                if orient == PinTextOrient::Right {
                    simple(plotter, x1 + text_inside, y1, ANGLE_HORIZONTAL,
                           GrTextHAlign::Left, GrTextVAlign::Center, &name, name_size, name_pen, name_color);
                } else {
                    simple(plotter, x1 - text_inside, y1, ANGLE_HORIZONTAL,
                           GrTextHAlign::Right, GrTextVAlign::Center, &name, name_size, name_pen, name_color);
                }
            }
            if draw_num {
                simple(plotter, (x1 + pin_pos.x) / 2, y1 - num_offset, ANGLE_HORIZONTAL,
                       GrTextHAlign::Center, GrTextVAlign::Bottom, &number, num_size, num_pen, num_color);
            }
        } else if orient == PinTextOrient::Down {
            if draw_name {
                simple(plotter, x1, y1 + text_inside, ANGLE_VERTICAL,
                       GrTextHAlign::Right, GrTextVAlign::Center, &name, name_size, name_pen, name_color);
            }
            if draw_num {
                simple(plotter, x1 - num_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
                       GrTextHAlign::Center, GrTextVAlign::Bottom, &number, num_size, num_pen, num_color);
            }
        } else {
            // PIN_UP
            if draw_name {
                simple(plotter, x1, y1 - text_inside, ANGLE_VERTICAL,
                       GrTextHAlign::Left, GrTextVAlign::Center, &name, name_size, name_pen, name_color);
            }
            if draw_num {
                simple(plotter, x1 - num_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
                       GrTextHAlign::Center, GrTextVAlign::Bottom, &number, num_size, num_pen, num_color);
            }
        }
    } else if horiz {
        if draw_name && draw_num {
            simple(plotter, (x1 + pin_pos.x) / 2, y1 - name_offset, ANGLE_HORIZONTAL,
                   GrTextHAlign::Center, GrTextVAlign::Bottom, &name, name_size, name_pen, name_color);
            simple(plotter, (x1 + pin_pos.x) / 2, y1 + num_offset, ANGLE_HORIZONTAL,
                   GrTextHAlign::Center, GrTextVAlign::Top, &number, num_size, num_pen, num_color);
        } else if draw_name {
            simple(plotter, (x1 + pin_pos.x) / 2, y1 - name_offset, ANGLE_HORIZONTAL,
                   GrTextHAlign::Center, GrTextVAlign::Bottom, &name, name_size, name_pen, name_color);
        } else if draw_num {
            simple(plotter, (x1 + pin_pos.x) / 2, y1 - name_offset, ANGLE_HORIZONTAL,
                   GrTextHAlign::Center, GrTextVAlign::Bottom, &number, num_size, num_pen, num_color);
        }
    } else if draw_name && draw_num {
        simple(plotter, x1 - name_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
               GrTextHAlign::Center, GrTextVAlign::Bottom, &name, name_size, name_pen, name_color);
        simple(plotter, x1 + num_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
               GrTextHAlign::Center, GrTextVAlign::Top, &number, num_size, num_pen, num_color);
    } else if draw_name {
        simple(plotter, x1 - name_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
               GrTextHAlign::Center, GrTextVAlign::Bottom, &name, name_size, name_pen, name_color);
    } else if draw_num {
        simple(plotter, x1 - num_offset, (y1 + pin_pos.y) / 2, ANGLE_VERTICAL,
               GrTextHAlign::Center, GrTextVAlign::Bottom, &number, num_size, num_pen, num_color);
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use kicad_core::base_units::SCH_IU_SCALE;

    /// `EDA_TEXT::GetTextBox` for a left/top single-line text: the box origin is
    /// the draw position and the height includes the 0.17 stroke fudge factor
    /// (`common/eda_text.cpp:775`).
    #[test]
    fn text_box_left_top_anchor() {
        let size = Vector2I::new(SCH_IU_SCALE.mils_to_iu(50), SCH_IU_SCALE.mils_to_iu(50));
        let bbox = get_text_box(
            "A",
            Vector2I::new(0, 0),
            size,
            0,
            false,
            false,
            GrTextHAlign::Left,
            GrTextVAlign::Top,
            false,
            false,
            -1,
        );
        // Left/Top, non-mirrored: origin == draw pos, after the Top fudge shift.
        assert!(bbox.get_width() > 0);
        assert!(bbox.get_height() > size.y as i64); // includes fudge factor
    }

    /// Centre/centre keeps the box centred on the draw position in X (up to the
    /// italic offset, which is 0 here) and Y.
    #[test]
    fn text_box_center_is_symmetric() {
        let size = Vector2I::new(SCH_IU_SCALE.mils_to_iu(50), SCH_IU_SCALE.mils_to_iu(50));
        let bbox = get_text_box(
            "AB",
            Vector2I::new(1000, 2000),
            size,
            0,
            false,
            false,
            GrTextHAlign::Center,
            GrTextVAlign::Center,
            false,
            false,
            -1,
        );
        let c = bbox.centre();
        assert_eq!(c.x as i32, 1000);
        assert_eq!(c.y as i32, 2000);
    }

    /// `EDA_TEXT::GetLinePositions` (`common/eda_text.cpp:945`): a single line
    /// is positioned exactly at `draw_pos`; a 3-line centre-justified block is
    /// shifted up by one interline (round trip about the centre).
    #[test]
    fn line_positions_single_and_multi() {
        let single = line_positions(
            Vector2I::new(100, 200),
            ANGLE_HORIZONTAL,
            GrTextVAlign::Center,
            SCH_IU_SCALE.mils_to_iu(50),
            1,
        );
        assert_eq!(single, vec![Vector2I::new(100, 200)]);

        let multi = line_positions(
            Vector2I::new(0, 0),
            ANGLE_HORIZONTAL,
            GrTextVAlign::Center,
            SCH_IU_SCALE.mils_to_iu(50),
            3,
        );
        assert_eq!(multi.len(), 3);
        // Centre-justified 3-line block: first line above, last below, symmetric.
        assert_eq!(multi[0].y, -multi[2].y);
        assert_eq!(multi[1].y, 0);
    }
}
