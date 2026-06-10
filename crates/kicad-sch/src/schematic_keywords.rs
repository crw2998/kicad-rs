//! `TSCHEMATIC_T::T` — the eeschema s-expression keyword table, generated
//! from `eeschema/schematic.keywords` (which CMake turns into
//! `schematic_lexer.h`).
//!
//! The table below lists every keyword in the exact order of the
//! `.keywords` file; `tests/schematic_keywords_match_cpp.rs` asserts the
//! list matches the file in the C++ tree byte for byte.

use kicad_sexpr::Keyword;

/// One token per line of `eeschema/schematic.keywords` (`TSCHEMATIC_T::T`
/// minus the DSN syntax tokens, which [`kicad_sexpr::Token`] models
/// separately).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchematicKeyword {
    /// `alternate`
    Alternate,
    /// `anchor`
    Anchor,
    /// `angles`
    Angles,
    /// `arc`
    Arc,
    /// `at`
    At,
    /// `atomic`
    Atomic,
    /// `background`
    Background,
    /// `bezier`
    Bezier,
    /// `bidirectional`
    Bidirectional,
    /// `bitmap`
    Bitmap,
    /// `body_style`
    BodyStyle,
    /// `body_styles`
    BodyStyles,
    /// `bold`
    Bold,
    /// `border`
    Border,
    /// `bottom`
    Bottom,
    /// `bus`
    Bus,
    /// `bus_alias`
    BusAlias,
    /// `bus_entry`
    BusEntry,
    /// `cells`
    Cells,
    /// `center`
    Center,
    /// `checksum`
    Checksum,
    /// `circle`
    Circle,
    /// `clock`
    Clock,
    /// `clock_low`
    ClockLow,
    /// `color`
    Color,
    /// `cols`
    Cols,
    /// `column_count`
    ColumnCount,
    /// `column_widths`
    ColumnWidths,
    /// `comment`
    Comment,
    /// `company`
    Company,
    /// `convert`
    Convert,
    /// `cross_hatch`
    CrossHatch,
    /// `data`
    Data,
    /// `date`
    Date,
    /// `default`
    Default,
    /// `default_instance`
    DefaultInstance,
    /// `demorgan`
    Demorgan,
    /// `diameter`
    Diameter,
    /// `diamond`
    Diamond,
    /// `directive_label`
    DirectiveLabel,
    /// `dnp`
    Dnp,
    /// `do_not_autoplace`
    DoNotAutoplace,
    /// `dot`
    Dot,
    /// `duplicate_pin_numbers_are_jumpers`
    DuplicatePinNumbersAreJumpers,
    /// `edge_clock_high`
    EdgeClockHigh,
    /// `effects`
    Effects,
    /// `ellipse`
    Ellipse,
    /// `ellipse_arc`
    EllipseArc,
    /// `embedded_fonts`
    EmbeddedFonts,
    /// `embedded_files`
    EmbeddedFiles,
    /// `end`
    End,
    /// `end_angle`
    EndAngle,
    /// `extends`
    Extends,
    /// `external`
    External,
    /// `exclude_from_sim`
    ExcludeFromSim,
    /// `face`
    Face,
    /// `field`
    Field,
    /// `fields_autoplaced`
    FieldsAutoplaced,
    /// `file`
    File,
    /// `fill`
    Fill,
    /// `font`
    Font,
    /// `footprint`
    Footprint,
    /// `free`
    Free,
    /// `generator`
    Generator,
    /// `generator_version`
    GeneratorVersion,
    /// `global`
    Global,
    /// `global_label`
    GlobalLabel,
    /// `group`
    Group,
    /// `hatch`
    Hatch,
    /// `header`
    Header,
    /// `hide`
    Hide,
    /// `hierarchical_label`
    HierarchicalLabel,
    /// `hint_alt_swap`
    HintAltSwap,
    /// `hint_pin_swap`
    HintPinSwap,
    /// `host`
    Host,
    /// `href`
    Href,
    /// `id`
    Id,
    /// `image`
    Image,
    /// `input`
    Input,
    /// `input_low`
    InputLow,
    /// `instances`
    Instances,
    /// `inverted`
    Inverted,
    /// `inverted_clock`
    InvertedClock,
    /// `in_bom`
    InBom,
    /// `in_pos_files`
    InPosFiles,
    /// `iref`
    Iref,
    /// `italic`
    Italic,
    /// `jumper_pin_groups`
    JumperPinGroups,
    /// `junction`
    Junction,
    /// `justify`
    Justify,
    /// `kicad_sch`
    KicadSch,
    /// `kicad_symbol_lib`
    KicadSymbolLib,
    /// `label`
    Label,
    /// `left`
    Left,
    /// `length`
    Length,
    /// `lib_id`
    LibId,
    /// `lib_name`
    LibName,
    /// `lib_symbols`
    LibSymbols,
    /// `line`
    Line,
    /// `line_spacing`
    LineSpacing,
    /// `local`
    Local,
    /// `locked`
    Locked,
    /// `major_radius`
    MajorRadius,
    /// `margins`
    Margins,
    /// `members`
    Members,
    /// `mid`
    Mid,
    /// `minor_radius`
    MinorRadius,
    /// `mirror`
    Mirror,
    /// `name`
    Name,
    /// `net_class`
    NetClass,
    /// `netclass_flag`
    NetclassFlag,
    /// `no`
    No,
    /// `no_connect`
    NoConnect,
    /// `non_logic`
    NonLogic,
    /// `none`
    None,
    /// `number`
    Number,
    /// `offset`
    Offset,
    /// `on_board`
    OnBoard,
    /// `open_collector`
    OpenCollector,
    /// `open_emitter`
    OpenEmitter,
    /// `outline`
    Outline,
    /// `output_low`
    OutputLow,
    /// `unconnected`
    Unconnected,
    /// `output`
    Output,
    /// `page`
    Page,
    /// `paper`
    Paper,
    /// `passive`
    Passive,
    /// `passthrough`
    Passthrough,
    /// `path`
    Path,
    /// `pin`
    Pin,
    /// `pin_del`
    PinDel,
    /// `pin_names`
    PinNames,
    /// `pin_numbers`
    PinNumbers,
    /// `pin_merge`
    PinMerge,
    /// `pin_rename`
    PinRename,
    /// `polyline`
    Polyline,
    /// `portrait`
    Portrait,
    /// `power`
    Power,
    /// `power_in`
    PowerIn,
    /// `power_out`
    PowerOut,
    /// `private`
    Private,
    /// `project`
    Project,
    /// `property`
    Property,
    /// `property_del`
    PropertyDel,
    /// `pts`
    Pts,
    /// `radius`
    Radius,
    /// `rectangle`
    Rectangle,
    /// `reference`
    Reference,
    /// `required`
    Required,
    /// `rev`
    Rev,
    /// `reverse_hatch`
    ReverseHatch,
    /// `right`
    Right,
    /// `rotation_angle`
    RotationAngle,
    /// `round`
    Round,
    /// `rows`
    Rows,
    /// `row_heights`
    RowHeights,
    /// `rule_area`
    RuleArea,
    /// `scale`
    Scale,
    /// `separators`
    Separators,
    /// `shape`
    Shape,
    /// `sheet`
    Sheet,
    /// `sheet_instances`
    SheetInstances,
    /// `show_name`
    ShowName,
    /// `size`
    Size,
    /// `from`
    From,
    /// `net_chain`
    NetChain,
    /// `nets`
    Nets,
    /// `to`
    To,
    /// `span`
    Span,
    /// `start`
    Start,
    /// `start_angle`
    StartAngle,
    /// `stroke`
    Stroke,
    /// `symbol`
    Symbol,
    /// `symbol_instances`
    SymbolInstances,
    /// `table`
    Table,
    /// `table_cell`
    TableCell,
    /// `text`
    Text,
    /// `text_box`
    TextBox,
    /// `thickness`
    Thickness,
    /// `title`
    Title,
    /// `title_block`
    TitleBlock,
    /// `top`
    Top,
    /// `tri_state`
    TriState,
    /// `type`
    Type,
    /// `unit`
    Unit,
    /// `unit_name`
    UnitName,
    /// `unspecified`
    Unspecified,
    /// `uuid`
    Uuid,
    /// `value`
    Value,
    /// `variant`
    Variant,
    /// `version`
    Version,
    /// `width`
    Width,
    /// `wire`
    Wire,
    /// `xy`
    Xy,
    /// `x`
    X,
    /// `y`
    Y,
    /// `yes`
    Yes,
}

