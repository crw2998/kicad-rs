//! The schematic-item parsers of `SCH_IO_KICAD_SEXPR_PARSER`
//! (`sch_io_kicad_sexpr_parser.cpp:2346-5455`): fields, sheet pins,
//! junctions, no-connects, bus entries, lines, shapes, rule areas, text,
//! labels, text boxes and tables.

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::EdaText;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::layer_ids::SchLayerId;
use crate::sch_bus_entry::{BusEntryKind, SchBusEntry};
use crate::sch_field::{
    is_netclass_label_field_name, FieldParentKind, SchField,
};
use crate::sch_item::AutoplaceAlgo;
use crate::sch_junction::SchJunction;
use crate::sch_label::{
    LabelFlagShape, SchDirectiveLabel, SchGlobalLabel, SchHierLabel, SchLabel, SpinStyle,
};
use crate::sch_line::SchLine;
use crate::sch_no_connect::SchNoConnect;
use crate::sch_rule_area::SchRuleArea;
use crate::sch_screen::SchItem;
use crate::sch_shape::SchShape;
use crate::sch_sheet::SchSheet;
use crate::sch_sheet_pin::{SchSheetPin, SheetSide};
use crate::sch_table::{SchTable, SchTableCell};
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;
use crate::template_fieldnames::{
    get_canonical_field_name, FieldT, GLOBALLABEL_MANDATORY_FIELDS, MANDATORY_FIELDS,
    SHEET_MANDATORY_FIELDS,
};

use super::lib_symbol::{add_poly_point, set_corner_radius, set_shape_position};
use super::{default_stroke, degrees, kw, SchIoKicadSexprParser, K};

/// Which kind of item owns the field being parsed — stands in for the C++
/// `aParent->Type()` checks in `parseSchField`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchFieldParent {
    Symbol,
    Sheet,
    GlobalLabel,
    /// Any other `SCH_LABEL_BASE` (label, hierarchical label, directive).
    OtherLabel,
}

/// `fixupSchFillMode( SCH_SHAPE* )` (`sch_io_kicad_sexpr_parser.cpp:4284`).
pub(crate) fn fixup_sch_fill_mode(shape: &mut SchShape) {
    if shape.shape.fill == FillT::FilledShape {
        shape.shape.fill_color = shape.shape.stroke.color;
        shape.shape.fill = FillT::FilledWithColor;
    }
}

