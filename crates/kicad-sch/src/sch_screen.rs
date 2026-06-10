//! What a `.kicad_sch` file stores at the top level — the persisted subset
//! of `SCH_SCREEN` (`eeschema/sch_screen.h`) as written by
//! `SCH_IO_KICAD_SEXPR::Format( SCH_SHEET* )`
//! (`eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr.cpp:438`) — and the
//! `.kicad_sym` library top level (`sch_io_kicad_sexpr_lib_cache.cpp`).

use kicad_core::kiid::Kiid;
use kicad_eda::{Color4d, EmbeddedFiles, PageInfo, TitleBlock, COLOR4D_UNSPECIFIED};

use crate::bus_alias::BusAlias;
use crate::lib_symbol::LibSymbol;
use crate::sch_bitmap::SchBitmap;
use crate::sch_bus_entry::SchBusEntry;
use crate::sch_group::SchGroup;
use crate::sch_junction::SchJunction;
use crate::sch_label::{SchDirectiveLabel, SchGlobalLabel, SchHierLabel, SchLabel};
use crate::sch_line::SchLine;
use crate::sch_no_connect::SchNoConnect;
use crate::sch_rule_area::SchRuleArea;
use crate::sch_shape::SchShape;
use crate::sch_sheet::{SchSheet, SchSheetInstance};
use crate::sch_symbol::{SchSymbol, SchSymbolInstance};
use crate::sch_table::SchTable;
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;

/// Any schematic item a `.kicad_sch` file can contain.
///
/// `SCH_MARKER` is runtime-only and never saved
/// (`sch_io_kicad_sexpr.cpp:488`), so it has no variant.
#[derive(Debug, Clone)]
pub enum SchItem {
    Symbol(Box<SchSymbol>),
    Bitmap(SchBitmap),
    Sheet(SchSheet),
    Junction(SchJunction),
    NoConnect(SchNoConnect),
    BusEntry(SchBusEntry),
    Line(SchLine),
    Shape(SchShape),
    RuleArea(SchRuleArea),
    Text(SchText),
    Label(SchLabel),
    GlobalLabel(SchGlobalLabel),
    HierLabel(SchHierLabel),
    DirectiveLabel(SchDirectiveLabel),
    TextBox(SchTextBox),
    Table(SchTable),
    Group(SchGroup),
}

/// File-level `(net_chain …)` record (`eeschema/sch_netchain.h`, written at
/// `sch_io_kicad_sexpr.cpp:558`).  Net chains are schematic-wide state owned
/// by the connection graph; only the serialized fields are modeled.
#[derive(Debug, Clone, PartialEq)]
pub struct SchNetChain {
    /// `m_name`.
    pub name: String,
    /// `(from "ref" "pin")` — terminal A reference / pin number.
    pub from_ref: String,
    pub from_pin: String,
    /// `(to "ref" "pin")` — terminal B reference / pin number.
    pub to_ref: String,
    pub to_pin: String,
    /// `(net_class …)`, empty when unset.
    pub net_class: String,
    /// `(color …)`, UNSPECIFIED when unset.
    pub color: Color4d,
    /// `(nets …)` — persistable member nets (synthetic `__SG_` names are
    /// skipped on save).
    pub nets: Vec<String>,
}

impl SchNetChain {
    /// `SCH_NETCHAIN::SYNTHETIC_NET_PREFIX` (`sch_netchain.h:41`).
    pub const SYNTHETIC_NET_PREFIX: &'static str = "__SG_";

    /// `SCH_NETCHAIN::IsValidName( const wxString& )` (`sch_netchain.h:49`).
    pub fn is_valid_name(name: &str) -> bool {
        if name.is_empty() {
            return false;
        }

        !name
            .chars()
            .any(|c| c == '"' || c == '\'' || c == '(' || c == ')' || c == ' ')
    }
}

impl Default for SchNetChain {
    fn default() -> Self {
        SchNetChain {
            name: String::new(),
            from_ref: String::new(),
            from_pin: String::new(),
            to_ref: String::new(),
            to_pin: String::new(),
            net_class: String::new(),
            color: COLOR4D_UNSPECIFIED,
            nets: Vec::new(),
        }
    }
}