/// The keyword list in `.keywords` file order (for the parity test).
pub const ALL_KEYWORDS: &[(SchematicKeyword, &str)] = &[
    (SchematicKeyword::Alternate, "alternate"),
    (SchematicKeyword::Anchor, "anchor"),
    (SchematicKeyword::Angles, "angles"),
    (SchematicKeyword::Arc, "arc"),
    (SchematicKeyword::At, "at"),
    (SchematicKeyword::Atomic, "atomic"),
    (SchematicKeyword::Background, "background"),
    (SchematicKeyword::Bezier, "bezier"),
    (SchematicKeyword::Bidirectional, "bidirectional"),
    (SchematicKeyword::Bitmap, "bitmap"),
    (SchematicKeyword::BodyStyle, "body_style"),
    (SchematicKeyword::BodyStyles, "body_styles"),
    (SchematicKeyword::Bold, "bold"),
    (SchematicKeyword::Border, "border"),
    (SchematicKeyword::Bottom, "bottom"),
    (SchematicKeyword::Bus, "bus"),
    (SchematicKeyword::BusAlias, "bus_alias"),
    (SchematicKeyword::BusEntry, "bus_entry"),
    (SchematicKeyword::Cells, "cells"),
    (SchematicKeyword::Center, "center"),
    (SchematicKeyword::Checksum, "checksum"),
    (SchematicKeyword::Circle, "circle"),
    (SchematicKeyword::Clock, "clock"),
    (SchematicKeyword::ClockLow, "clock_low"),
    (SchematicKeyword::Color, "color"),
    (SchematicKeyword::Cols, "cols"),
    (SchematicKeyword::ColumnCount, "column_count"),
    (SchematicKeyword::ColumnWidths, "column_widths"),
    (SchematicKeyword::Comment, "comment"),
    (SchematicKeyword::Company, "company"),
    (SchematicKeyword::Convert, "convert"),
    (SchematicKeyword::CrossHatch, "cross_hatch"),
    (SchematicKeyword::Data, "data"),
    (SchematicKeyword::Date, "date"),
    (SchematicKeyword::Default, "default"),
    (SchematicKeyword::DefaultInstance, "default_instance"),
    (SchematicKeyword::Demorgan, "demorgan"),
    (SchematicKeyword::Diameter, "diameter"),
    (SchematicKeyword::Diamond, "diamond"),
    (SchematicKeyword::DirectiveLabel, "directive_label"),
    (SchematicKeyword::Dnp, "dnp"),
    (SchematicKeyword::DoNotAutoplace, "do_not_autoplace"),
    (SchematicKeyword::Dot, "dot"),
    (SchematicKeyword::DuplicatePinNumbersAreJumpers, "duplicate_pin_numbers_are_jumpers"),
    (SchematicKeyword::EdgeClockHigh, "edge_clock_high"),
    (SchematicKeyword::Effects, "effects"),
    (SchematicKeyword::Ellipse, "ellipse"),
    (SchematicKeyword::EllipseArc, "ellipse_arc"),
    (SchematicKeyword::EmbeddedFonts, "embedded_fonts"),
    (SchematicKeyword::EmbeddedFiles, "embedded_files"),
    (SchematicKeyword::End, "end"),
    (SchematicKeyword::EndAngle, "end_angle"),
    (SchematicKeyword::Extends, "extends"),
    (SchematicKeyword::External, "external"),
    (SchematicKeyword::ExcludeFromSim, "exclude_from_sim"),
    (SchematicKeyword::Face, "face"),
    (SchematicKeyword::Field, "field"),
    (SchematicKeyword::FieldsAutoplaced, "fields_autoplaced"),
    (SchematicKeyword::File, "file"),
    (SchematicKeyword::Fill, "fill"),
    (SchematicKeyword::Font, "font"),
    (SchematicKeyword::Footprint, "footprint"),
    (SchematicKeyword::Free, "free"),
    (SchematicKeyword::Generator, "generator"),
    (SchematicKeyword::GeneratorVersion, "generator_version"),
    (SchematicKeyword::Global, "global"),
    (SchematicKeyword::GlobalLabel, "global_label"),
    (SchematicKeyword::Group, "group"),
    (SchematicKeyword::Hatch, "hatch"),
    (SchematicKeyword::Header, "header"),
    (SchematicKeyword::Hide, "hide"),
    (SchematicKeyword::HierarchicalLabel, "hierarchical_label"),
    (SchematicKeyword::HintAltSwap, "hint_alt_swap"),
    (SchematicKeyword::HintPinSwap, "hint_pin_swap"),
    (SchematicKeyword::Host, "host"),
    (SchematicKeyword::Href, "href"),
    (SchematicKeyword::Id, "id"),
    (SchematicKeyword::Image, "image"),
    (SchematicKeyword::Input, "input"),
    (SchematicKeyword::InputLow, "input_low"),
    (SchematicKeyword::Instances, "instances"),
    (SchematicKeyword::Inverted, "inverted"),
    (SchematicKeyword::InvertedClock, "inverted_clock"),
    (SchematicKeyword::InBom, "in_bom"),
    (SchematicKeyword::InPosFiles, "in_pos_files"),
    (SchematicKeyword::Iref, "iref"),
    (SchematicKeyword::Italic, "italic"),
    (SchematicKeyword::JumperPinGroups, "jumper_pin_groups"),
    (SchematicKeyword::Junction, "junction"),
    (SchematicKeyword::Justify, "justify"),
    (SchematicKeyword::KicadSch, "kicad_sch"),
    (SchematicKeyword::KicadSymbolLib, "kicad_symbol_lib"),
    (SchematicKeyword::Label, "label"),
    (SchematicKeyword::Left, "left"),
    (SchematicKeyword::Length, "length"),
    (SchematicKeyword::LibId, "lib_id"),
    (SchematicKeyword::LibName, "lib_name"),
    (SchematicKeyword::LibSymbols, "lib_symbols"),
    (SchematicKeyword::Line, "line"),
    (SchematicKeyword::LineSpacing, "line_spacing"),
    (SchematicKeyword::Local, "local"),
    (SchematicKeyword::Locked, "locked"),
    (SchematicKeyword::MajorRadius, "major_radius"),
    (SchematicKeyword::Margins, "margins"),
    (SchematicKeyword::Members, "members"),
    (SchematicKeyword::Mid, "mid"),
    (SchematicKeyword::MinorRadius, "minor_radius"),
    (SchematicKeyword::Mirror, "mirror"),
    (SchematicKeyword::Name, "name"),
    (SchematicKeyword::NetClass, "net_class"),
    (SchematicKeyword::NetclassFlag, "netclass_flag"),
    (SchematicKeyword::No, "no"),
    (SchematicKeyword::NoConnect, "no_connect"),
    (SchematicKeyword::NonLogic, "non_logic"),
    (SchematicKeyword::None, "none"),
    (SchematicKeyword::Number, "number"),
    (SchematicKeyword::Offset, "offset"),
    (SchematicKeyword::OnBoard, "on_board"),
    (SchematicKeyword::OpenCollector, "open_collector"),
    (SchematicKeyword::OpenEmitter, "open_emitter"),
    (SchematicKeyword::Outline, "outline"),
    (SchematicKeyword::OutputLow, "output_low"),
    (SchematicKeyword::Unconnected, "unconnected"),
    (SchematicKeyword::Output, "output"),
    (SchematicKeyword::Page, "page"),
    (SchematicKeyword::Paper, "paper"),
    (SchematicKeyword::Passive, "passive"),
    (SchematicKeyword::Passthrough, "passthrough"),
    (SchematicKeyword::Path, "path"),
    (SchematicKeyword::Pin, "pin"),
    (SchematicKeyword::PinDel, "pin_del"),
    (SchematicKeyword::PinNames, "pin_names"),
    (SchematicKeyword::PinNumbers, "pin_numbers"),
    (SchematicKeyword::PinMerge, "pin_merge"),
    (SchematicKeyword::PinRename, "pin_rename"),
    (SchematicKeyword::Polyline, "polyline"),
    (SchematicKeyword::Portrait, "portrait"),
    (SchematicKeyword::Power, "power"),
    (SchematicKeyword::PowerIn, "power_in"),
    (SchematicKeyword::PowerOut, "power_out"),
    (SchematicKeyword::Private, "private"),
    (SchematicKeyword::Project, "project"),
    (SchematicKeyword::Property, "property"),
    (SchematicKeyword::PropertyDel, "property_del"),
    (SchematicKeyword::Pts, "pts"),
    (SchematicKeyword::Radius, "radius"),
    (SchematicKeyword::Rectangle, "rectangle"),
    (SchematicKeyword::Reference, "reference"),
    (SchematicKeyword::Required, "required"),
    (SchematicKeyword::Rev, "rev"),
    (SchematicKeyword::ReverseHatch, "reverse_hatch"),
    (SchematicKeyword::Right, "right"),
    (SchematicKeyword::RotationAngle, "rotation_angle"),
    (SchematicKeyword::Round, "round"),
    (SchematicKeyword::Rows, "rows"),
    (SchematicKeyword::RowHeights, "row_heights"),
    (SchematicKeyword::RuleArea, "rule_area"),
    (SchematicKeyword::Scale, "scale"),
    (SchematicKeyword::Separators, "separators"),
    (SchematicKeyword::Shape, "shape"),
    (SchematicKeyword::Sheet, "sheet"),
    (SchematicKeyword::SheetInstances, "sheet_instances"),
    (SchematicKeyword::ShowName, "show_name"),
    (SchematicKeyword::Size, "size"),
    (SchematicKeyword::From, "from"),
    (SchematicKeyword::NetChain, "net_chain"),
    (SchematicKeyword::Nets, "nets"),
    (SchematicKeyword::To, "to"),
    (SchematicKeyword::Span, "span"),
    (SchematicKeyword::Start, "start"),
    (SchematicKeyword::StartAngle, "start_angle"),
    (SchematicKeyword::Stroke, "stroke"),
    (SchematicKeyword::Symbol, "symbol"),
    (SchematicKeyword::SymbolInstances, "symbol_instances"),
    (SchematicKeyword::Table, "table"),
    (SchematicKeyword::TableCell, "table_cell"),
    (SchematicKeyword::Text, "text"),
    (SchematicKeyword::TextBox, "text_box"),
    (SchematicKeyword::Thickness, "thickness"),
    (SchematicKeyword::Title, "title"),
    (SchematicKeyword::TitleBlock, "title_block"),
    (SchematicKeyword::Top, "top"),
    (SchematicKeyword::TriState, "tri_state"),
    (SchematicKeyword::Type, "type"),
    (SchematicKeyword::Unit, "unit"),
    (SchematicKeyword::UnitName, "unit_name"),
    (SchematicKeyword::Unspecified, "unspecified"),
    (SchematicKeyword::Uuid, "uuid"),
    (SchematicKeyword::Value, "value"),
    (SchematicKeyword::Variant, "variant"),
    (SchematicKeyword::Version, "version"),
    (SchematicKeyword::Width, "width"),
    (SchematicKeyword::Wire, "wire"),
    (SchematicKeyword::Xy, "xy"),
    (SchematicKeyword::X, "x"),
    (SchematicKeyword::Y, "y"),
    (SchematicKeyword::Yes, "yes"),
];