impl SchIoKicadSexprParser<'_> {
    /// `parseSchField( SCH_ITEM* aParent )`
    /// (`sch_io_kicad_sexpr_parser.cpp:2346`).
    ///
    /// `next_user_ordinal` is the parent's `GetNextFieldOrdinal()` (the C++
    /// `SCH_FIELD` ctor pulls it through the parent pointer).
    pub(crate) fn parse_sch_field(
        &mut self,
        parent: SchFieldParent,
        next_user_ordinal: i32,
    ) -> Result<SchField, Error> {
        let mut is_private = false;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            is_private = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid property name"));
        }

        let mut name = self.from_utf8();

        if name.is_empty() {
            return Err(self.parse_error("Empty property name"));
        }

        // Normalise legacy/cross-locale directive-label net class field
        // names to the canonical "Netclass" token as early as possible.
        // See issue #24403.
        let is_label_parent =
            matches!(parent, SchFieldParent::GlobalLabel | SchFieldParent::OtherLabel);

        if is_label_parent && is_netclass_label_field_name(&name) {
            name = "Netclass".to_owned();
        }

        let token = self.next_tok()?;

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid property value"));
        }

        // Empty property values are valid.
        let value = if self.required_version < 20250318 && self.cur_text() == "~" {
            String::new()
        } else {
            self.from_utf8()
        };

        let mut field_id = FieldT::User;

        // Correctly set the ID based on canonical (untranslated) field name.
        match parent {
            SchFieldParent::Symbol => {
                for id in MANDATORY_FIELDS {
                    if name.eq_ignore_ascii_case(&get_canonical_field_name(id)) {
                        field_id = id;
                        break;
                    }
                }
            }
            SchFieldParent::Sheet => {
                field_id = FieldT::SheetUser; // The default id for user fields.

                for id in SHEET_MANDATORY_FIELDS {
                    if name.eq_ignore_ascii_case(&get_canonical_field_name(id)) {
                        field_id = id;
                        break;
                    }
                }

                // Legacy support for old field names.
                if name.eq_ignore_ascii_case("Sheet name") {
                    field_id = FieldT::SheetName;
                } else if name.eq_ignore_ascii_case("Sheet file") {
                    field_id = FieldT::SheetFilename;
                }
            }
            SchFieldParent::GlobalLabel => {
                for id in GLOBALLABEL_MANDATORY_FIELDS {
                    if name.eq_ignore_ascii_case(&get_canonical_field_name(id)) {
                        field_id = id;
                        break;
                    }
                }

                // Legacy support for old field names.
                if name.eq_ignore_ascii_case("Intersheet References") {
                    field_id = FieldT::IntersheetRefs;
                }
            }
            SchFieldParent::OtherLabel => {}
        }

        let parent_kind = match parent {
            SchFieldParent::Symbol => FieldParentKind::Symbol,
            SchFieldParent::Sheet => FieldParentKind::Sheet,
            SchFieldParent::GlobalLabel | SchFieldParent::OtherLabel => FieldParentKind::Label,
        };

        let mut field = SchField::new(parent_kind, field_id, &name);
        field.set_text(&value);

        // SCH_FIELD ctor ordinal assignment (`sch_field.cpp:155`).
        if field_id == FieldT::User {
            field.ordinal = next_user_ordinal;
        }

        if field_id == FieldT::User {
            field.common.private = is_private;
        }

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Id) => {
                    // Legacy token; ignore.
                    self.parse_int("field ID")?;
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    field.text.pos = self.parse_xy(false)?;
                    field.text.attrs.angle = degrees(self.parse_double("text angle")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Hide) => {
                    field.text.visible = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let is_value = field.id == FieldT::Value;
                    let mut text = std::mem::replace(&mut field.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut text, is_value, true)?;
                    field.text = text;
                }
                Token::Keyword(K::ShowName) => {
                    field.show_name = self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::DoNotAutoplace) => {
                    field.allow_autoplace = !self.parse_maybe_absent_bool(true)?;
                }
                _ => {
                    return Err(
                        self.expecting("id, at, hide, show_name, do_not_autoplace or effects")
                    )
                }
            }
        }

        Ok(field)
    }

    /// `parseSchSheetPin( SCH_SHEET* )` (`sch_io_kicad_sexpr_parser.cpp:2506`).
    pub(crate) fn parse_sch_sheet_pin(&mut self, sheet: &SchSheet) -> Result<SchSheetPin, Error> {
        let token = self.next_tok()?;

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid sheet pin name"));
        }

        let name = self.from_utf8();

        if name.is_empty() {
            return Err(self.parse_error("Empty sheet pin name"));
        }

        // `std::make_unique<SCH_SHEET_PIN>( aSheet, VECTOR2I( 0, 0 ), name )`
        // — the bare ctor, whose side is the parent sheet's orientation
        // default (`sch_sheet_pin.cpp:56`).  The `(at …)` clause below
        // replaces it.
        let mut pin =
            SchSheetPin::with_default_side(sheet.pos, sheet.size, Vector2I::new(0, 0), &name);

        match self.next_tok()? {
            Token::Keyword(K::Input) => pin.label.shape = LabelFlagShape::Input,
            Token::Keyword(K::Output) => pin.label.shape = LabelFlagShape::Output,
            Token::Keyword(K::Bidirectional) => pin.label.shape = LabelFlagShape::Bidi,
            Token::Keyword(K::TriState) => pin.label.shape = LabelFlagShape::Tristate,
            Token::Keyword(K::Passive) => pin.label.shape = LabelFlagShape::Unspecified,
            _ => {
                return Err(self.expecting("input, output, bidirectional, tri_state, or passive"))
            }
        }

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    // `sheetPin->SetPosition( parseXY() )` — SCH_SHEET_PIN
                    // overrides `SetPosition` with `ConstrainOnEdge( aPos,
                    // true )` (`sch_sheet_pin.h:199`), which snaps the pin to
                    // the sheet outline and derives the edge from the
                    // position.  The angle below then re-applies the stored
                    // edge.
                    let pos = self.parse_xy(false)?;
                    pin.set_position(pos, sheet.pos, sheet.size);

                    let angle = self.parse_double("sheet pin angle (side)")?;

                    if angle == 0.0 {
                        pin.set_side(SheetSide::Right, sheet.pos, sheet.size);
                    } else if angle == 90.0 {
                        pin.set_side(SheetSide::Top, sheet.pos, sheet.size);
                    } else if angle == 180.0 {
                        pin.set_side(SheetSide::Left, sheet.pos, sheet.size);
                    } else if angle == 270.0 {
                        pin.set_side(SheetSide::Bottom, sheet.pos, sheet.size);
                    } else {
                        return Err(self.expecting("0, 90, 180, or 270"));
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let mut text = std::mem::replace(
                        &mut pin.label.text.text,
                        EdaText::new(&SCH_IU_SCALE),
                    );
                    self.parse_eda_text(&mut text, true, true)?;
                    pin.label.text.text = text;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    pin.label.text.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, uuid or effects")),
            }
        }

        Ok(pin)
    }

    /// `parseJunction()` (`sch_io_kicad_sexpr_parser.cpp:4122`).
    pub(crate) fn parse_junction(&mut self) -> Result<SchJunction, Error> {
        let mut junction = SchJunction::default();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    junction.pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Diameter) => {
                    junction.diameter = self.parse_internal_units("junction diameter")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Color) => {
                    junction.color = self.parse_rgba()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    junction.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    junction.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, diameter, color, uuid or locked")),
            }
        }

        Ok(junction)
    }

    /// `parseNoConnect()` (`sch_io_kicad_sexpr_parser.cpp:4183`).
    pub(crate) fn parse_no_connect(&mut self) -> Result<SchNoConnect, Error> {
        let mut no_connect = SchNoConnect::default();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    no_connect.pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    no_connect.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    no_connect.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, uuid or locked")),
            }
        }

        Ok(no_connect)
    }

    /// `parseBusEntry()` (`sch_io_kicad_sexpr_parser.cpp:4225`) — always a
    /// `SCH_BUS_WIRE_ENTRY`.
    pub(crate) fn parse_bus_entry(&mut self) -> Result<SchBusEntry, Error> {
        let mut stroke = default_stroke();
        let mut bus_entry = SchBusEntry::new(BusEntryKind::WireToBus, Vector2I::new(0, 0), false);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    bus_entry.pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Size) => {
                    let x = self.parse_internal_units("bus entry height")?;
                    let y = self.parse_internal_units("bus entry width")?;
                    bus_entry.size = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    bus_entry.stroke = stroke;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    bus_entry.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    bus_entry.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, size, uuid, stroke or locked")),
            }
        }

        Ok(bus_entry)
    }

    /// `parseLine()` (`sch_io_kicad_sexpr_parser.cpp:4365`).
    pub(crate) fn parse_line(&mut self) -> Result<SchLine, Error> {
        let layer = match self.cur_tok() {
            Token::Keyword(K::Polyline) => SchLayerId::Notes,
            Token::Keyword(K::Wire) => SchLayerId::Wire,
            Token::Keyword(K::Bus) => SchLayerId::Bus,
            _ => {
                return Err(self.parse_error(format!(
                    "Cannot parse {} as a line.",
                    self.cur_tok().text()
                )))
            }
        };

        let mut stroke = default_stroke();
        let mut line = SchLine::new(Vector2I::new(0, 0), layer);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Pts) => {
                    self.need_left()?;

                    if self.next_tok()? != kw(K::Xy) {
                        return Err(self.expecting("xy"));
                    }

                    line.start = self.parse_xy(false)?;
                    self.need_right()?;
                    self.need_left()?;

                    if self.next_tok()? != kw(K::Xy) {
                        return Err(self.expecting("xy"));
                    }

                    line.end = self.parse_xy(false)?;
                    self.need_right()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    line.stroke = stroke;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    line.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    line.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("pts, uuid, stroke or locked")),
            }
        }

        Ok(line)
    }

    /// `parseSchPolyLine()` (`sch_io_kicad_sexpr_parser.cpp:4294`).
    pub(crate) fn parse_sch_poly_line(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut polyline = SchShape::new(ShapeT::Poly, SchLayerId::Notes, 0, FillT::NoFill);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Pts) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    if self.next_tok()? != kw(K::Xy) {
                        return Err(self.expecting("xy"));
                    }

                    let pt = self.parse_xy(false)?;
                    add_poly_point(&mut polyline, pt);

                    self.need_right()?;
                },
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;

                    // In 6.0, the default schematic line style was Dashed.
                    if self.required_version <= 20211123
                        && stroke.line_style == kicad_eda::LineStyle::Default
                    {
                        stroke.line_style = kicad_eda::LineStyle::Dash;
                    }

                    polyline.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    polyline.shape.fill = fill.fill_type;
                    polyline.shape.fill_color = fill.color;
                    fixup_sch_fill_mode(&mut polyline);
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    polyline.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    polyline.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("pts, uuid, stroke, fill or locked")),
            }
        }

        Ok(polyline)
    }

    /// `parseSchArc()` (`sch_io_kicad_sexpr_parser.cpp:4439`).
    pub(crate) fn parse_sch_arc(&mut self) -> Result<SchShape, Error> {
        let mut start_point = Vector2I::new(0, 0);
        let mut mid_point = Vector2I::new(0, 0);
        let mut end_point = Vector2I::new(0, 0);
        let mut stroke = default_stroke();
        let mut arc = SchShape::new(ShapeT::Arc, SchLayerId::Notes, 0, FillT::NoFill);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Start) => {
                    start_point = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Mid) => {
                    mid_point = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::End) => {
                    end_point = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    arc.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    arc.shape.fill = fill.fill_type;
                    arc.shape.fill_color = fill.color;
                    fixup_sch_fill_mode(&mut arc);
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    arc.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    arc.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("start, mid, end, stroke, fill, uuid or locked")),
            }
        }

        arc.shape.set_arc_geometry(start_point, mid_point, end_point);

        Ok(arc)
    }

    /// `parseSchCircle()` (`sch_io_kicad_sexpr_parser.cpp:4510`).
    pub(crate) fn parse_sch_circle(&mut self) -> Result<SchShape, Error> {
        let mut center = Vector2I::new(0, 0);
        let mut radius = 0;
        let mut stroke = default_stroke();
        let mut circle = SchShape::new(ShapeT::Circle, SchLayerId::Notes, 0, FillT::NoFill);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Center) => {
                    center = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Radius) => {
                    radius = self.parse_internal_units("radius length")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    circle.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    circle.shape.fill = fill.fill_type;
                    circle.shape.fill_color = fill.color;
                    fixup_sch_fill_mode(&mut circle);
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    circle.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    circle.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("center, radius, stroke, fill, uuid or locked")),
            }
        }

        circle.shape.start = center;
        circle.shape.end = Vector2I::new(center.x + radius, center.y);

        Ok(circle)
    }

    /// `parseSchRectangle()` (`sch_io_kicad_sexpr_parser.cpp:4576`).
    pub(crate) fn parse_sch_rectangle(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut rectangle = SchShape::new(ShapeT::Rectangle, SchLayerId::Notes, 0, FillT::NoFill);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Start) => {
                    let pos = self.parse_xy(false)?;
                    set_shape_position(&mut rectangle, pos);
                    self.need_right()?;
                }
                Token::Keyword(K::End) => {
                    rectangle.shape.end = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Radius) => {
                    let radius = self.parse_double("corner radius")? * SCH_IU_SCALE.iu_per_mm;
                    set_corner_radius(&mut rectangle, radius as i32);
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    rectangle.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    rectangle.shape.fill = fill.fill_type;
                    rectangle.shape.fill_color = fill.color;
                    fixup_sch_fill_mode(&mut rectangle);
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    rectangle.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    rectangle.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("start, end, stroke, fill, uuid or locked")),
            }
        }

        Ok(rectangle)
    }

    /// `parseSchBezier()` (`sch_io_kicad_sexpr_parser.cpp:4714`).
    pub(crate) fn parse_sch_bezier(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut bezier = SchShape::new(ShapeT::Bezier, SchLayerId::Notes, 0, FillT::NoFill);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Pts) => {
                    let mut ii = 0;

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        if self.next_tok()? != kw(K::Xy) {
                            return Err(self.expecting("xy"));
                        }

                        match ii {
                            0 => bezier.shape.start = self.parse_xy(false)?,
                            1 => bezier.shape.bezier_c1 = self.parse_xy(false)?,
                            2 => bezier.shape.bezier_c2 = self.parse_xy(false)?,
                            3 => bezier.shape.end = self.parse_xy(false)?,
                            _ => return Err(self.unexpected("control point")),
                        }

                        self.need_right()?;
                        ii += 1;
                    }
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    bezier.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    bezier.shape.fill = fill.fill_type;
                    bezier.shape.fill_color = fill.color;
                    fixup_sch_fill_mode(&mut bezier);
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    bezier.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    bezier.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("pts, stroke, fill, uuid or locked")),
            }
        }

        // NOTE(kicad parity): `RebuildBezierToSegmentsPointsList` computes a
        // render cache; not ported.

        Ok(bezier)
    }

    /// `parseSchEllipse()` (`sch_io_kicad_sexpr_parser.cpp:4901`).
    pub(crate) fn parse_sch_ellipse(&mut self) -> Result<SchShape, Error> {
        let mut ellipse = SchShape::new(ShapeT::Ellipse, SchLayerId::Notes, 0, FillT::NoFill);
        let first = self.next_tok()?;
        self.parse_ellipse_body(&mut ellipse, false, true, first)?;
        Ok(ellipse)
    }

    /// `parseSchEllipseArc()` (`sch_io_kicad_sexpr_parser.cpp:4912`).
    pub(crate) fn parse_sch_ellipse_arc(&mut self) -> Result<SchShape, Error> {
        let mut arc = SchShape::new(ShapeT::EllipseArc, SchLayerId::Notes, 0, FillT::NoFill);
        let first = self.next_tok()?;
        self.parse_ellipse_body(&mut arc, true, true, first)?;
        Ok(arc)
    }

    /// `parseSchRuleArea()` (`sch_io_kicad_sexpr_parser.cpp:4642`).
    pub(crate) fn parse_sch_rule_area(&mut self) -> Result<SchRuleArea, Error> {
        let mut rule_area = SchRuleArea::default();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Polyline) => {
                    let mut poly = self.parse_sch_poly_line()?;

                    // The polygon must be closed, it is a schematic closed
                    // polyline.
                    if poly.shape.poly.outline_count() > 0 {
                        poly.shape.poly.outline_mut(0).set_closed(true);
                    }

                    rule_area.shape.shape.poly = poly.shape.poly;
                    rule_area.shape.shape.stroke = poly.shape.stroke;
                    rule_area.shape.shape.fill = poly.shape.fill;
                    rule_area.shape.shape.fill_color = poly.shape.fill_color;

                    // The uuid is saved to the shape but stored and saved
                    // out of the rule area.
                    rule_area.shape.common.uuid = poly.common.uuid;
                }
                Token::Keyword(K::ExcludeFromSim) => {
                    rule_area.excluded_from_sim = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::InBom) => {
                    rule_area.excluded_from_bom = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::OnBoard) => {
                    rule_area.excluded_from_board = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Dnp) => {
                    rule_area.dnp = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    rule_area.shape.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => {
                    return Err(self.expecting(
                        "exclude_from_sim, on_board, in_bom, dnp, locked, or polyline",
                    ))
                }
            }
        }

        Ok(rule_area)
    }

    /// `parseSchText()` (`sch_io_kicad_sexpr_parser.cpp:4923`) — the
    /// SCH_TEXT / label family.
    pub(crate) fn parse_sch_text(&mut self) -> Result<SchItem, Error> {
        // The discriminated label state: which class was constructed.
        enum TextKind {
            Text(SchText),
            Label(SchLabel),
            Global(SchGlobalLabel),
            Hier(SchHierLabel),
            Directive(SchDirectiveLabel),
        }

        let mut kind = match self.cur_tok() {
            Token::Keyword(K::Text) => TextKind::Text(SchText::new(
                Vector2I::new(0, 0),
                "",
                SchLayerId::Notes,
            )),
            Token::Keyword(K::Label) => TextKind::Label(SchLabel::default()),
            Token::Keyword(K::GlobalLabel) => TextKind::Global(SchGlobalLabel::default()),
            Token::Keyword(K::HierarchicalLabel) => TextKind::Hier(SchHierLabel::default()),
            // netclass_flag was present only during early development of 7.0.
            Token::Keyword(K::NetclassFlag) | Token::Keyword(K::DirectiveLabel) => {
                TextKind::Directive(SchDirectiveLabel::default())
            }
            _ => {
                return Err(self.parse_error(format!(
                    "Cannot parse {} as text.",
                    self.cur_tok().text()
                )))
            }
        };

        // Helper accessors over the discriminated union.
        macro_rules! sch_text {
            () => {
                match &mut kind {
                    TextKind::Text(t) => t,
                    TextKind::Label(l) => &mut l.label.text,
                    TextKind::Global(l) => &mut l.label.text,
                    TextKind::Hier(l) => &mut l.label.text,
                    TextKind::Directive(l) => &mut l.label.text,
                }
            };
        }

        // We'll reset this if we find a fields_autoplaced token.
        sch_text!().common.fields_autoplaced = AutoplaceAlgo::None;

        self.need_symbol()?;
        sch_text!().text.text = self.from_utf8();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::ExcludeFromSim) => {
                    let value = self.parse_bool()?;
                    match &mut kind {
                        TextKind::Text(t) => t.excluded_from_sim = value,
                        TextKind::Label(l) => l.label.text.excluded_from_sim = value,
                        TextKind::Global(l) => l.label.text.excluded_from_sim = value,
                        TextKind::Hier(l) => l.label.text.excluded_from_sim = value,
                        TextKind::Directive(l) => l.label.text.excluded_from_sim = value,
                    }
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    let pos = self.parse_xy(false)?;
                    let angle = degrees(self.parse_double("text angle")?).keep_upright();

                    {
                        let text = sch_text!();
                        text.text.pos = pos;
                        text.text.attrs.angle = angle;
                    }

                    // Spin style from the (kept-upright) angle; SetSpinStyle
                    // re-applies angle + justification.
                    let spin = match angle.as_degrees() as i32 {
                        0 => SpinStyle::Right,
                        90 => SpinStyle::Up,
                        180 => SpinStyle::Left,
                        270 => SpinStyle::Bottom,
                        // wxFAIL; fall back to RIGHT.
                        _ => SpinStyle::Right,
                    };

                    match &mut kind {
                        TextKind::Text(_) => {}
                        TextKind::Label(l) => l.label.set_spin_style(spin),
                        TextKind::Global(l) => l.label.set_spin_style_centered(spin),
                        TextKind::Hier(l) => l.label.set_spin_style_centered(spin),
                        TextKind::Directive(l) => l.label.set_spin_style(spin),
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Shape) => {
                    if matches!(kind, TextKind::Text(_) | TextKind::Label(_)) {
                        return Err(self.unexpected_tok(kw(K::Shape)));
                    }

                    let shape = match self.next_tok()? {
                        Token::Keyword(K::Input) => LabelFlagShape::Input,
                        Token::Keyword(K::Output) => LabelFlagShape::Output,
                        Token::Keyword(K::Bidirectional) => LabelFlagShape::Bidi,
                        Token::Keyword(K::TriState) => LabelFlagShape::Tristate,
                        Token::Keyword(K::Passive) => LabelFlagShape::Unspecified,
                        Token::Keyword(K::Dot) => LabelFlagShape::FDot,
                        Token::Keyword(K::Round) => LabelFlagShape::FRound,
                        Token::Keyword(K::Diamond) => LabelFlagShape::FDiamond,
                        Token::Keyword(K::Rectangle) => LabelFlagShape::FRectangle,
                        _ => {
                            return Err(self.expecting(
                                "input, output, bidirectional, tri_state, passive, dot, round, \
                                 diamond or rectangle",
                            ))
                        }
                    };

                    match &mut kind {
                        TextKind::Global(l) => l.label.shape = shape,
                        TextKind::Hier(l) => l.label.shape = shape,
                        TextKind::Directive(l) => l.label.shape = shape,
                        _ => unreachable!(),
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Length) => {
                    let TextKind::Directive(directive) = &mut kind else {
                        return Err(self.unexpected_tok(kw(K::Length)));
                    };

                    directive.pin_length = self.parse_internal_units("pin length")?;
                    self.need_right()?;
                }
                Token::Keyword(K::FieldsAutoplaced) => {
                    if self.parse_maybe_absent_bool(true)? {
                        sch_text!().common.fields_autoplaced = AutoplaceAlgo::Auto;
                    }
                }
                Token::Keyword(K::Effects) => {
                    let text = sch_text!();
                    let mut eda_text =
                        std::mem::replace(&mut text.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut eda_text, true, true)?;
                    text.text = eda_text;

                    // Hidden schematic text is no longer supported.
                    sch_text!().text.visible = true;
                }
                Token::Keyword(K::Iref) => {
                    // Legacy format; current is a T_property (aka SCH_FIELD).
                    if let TextKind::Global(label) = &mut kind {
                        let pos = self.parse_xy(false)?;
                        self.need_right()?;

                        if let Some(field) = label
                            .label
                            .fields
                            .iter_mut()
                            .find(|f| f.id == FieldT::IntersheetRefs)
                        {
                            field.text.pos = pos;
                            field.text.visible = true;
                        }
                    }
                    // NOTE(kicad parity): for non-global labels the C++
                    // silently ignores the token *content* too — it never
                    // consumes it, which would desync the parser; in
                    // practice ‵iref‵ only ever appears inside global
                    // labels.
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    let uuid = self.parse_kiid();
                    sch_text!().common.uuid = uuid;
                    self.need_right()?;
                }
                Token::Keyword(K::Property) => {
                    if matches!(kind, TextKind::Text(_)) {
                        return Err(self.unexpected_tok(kw(K::Property)));
                    }

                    let (parent, next_ordinal) = match &kind {
                        TextKind::Global(l) => {
                            (SchFieldParent::GlobalLabel, l.label.next_field_ordinal())
                        }
                        TextKind::Label(l) => {
                            (SchFieldParent::OtherLabel, l.label.next_field_ordinal())
                        }
                        TextKind::Hier(l) => {
                            (SchFieldParent::OtherLabel, l.label.next_field_ordinal())
                        }
                        TextKind::Directive(l) => {
                            (SchFieldParent::OtherLabel, l.label.next_field_ordinal())
                        }
                        TextKind::Text(_) => unreachable!(),
                    };

                    let field = self.parse_sch_field(parent, next_ordinal)?;

                    match &mut kind {
                        // Intersheetrefs is a mandatory field and so will
                        // already exist.
                        TextKind::Global(l) if field.is_mandatory() => {
                            if let Some(existing) =
                                l.label.fields.iter_mut().find(|f| f.id == field.id)
                            {
                                *existing = field;
                            }
                        }
                        TextKind::Global(l) => l.label.fields.push(field),
                        TextKind::Label(l) => l.label.fields.push(field),
                        TextKind::Hier(l) => l.label.fields.push(field),
                        TextKind::Directive(l) => l.label.fields.push(field),
                        TextKind::Text(_) => unreachable!(),
                    }
                }
                Token::Keyword(K::Locked) => {
                    sch_text!().common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, shape, iref, uuid, effects or locked")),
            }
        }

        // `if( label && label->GetFields().empty() )` — autoplace empty-field
        // labels.
        match &mut kind {
            TextKind::Text(_) => {}
            TextKind::Label(l) => {
                if l.label.fields.is_empty() {
                    l.label.text.common.fields_autoplaced = AutoplaceAlgo::Auto;
                }
            }
            TextKind::Global(l) => {
                if l.label.fields.is_empty() {
                    l.label.text.common.fields_autoplaced = AutoplaceAlgo::Auto;
                }
            }
            TextKind::Hier(l) => {
                if l.label.fields.is_empty() {
                    l.label.text.common.fields_autoplaced = AutoplaceAlgo::Auto;
                }
            }
            TextKind::Directive(l) => {
                if l.label.fields.is_empty() {
                    l.label.text.common.fields_autoplaced = AutoplaceAlgo::Auto;
                }
            }
        }

        Ok(match kind {
            TextKind::Text(t) => SchItem::Text(t),
            TextKind::Label(l) => SchItem::Label(l),
            TextKind::Global(l) => SchItem::GlobalLabel(l),
            TextKind::Hier(l) => SchItem::HierLabel(l),
            TextKind::Directive(l) => SchItem::DirectiveLabel(l),
        })
    }

    /// `parseSchTextBox()` (`sch_io_kicad_sexpr_parser.cpp:5094`).
    pub(crate) fn parse_sch_text_box(&mut self) -> Result<SchTextBox, Error> {
        let mut text_box = SchTextBox::default();
        self.parse_sch_text_box_content(&mut text_box, false)?;
        Ok(text_box)
    }

    /// `parseSchTableCell()` (`sch_io_kicad_sexpr_parser.cpp:5107`).
    pub(crate) fn parse_sch_table_cell(&mut self) -> Result<SchTableCell, Error> {
        let mut cell = SchTableCell::default();

        let mut span: Option<(i32, i32)> = None;
        self.parse_sch_text_box_content_inner(&mut cell.textbox, true, &mut span)?;

        if let Some((col, row)) = span {
            cell.col_span = col;
            cell.row_span = row;
        }

        Ok(cell)
    }

    /// `parseSchTextBoxContent( SCH_TEXTBOX* )`
    /// (`sch_io_kicad_sexpr_parser.cpp:5120`).
    fn parse_sch_text_box_content(
        &mut self,
        text_box: &mut SchTextBox,
        is_cell: bool,
    ) -> Result<(), Error> {
        let mut span: Option<(i32, i32)> = None;
        self.parse_sch_text_box_content_inner(text_box, is_cell, &mut span)
    }

    fn parse_sch_text_box_content_inner(
        &mut self,
        text_box: &mut SchTextBox,
        is_cell: bool,
        span: &mut Option<(i32, i32)>,
    ) -> Result<(), Error> {
        let mut pos = Vector2I::new(0, 0);
        let mut end = Vector2I::new(0, 0);
        let mut size = Vector2I::new(0, 0);
        let mut stroke = default_stroke();
        let mut found_end = false;
        let mut found_size = false;
        let mut found_margins = false;

        self.need_symbol()?;
        text_box.text.text = self.from_utf8();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::ExcludeFromSim) => {
                    text_box.excluded_from_sim = self.parse_bool()?;
                    self.need_right()?;
                }
                // Legacy token during 6.99 development; fails to handle
                // angle.
                Token::Keyword(K::Start) => {
                    pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                // Legacy token during 6.99 development; fails to handle
                // angle.
                Token::Keyword(K::End) => {
                    end = self.parse_xy(false)?;
                    found_end = true;
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    pos = self.parse_xy(false)?;
                    text_box.text.attrs.angle = degrees(self.parse_double("textbox angle")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Size) => {
                    size = self.parse_xy(false)?;
                    found_size = true;
                    self.need_right()?;
                }
                Token::Keyword(K::Span) => {
                    if is_cell {
                        let col_span = self.parse_int("column span")?;
                        let row_span = self.parse_int("row span")?;
                        *span = Some((col_span, row_span));
                    } else {
                        return Err(self.expecting("at, size, stroke, fill, effects or uuid"));
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    text_box.shape.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    text_box.shape.shape.fill = fill.fill_type;
                    text_box.shape.shape.fill_color = fill.color;

                    // fixupSchFillMode( aTextBox )
                    if text_box.shape.shape.fill == FillT::FilledShape {
                        text_box.shape.shape.fill_color = text_box.shape.shape.stroke.color;
                        text_box.shape.shape.fill = FillT::FilledWithColor;
                    }
                }
                Token::Keyword(K::Margins) => {
                    let (left, top, right, bottom) = self.parse_margins()?;
                    text_box.margin_left = left;
                    text_box.margin_top = top;
                    text_box.margin_right = right;
                    text_box.margin_bottom = bottom;
                    found_margins = true;
                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let mut eda_text =
                        std::mem::replace(&mut text_box.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut eda_text, false, true)?;
                    text_box.text = eda_text;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    text_box.shape.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    text_box.shape.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => {
                    if is_cell {
                        return Err(
                            self.expecting("at, size, stroke, fill, effects, span, uuid or locked")
                        );
                    } else {
                        return Err(
                            self.expecting("at, size, stroke, fill, effects, uuid or locked")
                        );
                    }
                }
            }
        }

        text_box.shape.shape.start = pos;

        if found_end {
            text_box.shape.shape.end = end;
        } else if found_size {
            text_box.shape.shape.end = Vector2I::new(pos.x + size.x, pos.y + size.y);
        } else {
            return Err(self.expecting("size"));
        }

        if !found_margins {
            let margin = text_box.legacy_text_margin();
            text_box.margin_left = margin;
            text_box.margin_top = margin;
            text_box.margin_right = margin;
            text_box.margin_bottom = margin;
        }

        Ok(())
    }

    /// `parseSchTable()` (`sch_io_kicad_sexpr_parser.cpp:5256`).
    pub(crate) fn parse_sch_table(&mut self) -> Result<SchTable, Error> {
        let default_line_width = SCH_IU_SCALE.mils_to_iu(crate::sch_line::DEFAULT_LINE_WIDTH_MILS);
        let mut border_stroke = default_stroke();
        let mut separators_stroke = default_stroke();
        let mut table = SchTable::new(default_line_width);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::ColumnCount) => {
                    table.col_count = self.parse_int("column count")?;
                    self.need_right()?;
                }
                Token::Keyword(K::ColumnWidths) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    table.col_widths.push(self.parse_internal_units_cur()?);
                },
                Token::Keyword(K::RowHeights) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    table.row_heights.push(self.parse_internal_units_cur()?);
                },
                Token::Keyword(K::Cells) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    if self.next_tok()? != kw(K::TableCell) {
                        return Err(self.expecting("table_cell"));
                    }

                    let cell = self.parse_sch_table_cell()?;
                    table.cells.push(cell);
                },
                Token::Keyword(K::Border) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    match self.next_tok()? {
                        Token::Keyword(K::External) => {
                            table.stroke_external = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Header) => {
                            table.stroke_header_separator = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Stroke) => {
                            self.parse_stroke(&mut border_stroke)?;
                            table.border_stroke = border_stroke;
                        }
                        _ => return Err(self.expecting("external, header or stroke")),
                    }
                },
                Token::Keyword(K::Separators) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    match self.next_tok()? {
                        Token::Keyword(K::Rows) => {
                            table.stroke_rows = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Cols) => {
                            table.stroke_columns = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Stroke) => {
                            self.parse_stroke(&mut separators_stroke)?;
                            table.separators_stroke = separators_stroke;
                        }
                        _ => return Err(self.expecting("rows, cols, or stroke")),
                    }
                },
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    table.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    table.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => {
                    return Err(self.expecting(
                        "columns, col_widths, row_heights, border, separators, uuid, locked, \
                         header or cells",
                    ))
                }
            }
        }

        // `if( !table->GetCell( 0, 0 ) )` — a table must have cells.
        if table.cells.is_empty() {
            return Err(self.parse_error("Invalid table: no cells defined"));
        }

        Ok(table)
    }
}