/// A parsed `.kicad_sch` file — the persisted subset of `SCH_SCREEN` plus
/// the file header.
#[derive(Debug, Clone)]
pub struct SchematicFile {
    /// `(version …)` → `SCH_SCREEN::m_fileFormatVersionAtLoad`.
    pub version: i32,
    /// `(generator …)` — "eeschema" when written by KiCad.
    pub generator: String,
    /// `(generator_version …)`.
    pub generator_version: String,
    /// `(uuid …)` → `SCH_SCREEN::m_uuid`.
    pub uuid: Kiid,
    /// `(paper …)` → `SCH_SCREEN::m_paper` (ctor default A4,
    /// `sch_screen.cpp:86`).
    pub paper: PageInfo,
    /// `(title_block …)` → `SCH_SCREEN::m_titles`.
    pub title_block: TitleBlock,
    /// `(lib_symbols …)` → `SCH_SCREEN::m_libSymbols` cache, keyed by the
    /// saved name (which may differ from the LIB_ID when the library symbol
    /// was modified).  Stored as (name, symbol) pairs in file order.
    pub lib_symbols: Vec<(String, LibSymbol)>,
    /// `(bus_alias …)` entries → `SCH_SCREEN::m_aliases`.
    pub bus_aliases: Vec<BusAlias>,
    /// The schematic items, in file order.
    pub items: Vec<SchItem>,
    /// `(net_chain …)` records (version 20260512+; written only by the
    /// first top-level sheet).
    pub net_chains: Vec<SchNetChain>,
    /// `(sheet_instances …)` → root sheet instance(s)
    /// (`SCH_SCREEN::m_sheetInstances`).
    pub sheet_instances: Vec<SchSheetInstance>,
    /// `(symbol_instances …)` → `SCH_SCREEN::m_symbolInstances` (legacy —
    /// modern files store instances inside each symbol, but the table is
    /// still parsed for older versions).
    pub symbol_instances: Vec<SchSymbolInstance>,
    /// `(embedded_fonts …)` / `(embedded_files …)` — schematic-level
    /// embedded data (written only by the first top-level sheet).
    pub embedded_files: EmbeddedFiles,
}

impl Default for SchematicFile {
    fn default() -> Self {
        SchematicFile {
            version: crate::sch_file_versions::SEXPR_SCHEMATIC_FILE_VERSION,
            generator: "eeschema".to_owned(),
            generator_version: String::new(),
            uuid: Kiid::new(),
            paper: PageInfo::default(),
            title_block: TitleBlock::default(),
            lib_symbols: Vec::new(),
            bus_aliases: Vec::new(),
            items: Vec::new(),
            net_chains: Vec::new(),
            sheet_instances: Vec::new(),
            symbol_instances: Vec::new(),
            embedded_files: EmbeddedFiles::default(),
        }
    }
}

impl SchematicFile {
    /// Find a cached library symbol by its saved name.
    pub fn lib_symbol(&self, name: &str) -> Option<&LibSymbol> {
        self.lib_symbols
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| s)
    }
}

/// A parsed `.kicad_sym` symbol library file
/// (`SCH_IO_KICAD_SEXPR_LIB_CACHE::Save`): `(kicad_symbol_lib (version …)
/// (generator …) (generator_version …) symbols…)`.
#[derive(Debug, Clone)]
pub struct SymbolLibFile {
    /// `(version …)`.
    pub version: i32,
    /// `(generator …)` — "kicad_symbol_editor" when written by KiCad.
    pub generator: String,
    /// `(generator_version …)`.
    pub generator_version: String,
    /// The symbols, in file order (derived symbols follow their parents).
    pub symbols: Vec<LibSymbol>,
}

impl Default for SymbolLibFile {
    fn default() -> Self {
        SymbolLibFile {
            version: crate::sch_file_versions::SEXPR_SYMBOL_LIB_FILE_VERSION,
            generator: "kicad_symbol_editor".to_owned(),
            generator_version: String::new(),
            symbols: Vec::new(),
        }
    }
}

impl SymbolLibFile {
    /// Find a symbol by name.
    pub fn symbol(&self, name: &str) -> Option<&LibSymbol> {
        self.symbols.iter().find(|s| s.name == name)
    }
}

impl SchNetChain {
    /// True when the chain has both terminals set (chains missing a
    /// terminal are skipped on save, `sch_io_kicad_sexpr.cpp:570`).
    pub fn has_terminals(&self) -> bool {
        !self.from_ref.is_empty() && !self.to_ref.is_empty()
    }

    /// Construct an empty chain with a name.
    pub fn new(name: &str) -> Self {
        SchNetChain {
            name: name.to_owned(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schematic_file_defaults() {
        let f = SchematicFile::default();
        assert_eq!(f.version, 20260512);
        assert_eq!(f.generator, "eeschema");
        // SCH_SCREEN ctor: A4 paper (sch_screen.cpp:86).
        assert_eq!(f.paper, PageInfo::default());
        assert!(f.items.is_empty());
        assert!(!f.embedded_files.embed_fonts);
    }

    #[test]
    fn symbol_lib_file_defaults() {
        let f = SymbolLibFile::default();
        assert_eq!(f.version, 20260508);
        assert_eq!(f.generator, "kicad_symbol_editor");
    }

    #[test]
    fn net_chain_name_validity() {
        // sch_netchain.h:49
        assert!(SchNetChain::is_valid_name("CHAIN_1"));
        assert!(!SchNetChain::is_valid_name(""));
        assert!(!SchNetChain::is_valid_name("has space"));
        assert!(!SchNetChain::is_valid_name("par(en"));
        assert!(!SchNetChain::is_valid_name("quote\""));
    }
}