impl Keyword for SchematicKeyword {
    fn from_token(tok: &str) -> Option<Self> {
        Some(match tok {
            "alternate" => SchematicKeyword::Alternate,
            "anchor" => SchematicKeyword::Anchor,
            "angles" => SchematicKeyword::Angles,
            "arc" => SchematicKeyword::Arc,
            "at" => SchematicKeyword::At,
            "atomic" => SchematicKeyword::Atomic,
            "background" => SchematicKeyword::Background,
            "bezier" => SchematicKeyword::Bezier,
            "bidirectional" => SchematicKeyword::Bidirectional,
            "bitmap" => SchematicKeyword::Bitmap,
            "body_style" => SchematicKeyword::BodyStyle,
            "body_styles" => SchematicKeyword::BodyStyles,
            "bold" => SchematicKeyword::Bold,
            "border" => SchematicKeyword::Border,
            "bottom" => SchematicKeyword::Bottom,
            "bus" => SchematicKeyword::Bus,
            "bus_alias" => SchematicKeyword::BusAlias,
            "bus_entry" => SchematicKeyword::BusEntry,
            "cells" => SchematicKeyword::Cells,
            "center" => SchematicKeyword::Center,
            "checksum" => SchematicKeyword::Checksum,
            "circle" => SchematicKeyword::Circle,
            "clock" => SchematicKeyword::Clock,
            "clock_low" => SchematicKeyword::ClockLow,
            "color" => SchematicKeyword::Color,
            "cols" => SchematicKeyword::Cols,
            "column_count" => SchematicKeyword::ColumnCount,
            "column_widths" => SchematicKeyword::ColumnWidths,
            "comment" => SchematicKeyword::Comment,
            "company" => SchematicKeyword::Company,
            "convert" => SchematicKeyword::Convert,
            "cross_hatch" => SchematicKeyword::CrossHatch,
            "data" => SchematicKeyword::Data,
            "date" => SchematicKeyword::Date,
            "default" => SchematicKeyword::Default,
            "default_instance" => SchematicKeyword::DefaultInstance,
            "demorgan" => SchematicKeyword::Demorgan,
            "diameter" => SchematicKeyword::Diameter,
            "diamond" => SchematicKeyword::Diamond,
            "directive_label" => SchematicKeyword::DirectiveLabel,
            "dnp" => SchematicKeyword::Dnp,
            "do_not_autoplace" => SchematicKeyword::DoNotAutoplace,
            "dot" => SchematicKeyword::Dot,
            "duplicate_pin_numbers_are_jumpers" => SchematicKeyword::DuplicatePinNumbersAreJumpers,
            "edge_clock_high" => SchematicKeyword::EdgeClockHigh,
            "effects" => SchematicKeyword::Effects,
            "ellipse" => SchematicKeyword::Ellipse,
            "ellipse_arc" => SchematicKeyword::EllipseArc,
            "embedded_fonts" => SchematicKeyword::EmbeddedFonts,
            "embedded_files" => SchematicKeyword::EmbeddedFiles,
            "end" => SchematicKeyword::End,
            "end_angle" => SchematicKeyword::EndAngle,
            "extends" => SchematicKeyword::Extends,
            "external" => SchematicKeyword::External,
            "exclude_from_sim" => SchematicKeyword::ExcludeFromSim,
            "face" => SchematicKeyword::Face,
            "field" => SchematicKeyword::Field,
            "fields_autoplaced" => SchematicKeyword::FieldsAutoplaced,
            "file" => SchematicKeyword::File,
            "fill" => SchematicKeyword::Fill,
            "font" => SchematicKeyword::Font,
            "footprint" => SchematicKeyword::Footprint,
            "free" => SchematicKeyword::Free,
            "generator" => SchematicKeyword::Generator,
            "generator_version" => SchematicKeyword::GeneratorVersion,
            "global" => SchematicKeyword::Global,
            "global_label" => SchematicKeyword::GlobalLabel,
            "group" => SchematicKeyword::Group,
            "hatch" => SchematicKeyword::Hatch,
            "header" => SchematicKeyword::Header,
            "hide" => SchematicKeyword::Hide,
            "hierarchical_label" => SchematicKeyword::HierarchicalLabel,
            "hint_alt_swap" => SchematicKeyword::HintAltSwap,
            "hint_pin_swap" => SchematicKeyword::HintPinSwap,
            "host" => SchematicKeyword::Host,
            "href" => SchematicKeyword::Href,
            "id" => SchematicKeyword::Id,
            "image" => SchematicKeyword::Image,
            "input" => SchematicKeyword::Input,
            "input_low" => SchematicKeyword::InputLow,
            "instances" => SchematicKeyword::Instances,
            "inverted" => SchematicKeyword::Inverted,
            "inverted_clock" => SchematicKeyword::InvertedClock,
            "in_bom" => SchematicKeyword::InBom,
            "in_pos_files" => SchematicKeyword::InPosFiles,
            "iref" => SchematicKeyword::Iref,
            "italic" => SchematicKeyword::Italic,
            "jumper_pin_groups" => SchematicKeyword::JumperPinGroups,
            "junction" => SchematicKeyword::Junction,
            "justify" => SchematicKeyword::Justify,
            "kicad_sch" => SchematicKeyword::KicadSch,
            "kicad_symbol_lib" => SchematicKeyword::KicadSymbolLib,
            "label" => SchematicKeyword::Label,
            "left" => SchematicKeyword::Left,
            "length" => SchematicKeyword::Length,
            "lib_id" => SchematicKeyword::LibId,
            "lib_name" => SchematicKeyword::LibName,
            "lib_symbols" => SchematicKeyword::LibSymbols,
            "line" => SchematicKeyword::Line,
            "line_spacing" => SchematicKeyword::LineSpacing,
            "local" => SchematicKeyword::Local,
            "locked" => SchematicKeyword::Locked,
            "major_radius" => SchematicKeyword::MajorRadius,
            "margins" => SchematicKeyword::Margins,
            "members" => SchematicKeyword::Members,
            "mid" => SchematicKeyword::Mid,
            "minor_radius" => SchematicKeyword::MinorRadius,
            "mirror" => SchematicKeyword::Mirror,
            "name" => SchematicKeyword::Name,
            "net_class" => SchematicKeyword::NetClass,
            "netclass_flag" => SchematicKeyword::NetclassFlag,
            "no" => SchematicKeyword::No,
            "no_connect" => SchematicKeyword::NoConnect,
            "non_logic" => SchematicKeyword::NonLogic,
            "none" => SchematicKeyword::None,
            "number" => SchematicKeyword::Number,
            "offset" => SchematicKeyword::Offset,
            "on_board" => SchematicKeyword::OnBoard,
            "open_collector" => SchematicKeyword::OpenCollector,
            "open_emitter" => SchematicKeyword::OpenEmitter,
            "outline" => SchematicKeyword::Outline,
            "output_low" => SchematicKeyword::OutputLow,
            "unconnected" => SchematicKeyword::Unconnected,
            "output" => SchematicKeyword::Output,
            "page" => SchematicKeyword::Page,
            "paper" => SchematicKeyword::Paper,
            "passive" => SchematicKeyword::Passive,
            "passthrough" => SchematicKeyword::Passthrough,
            "path" => SchematicKeyword::Path,
            "pin" => SchematicKeyword::Pin,
            "pin_del" => SchematicKeyword::PinDel,
            "pin_names" => SchematicKeyword::PinNames,
            "pin_numbers" => SchematicKeyword::PinNumbers,
            "pin_merge" => SchematicKeyword::PinMerge,
            "pin_rename" => SchematicKeyword::PinRename,
            "polyline" => SchematicKeyword::Polyline,
            "portrait" => SchematicKeyword::Portrait,
            "power" => SchematicKeyword::Power,
            "power_in" => SchematicKeyword::PowerIn,
            "power_out" => SchematicKeyword::PowerOut,
            "private" => SchematicKeyword::Private,
            "project" => SchematicKeyword::Project,
            "property" => SchematicKeyword::Property,
            "property_del" => SchematicKeyword::PropertyDel,
            "pts" => SchematicKeyword::Pts,
            "radius" => SchematicKeyword::Radius,
            "rectangle" => SchematicKeyword::Rectangle,
            "reference" => SchematicKeyword::Reference,
            "required" => SchematicKeyword::Required,
            "rev" => SchematicKeyword::Rev,
            "reverse_hatch" => SchematicKeyword::ReverseHatch,
            "right" => SchematicKeyword::Right,
            "rotation_angle" => SchematicKeyword::RotationAngle,
            "round" => SchematicKeyword::Round,
            "rows" => SchematicKeyword::Rows,
            "row_heights" => SchematicKeyword::RowHeights,
            "rule_area" => SchematicKeyword::RuleArea,
            "scale" => SchematicKeyword::Scale,
            "separators" => SchematicKeyword::Separators,
            "shape" => SchematicKeyword::Shape,
            "sheet" => SchematicKeyword::Sheet,
            "sheet_instances" => SchematicKeyword::SheetInstances,
            "show_name" => SchematicKeyword::ShowName,
            "size" => SchematicKeyword::Size,
            "from" => SchematicKeyword::From,
            "net_chain" => SchematicKeyword::NetChain,
            "nets" => SchematicKeyword::Nets,
            "to" => SchematicKeyword::To,
            "span" => SchematicKeyword::Span,
            "start" => SchematicKeyword::Start,
            "start_angle" => SchematicKeyword::StartAngle,
            "stroke" => SchematicKeyword::Stroke,
            "symbol" => SchematicKeyword::Symbol,
            "symbol_instances" => SchematicKeyword::SymbolInstances,
            "table" => SchematicKeyword::Table,
            "table_cell" => SchematicKeyword::TableCell,
            "text" => SchematicKeyword::Text,
            "text_box" => SchematicKeyword::TextBox,
            "thickness" => SchematicKeyword::Thickness,
            "title" => SchematicKeyword::Title,
            "title_block" => SchematicKeyword::TitleBlock,
            "top" => SchematicKeyword::Top,
            "tri_state" => SchematicKeyword::TriState,
            "type" => SchematicKeyword::Type,
            "unit" => SchematicKeyword::Unit,
            "unit_name" => SchematicKeyword::UnitName,
            "unspecified" => SchematicKeyword::Unspecified,
            "uuid" => SchematicKeyword::Uuid,
            "value" => SchematicKeyword::Value,
            "variant" => SchematicKeyword::Variant,
            "version" => SchematicKeyword::Version,
            "width" => SchematicKeyword::Width,
            "wire" => SchematicKeyword::Wire,
            "xy" => SchematicKeyword::Xy,
            "x" => SchematicKeyword::X,
            "y" => SchematicKeyword::Y,
            "yes" => SchematicKeyword::Yes,
            _ => return None,
        })
    }

    fn name(&self) -> &'static str {
        match self {
            SchematicKeyword::Alternate => "alternate",
            SchematicKeyword::Anchor => "anchor",
            SchematicKeyword::Angles => "angles",
            SchematicKeyword::Arc => "arc",
            SchematicKeyword::At => "at",
            SchematicKeyword::Atomic => "atomic",
            SchematicKeyword::Background => "background",
            SchematicKeyword::Bezier => "bezier",
            SchematicKeyword::Bidirectional => "bidirectional",
            SchematicKeyword::Bitmap => "bitmap",
            SchematicKeyword::BodyStyle => "body_style",
            SchematicKeyword::BodyStyles => "body_styles",
            SchematicKeyword::Bold => "bold",
            SchematicKeyword::Border => "border",
            SchematicKeyword::Bottom => "bottom",
            SchematicKeyword::Bus => "bus",
            SchematicKeyword::BusAlias => "bus_alias",
            SchematicKeyword::BusEntry => "bus_entry",
            SchematicKeyword::Cells => "cells",
            SchematicKeyword::Center => "center",
            SchematicKeyword::Checksum => "checksum",
            SchematicKeyword::Circle => "circle",
            SchematicKeyword::Clock => "clock",
            SchematicKeyword::ClockLow => "clock_low",
            SchematicKeyword::Color => "color",
            SchematicKeyword::Cols => "cols",
            SchematicKeyword::ColumnCount => "column_count",
            SchematicKeyword::ColumnWidths => "column_widths",
            SchematicKeyword::Comment => "comment",
            SchematicKeyword::Company => "company",
            SchematicKeyword::Convert => "convert",
            SchematicKeyword::CrossHatch => "cross_hatch",
            SchematicKeyword::Data => "data",
            SchematicKeyword::Date => "date",
            SchematicKeyword::Default => "default",
            SchematicKeyword::DefaultInstance => "default_instance",
            SchematicKeyword::Demorgan => "demorgan",
            SchematicKeyword::Diameter => "diameter",
            SchematicKeyword::Diamond => "diamond",
            SchematicKeyword::DirectiveLabel => "directive_label",
            SchematicKeyword::Dnp => "dnp",
            SchematicKeyword::DoNotAutoplace => "do_not_autoplace",
            SchematicKeyword::Dot => "dot",
            SchematicKeyword::DuplicatePinNumbersAreJumpers => "duplicate_pin_numbers_are_jumpers",
            SchematicKeyword::EdgeClockHigh => "edge_clock_high",
            SchematicKeyword::Effects => "effects",
            SchematicKeyword::Ellipse => "ellipse",
            SchematicKeyword::EllipseArc => "ellipse_arc",
            SchematicKeyword::EmbeddedFonts => "embedded_fonts",
            SchematicKeyword::EmbeddedFiles => "embedded_files",
            SchematicKeyword::End => "end",
            SchematicKeyword::EndAngle => "end_angle",
            SchematicKeyword::Extends => "extends",
            SchematicKeyword::External => "external",
            SchematicKeyword::ExcludeFromSim => "exclude_from_sim",
            SchematicKeyword::Face => "face",
            SchematicKeyword::Field => "field",
            SchematicKeyword::FieldsAutoplaced => "fields_autoplaced",
            SchematicKeyword::File => "file",
            SchematicKeyword::Fill => "fill",
            SchematicKeyword::Font => "font",
            SchematicKeyword::Footprint => "footprint",
            SchematicKeyword::Free => "free",
            SchematicKeyword::Generator => "generator",
            SchematicKeyword::GeneratorVersion => "generator_version",
            SchematicKeyword::Global => "global",
            SchematicKeyword::GlobalLabel => "global_label",
            SchematicKeyword::Group => "group",
            SchematicKeyword::Hatch => "hatch",
            SchematicKeyword::Header => "header",
            SchematicKeyword::Hide => "hide",
            SchematicKeyword::HierarchicalLabel => "hierarchical_label",
            SchematicKeyword::HintAltSwap => "hint_alt_swap",
            SchematicKeyword::HintPinSwap => "hint_pin_swap",
            SchematicKeyword::Host => "host",
            SchematicKeyword::Href => "href",
            SchematicKeyword::Id => "id",
            SchematicKeyword::Image => "image",
            SchematicKeyword::Input => "input",
            SchematicKeyword::InputLow => "input_low",
            SchematicKeyword::Instances => "instances",
            SchematicKeyword::Inverted => "inverted",
            SchematicKeyword::InvertedClock => "inverted_clock",
            SchematicKeyword::InBom => "in_bom",
            SchematicKeyword::InPosFiles => "in_pos_files",
            SchematicKeyword::Iref => "iref",
            SchematicKeyword::Italic => "italic",
            SchematicKeyword::JumperPinGroups => "jumper_pin_groups",
            SchematicKeyword::Junction => "junction",
            SchematicKeyword::Justify => "justify",
            SchematicKeyword::KicadSch => "kicad_sch",
            SchematicKeyword::KicadSymbolLib => "kicad_symbol_lib",
            SchematicKeyword::Label => "label",
            SchematicKeyword::Left => "left",
            SchematicKeyword::Length => "length",
            SchematicKeyword::LibId => "lib_id",
            SchematicKeyword::LibName => "lib_name",
            SchematicKeyword::LibSymbols => "lib_symbols",
            SchematicKeyword::Line => "line",
            SchematicKeyword::LineSpacing => "line_spacing",
            SchematicKeyword::Local => "local",
            SchematicKeyword::Locked => "locked",
            SchematicKeyword::MajorRadius => "major_radius",
            SchematicKeyword::Margins => "margins",
            SchematicKeyword::Members => "members",
            SchematicKeyword::Mid => "mid",
            SchematicKeyword::MinorRadius => "minor_radius",
            SchematicKeyword::Mirror => "mirror",
            SchematicKeyword::Name => "name",
            SchematicKeyword::NetClass => "net_class",
            SchematicKeyword::NetclassFlag => "netclass_flag",
            SchematicKeyword::No => "no",
            SchematicKeyword::NoConnect => "no_connect",
            SchematicKeyword::NonLogic => "non_logic",
            SchematicKeyword::None => "none",
            SchematicKeyword::Number => "number",
            SchematicKeyword::Offset => "offset",
            SchematicKeyword::OnBoard => "on_board",
            SchematicKeyword::OpenCollector => "open_collector",
            SchematicKeyword::OpenEmitter => "open_emitter",
            SchematicKeyword::Outline => "outline",
            SchematicKeyword::OutputLow => "output_low",
            SchematicKeyword::Unconnected => "unconnected",
            SchematicKeyword::Output => "output",
            SchematicKeyword::Page => "page",
            SchematicKeyword::Paper => "paper",
            SchematicKeyword::Passive => "passive",
            SchematicKeyword::Passthrough => "passthrough",
            SchematicKeyword::Path => "path",
            SchematicKeyword::Pin => "pin",
            SchematicKeyword::PinDel => "pin_del",
            SchematicKeyword::PinNames => "pin_names",
            SchematicKeyword::PinNumbers => "pin_numbers",
            SchematicKeyword::PinMerge => "pin_merge",
            SchematicKeyword::PinRename => "pin_rename",
            SchematicKeyword::Polyline => "polyline",
            SchematicKeyword::Portrait => "portrait",
            SchematicKeyword::Power => "power",
            SchematicKeyword::PowerIn => "power_in",
            SchematicKeyword::PowerOut => "power_out",
            SchematicKeyword::Private => "private",
            SchematicKeyword::Project => "project",
            SchematicKeyword::Property => "property",
            SchematicKeyword::PropertyDel => "property_del",
            SchematicKeyword::Pts => "pts",
            SchematicKeyword::Radius => "radius",
            SchematicKeyword::Rectangle => "rectangle",
            SchematicKeyword::Reference => "reference",
            SchematicKeyword::Required => "required",
            SchematicKeyword::Rev => "rev",
            SchematicKeyword::ReverseHatch => "reverse_hatch",
            SchematicKeyword::Right => "right",
            SchematicKeyword::RotationAngle => "rotation_angle",
            SchematicKeyword::Round => "round",
            SchematicKeyword::Rows => "rows",
            SchematicKeyword::RowHeights => "row_heights",
            SchematicKeyword::RuleArea => "rule_area",
            SchematicKeyword::Scale => "scale",
            SchematicKeyword::Separators => "separators",
            SchematicKeyword::Shape => "shape",
            SchematicKeyword::Sheet => "sheet",
            SchematicKeyword::SheetInstances => "sheet_instances",
            SchematicKeyword::ShowName => "show_name",
            SchematicKeyword::Size => "size",
            SchematicKeyword::From => "from",
            SchematicKeyword::NetChain => "net_chain",
            SchematicKeyword::Nets => "nets",
            SchematicKeyword::To => "to",
            SchematicKeyword::Span => "span",
            SchematicKeyword::Start => "start",
            SchematicKeyword::StartAngle => "start_angle",
            SchematicKeyword::Stroke => "stroke",
            SchematicKeyword::Symbol => "symbol",
            SchematicKeyword::SymbolInstances => "symbol_instances",
            SchematicKeyword::Table => "table",
            SchematicKeyword::TableCell => "table_cell",
            SchematicKeyword::Text => "text",
            SchematicKeyword::TextBox => "text_box",
            SchematicKeyword::Thickness => "thickness",
            SchematicKeyword::Title => "title",
            SchematicKeyword::TitleBlock => "title_block",
            SchematicKeyword::Top => "top",
            SchematicKeyword::TriState => "tri_state",
            SchematicKeyword::Type => "type",
            SchematicKeyword::Unit => "unit",
            SchematicKeyword::UnitName => "unit_name",
            SchematicKeyword::Unspecified => "unspecified",
            SchematicKeyword::Uuid => "uuid",
            SchematicKeyword::Value => "value",
            SchematicKeyword::Variant => "variant",
            SchematicKeyword::Version => "version",
            SchematicKeyword::Width => "width",
            SchematicKeyword::Wire => "wire",
            SchematicKeyword::Xy => "xy",
            SchematicKeyword::X => "x",
            SchematicKeyword::Y => "y",
            SchematicKeyword::Yes => "yes",
        }
    }
}
