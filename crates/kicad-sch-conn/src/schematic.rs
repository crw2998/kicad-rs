//! The hierarchy container: a loaded schematic project
//! (`eeschema/schematic.cpp`, plus the loader-side fixups from
//! `eeschema/eeschema_helpers.cpp` `LoadSchematic` and
//! `SCH_IO_KICAD_SEXPR::loadHierarchy`).
//!
//! Only the parts connectivity needs are ported: root screen + recursively
//! loaded sub-screens, flattened library symbols and effective pins
//! (`SCH_SYMBOL::UpdatePins`), bus aliases, instance-data fixups and the
//! sheet list.  Project settings / ERC / variants are stubbed.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use kicad_core::kiid::{Kiid, KiidPath};
use kicad_sch::bus_alias::BusAlias;
use kicad_sch::lib_symbol::{LibSymbol, LibSymbolDrawing, LibSymbolOptions};
use kicad_sch::sch_pin::SchPin;
use kicad_sch::sch_screen::{SchItem, SchematicFile};
use kicad_sch::sch_symbol::SchSymbolInstance;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch::SchIoKicadSexprParser;

use crate::sch_sheet_path::{SheetList, SheetNode, SheetPath};
use crate::string_utils::unescape_string;

/// Errors from [`Schematic::load`].
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("i/o error reading {0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("parse error in {0}: {1}")]
    Parse(PathBuf, String),
}

/// One effective pin of a placed symbol — the result of
/// `SCH_SYMBOL::UpdatePins()` (`sch_symbol.cpp:1660`): a schematic pin
/// (number / alt / uuid from the file) resolved against its library pin.
#[derive(Debug, Clone)]
pub struct EffectivePin {
    /// `SCH_PIN::m_number` (always equals the lib pin number after
    /// `UpdatePins`).
    pub number: String,
    /// `SCH_PIN::m_alt` — validated selected alternate (empty if none).
    pub alt: String,
    /// `EDA_ITEM::m_Uuid` of the schematic pin.
    pub uuid: Kiid,
    /// The matching library pin (from the flattened lib symbol), which
    /// carries name, electrical type, position, unit, body style,
    /// visibility and alternates.
    pub lib_pin: SchPin,
}

impl EffectivePin {
    /// `SCH_PIN::GetShownName()` (`sch_pin.cpp:662`): the selected alternate
    /// name wins, else the library pin name.
    pub fn shown_name(&self) -> &str {
        if !self.alt.is_empty() {
            &self.alt
        } else {
            &self.lib_pin.name
        }
    }

    /// `SCH_PIN::GetType()` (`sch_pin.cpp:393`) for an instance pin.
    pub fn pin_type(&self) -> kicad_sch::pin_type::ElectricalPinType {
        if !self.alt.is_empty() {
            if let Some(alt) = self.lib_pin.alternates.get(&self.alt) {
                return alt.pin_type;
            }

            return kicad_sch::pin_type::ElectricalPinType::Unspecified;
        }

        self.lib_pin.pin_type
    }

    /// `SCH_PIN::IsVisible()` resolved through the lib pin.
    pub fn is_visible(&self) -> bool {
        self.lib_pin.hidden != Some(true)
    }
}

/// A placed symbol prepared for connectivity.
#[derive(Debug, Clone)]
pub struct SymbolEntry {
    /// Index of the `SchItem::Symbol` in `Screen::file.items`.
    pub item_idx: usize,
    /// `SCH_SYMBOL::m_part` — flattened library symbol (`LIB_SYMBOL::Flatten`).
    pub lib_symbol: Option<LibSymbol>,
    /// `SCH_SYMBOL::m_pins` after `UpdatePins()`, in the C++ vector order.
    pub pins: Vec<EffectivePin>,
}

/// A loaded `.kicad_sch` file — the connectivity-relevant subset of
/// `SCH_SCREEN`.
#[derive(Debug)]
pub struct Screen {
    /// The parsed file.
    pub file: SchematicFile,
    /// Absolute (normalized) path of the file on disk.
    pub abs_path: PathBuf,
    /// Prepared symbols, in `file.items` order; parallel lookup by item idx.
    pub symbols: Vec<SymbolEntry>,
    pub item_to_symbol: HashMap<usize, usize>,
    /// Number of `SCH_SHEET`s referencing this screen
    /// (`SCH_SCREEN::m_refCount`).
    pub ref_count: i32,
}

impl Screen {
    /// The symbol entry for an item index, if it is a symbol.
    pub fn symbol(&self, item_idx: usize) -> Option<&SymbolEntry> {
        self.item_to_symbol.get(&item_idx).map(|&i| &self.symbols[i])
    }
}

/// `SCHEMATIC` — the loaded hierarchy.
#[derive(Debug)]
pub struct Schematic {
    pub screens: Vec<Screen>,
    /// Index of the root screen (always 0).
    pub root_screen: usize,
    /// UUID of the (virtual) root sheet == root file UUID
    /// (`sch_io_kicad_sexpr_parser.cpp:2886`).
    pub root_uuid: Kiid,
    /// Resolved target screen for each `(screen, sheet item)`; `None` when
    /// the sheet file could not be loaded.
    pub sheet_screens: HashMap<(usize, usize), Option<usize>>,
    /// Instance data of the virtual root sheet (page numbers; the C++ keeps
    /// these on the root `SCH_SHEET` object).
    pub root_instances: Vec<kicad_sch::SchSheetInstance>,
    /// `SCHEMATIC::m_busAliases` — collected from all screens on load, in
    /// load order, deduplicated by (name, members).
    pub bus_aliases: Vec<BusAlias>,
    /// The project name (file stem) used for instance-data fixups.
    pub project_name: String,
}

/// Lexically normalize a path (resolve `.` and `..` without touching the
/// filesystem) so screens shared by several sheets unify.
fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }

    out
}

/// A pluggable backend for the bytes-and-existence side of hierarchy loading.
///
/// `Schematic::load` walks a sheet graph it discovers *during* parsing, reading
/// each sub-sheet file by path and testing whether candidate paths exist. On
/// native targets that is `std::fs`; on `wasm32` there is no OS filesystem, so
/// the wasm bindings inject a reader backed by `kicad-vfs`. The two methods
/// mirror exactly the two `std::fs` touchpoints in the loader
/// (`std::fs::read` and `Path::is_file`), so a native reader that delegates to
/// `std::fs` reproduces the original behavior byte-for-byte.
pub trait SheetReader {
    /// Read an entire file by absolute (lexically-normalized) path.
    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>>;
    /// Whether `path` names a readable regular file (`Path::is_file`).
    fn is_file(&mut self, path: &Path) -> bool;
}

/// The native [`SheetReader`]: plain `std::fs`. Reproduces the historical
/// `Schematic::load` IO behavior exactly.
pub struct StdFsReader;

impl SheetReader for StdFsReader {
    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }
    fn is_file(&mut self, path: &Path) -> bool {
        path.is_file()
    }
}

impl Schematic {
    /// Load a root `.kicad_sch` and the full hierarchy under it
    /// (`SCH_IO_KICAD_SEXPR::loadHierarchy` + the `LoadSchematic` fixups),
    /// reading every file through the OS filesystem.
    ///
    /// Thin wrapper over [`Schematic::load_with`] using [`StdFsReader`]; the
    /// behavior is identical to the historical implementation.
    pub fn load(root: &Path) -> Result<Schematic, LoadError> {
        Schematic::load_with(root, &mut StdFsReader)
    }

    /// Like [`Schematic::load`] but every file read and existence test goes
    /// through the injected [`SheetReader`]. This is the wasm seam: the bindings
    /// crate supplies a reader backed by `kicad-vfs` so hierarchical schematics
    /// load without `std::fs`.
    ///
    /// `root` is still lexically normalized to an absolute path so screens
    /// shared by several sheets unify by path key. An already-absolute `root`
    /// is normalized purely lexically ([`normalize_path`]); only a relative
    /// `root` consults `std::path::absolute` (which needs the OS cwd — and is
    /// `Err(Unsupported)` on `wasm32-unknown-unknown`, so wasm callers must
    /// pass an absolute, `/`-rooted VFS path; the bindings layer does).
    pub fn load_with(root: &Path, reader: &mut dyn SheetReader) -> Result<Schematic, LoadError> {
        // `has_root()`, NOT `is_absolute()`: on wasm32-unknown-unknown
        // `Path::is_absolute("/x")` is false (std requires a Windows-style
        // prefix on targets outside its unix/wasi cfg set), while `has_root`
        // is the portable "starts at /" predicate. On unix the two agree.
        let root = if root.has_root() {
            // Equivalent to `normalize_path(&std::path::absolute(root)?)` for
            // rooted inputs, but pure — `std::path::absolute` itself is
            // `Err(Unsupported)` on wasm32-unknown-unknown even for them.
            normalize_path(root)
        } else {
            normalize_path(&std::path::absolute(root).map_err(|e| LoadError::Io(root.to_owned(), e))?)
        };

        let mut sch = Schematic {
            screens: Vec::new(),
            root_screen: 0,
            root_uuid: Kiid::nil(),
            sheet_screens: HashMap::new(),
            root_instances: Vec::new(),
            bus_aliases: Vec::new(),
            project_name: root
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };

        let mut by_path: HashMap<PathBuf, usize> = HashMap::new();
        sch.load_screen(&root, &mut by_path, reader)?;
        sch.root_uuid = sch.screens[0].file.uuid;

        // Prepare symbols (flattened lib symbols + effective pins).
        for screen in &mut sch.screens {
            prepare_screen_symbols(screen);
        }

        // SCHEMATIC::AddBusAlias via SCH_SCREEN::AddBusAlias: collect all bus
        // aliases, deduplicating identical definitions (schematic.cpp:656).
        for screen in &sch.screens {
            for alias in &screen.file.bus_aliases {
                if !sch
                    .bus_aliases
                    .iter()
                    .any(|a| a.name == alias.name && a.members == alias.members)
                {
                    sch.bus_aliases.push(alias.clone());
                }
            }
        }

        // ---- LoadSchematic fixups (eeschema_helpers.cpp:164) -------------
        let sheet_list = sch.build_sheet_list_sorted_by_page_numbers();

        // sheetList.UpdateSymbolInstanceData( root symbol_instances ) for
        // legacy files (< 20221002).
        if sch.screens[0].file.version < 20221002 {
            let instances: Vec<SchSymbolInstance> = sch.screens[0].file.symbol_instances.clone();
            sch.update_symbol_instance_data(&sheet_list, &instances);
        }

        // sheetList.UpdateSheetInstanceData( root sheet_instances ).
        let sheet_instances: Vec<kicad_sch::SchSheetInstance> =
            sch.screens[0].file.sheet_instances.clone();
        sch.update_sheet_instance_data(&sheet_list, &sheet_instances);

        // screens.FixLegacyPowerSymbolMismatches() for files < 20230221.
        if sch.screens[0].file.version < 20230221 {
            sch.fix_legacy_power_symbol_mismatches();
        }

        // sheetList.CheckForMissingSymbolInstances( projectName ).
        let project_name = sch.project_name.clone();
        sch.check_for_missing_symbol_instances(&sheet_list, &project_name);

        // NOTE(kicad parity): PruneOrphaned{Symbol,Sheet}Instances only
        // removes stale instance data for paths outside the current
        // hierarchy; lookups are by exact path so pruning has no effect on
        // connectivity.  Deliberately not ported (see COVERAGE.md).

        // NOTE(kicad parity): SCH_SHEET_LIST::AnnotatePowerSymbols in master
        // mutates only a local SCH_REFERENCE_LIST (it no longer calls
        // Annotate()), so it has no observable effect; not ported.

        Ok(sch)
    }

    fn load_screen(
        &mut self,
        abs_path: &Path,
        by_path: &mut HashMap<PathBuf, usize>,
        reader: &mut dyn SheetReader,
    ) -> Result<usize, LoadError> {
        if let Some(&idx) = by_path.get(abs_path) {
            self.screens[idx].ref_count += 1;
            return Ok(idx);
        }

        let bytes = reader.read(abs_path).map_err(|e| LoadError::Io(abs_path.to_owned(), e))?;
        let mut parser = SchIoKicadSexprParser::new(&bytes, abs_path.to_string_lossy());
        let file = parser
            .parse_schematic()
            .map_err(|e| LoadError::Parse(abs_path.to_owned(), e.to_string()))?;

        let idx = self.screens.len();
        self.screens.push(Screen {
            file,
            abs_path: abs_path.to_owned(),
            symbols: Vec::new(),
            item_to_symbol: HashMap::new(),
            ref_count: 1,
        });
        by_path.insert(abs_path.to_owned(), idx);

        // Recurse into sub-sheets (loadHierarchy).  Iterate sheet items in
        // file order.
        let dir = abs_path.parent().map(|p| p.to_owned()).unwrap_or_default();
        let sheet_items: Vec<(usize, String)> = self.screens[idx]
            .file
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                SchItem::Sheet(sheet) => Some((i, sheet.file_name().to_owned())),
                _ => None,
            })
            .collect();

        for (item_idx, file_name) in sheet_items {
            // SCH_SHEET::SetFileName normalizes to unix separators.
            let file_name = file_name.replace('\\', "/");
            let target = {
                let p = Path::new(&file_name);

                // `has_root`, not `is_absolute`: see `load_with` (wasm32).
                if p.has_root() {
                    normalize_path(p)
                } else {
                    normalize_path(&dir.join(p))
                }
            };

            let resolved = if reader.is_file(&target) {
                // Simple recursion guard, mirroring the one in
                // SCH_SHEET_LIST::BuildSheetList: a sheet cannot directly
                // include its own file (deeper recursion is caught when
                // building sheet paths).
                Some(self.load_screen(&target, by_path, reader)?)
            } else {
                None
            };

            self.sheet_screens.insert((idx, item_idx), resolved);
        }

        Ok(idx)
    }

    /// `SCHEMATIC::BuildSheetListSortedByPageNumbers()` (`schematic.cpp:2135`).
    pub fn build_sheet_list_sorted_by_page_numbers(&self) -> SheetList {
        let mut list = SheetList::build(self);
        list.sort_by_page_numbers(self, true);
        list
    }

    /// `SCHEMATIC::GetBusAlias` lookup helper (last definition wins, like
    /// the C++ `m_bus_alias_cache` rebuild).
    pub fn bus_alias(&self, name: &str) -> Option<&BusAlias> {
        self.bus_aliases.iter().rev().find(|a| a.name == name)
    }

    // ---- accessors used throughout connectivity -------------------------

    /// Resolved target screen of a sheet item.
    pub fn sheet_target_screen(&self, owner_screen: usize, item_idx: usize) -> Option<usize> {
        self.sheet_screens
            .get(&(owner_screen, item_idx))
            .copied()
            .flatten()
    }

    /// The `SchSheet` for a sheet node.
    pub fn sheet_item(&self, node: &SheetNode) -> Option<&kicad_sch::SchSheet> {
        if node.is_root() {
            return None;
        }

        match &self.screens[node.owner_screen].file.items[node.item_idx] {
            SchItem::Sheet(sheet) => Some(sheet),
            _ => None,
        }
    }

    fn sheet_item_mut(&mut self, node: &SheetNode) -> Option<&mut kicad_sch::SchSheet> {
        if node.is_root() {
            return None;
        }

        match &mut self.screens[node.owner_screen].file.items[node.item_idx] {
            SchItem::Sheet(sheet) => Some(sheet),
            _ => None,
        }
    }

    /// `SCH_SHEET::getPageNumber( const KIID_PATH& )` (`sch_sheet.cpp`),
    /// including the virtual-root storage.
    pub fn sheet_page_number(&self, node: &SheetNode, parent_path: &KiidPath) -> String {
        let instances = if node.is_root() {
            &self.root_instances
        } else {
            match self.sheet_item(node) {
                Some(sheet) => &sheet.instances,
                None => return String::new(),
            }
        };

        instances
            .iter()
            .find(|i| &i.path == parent_path)
            .map(|i| i.page_number.clone())
            .unwrap_or_default()
    }

    /// `SCH_SHEET::addInstance` + `setPageNumber`
    /// (`SCH_SHEET_PATH::SetPageNumber`, `sch_sheet_path.cpp:773`).
    pub fn set_sheet_page_number(&mut self, node: &SheetNode, parent_path: &KiidPath, page: &str) {
        let instances = if node.is_root() {
            &mut self.root_instances
        } else {
            match self.sheet_item_mut(node) {
                Some(sheet) => &mut sheet.instances,
                None => return,
            }
        };

        if let Some(inst) = instances.iter_mut().find(|i| &i.path == parent_path) {
            inst.page_number = page.to_owned();
        } else {
            instances.push(kicad_sch::SchSheetInstance {
                path: parent_path.clone(),
                page_number: page.to_owned(),
                ..Default::default()
            });
        }
    }

    /// `SCH_SHEET::GetName()` resolved like `GetField( SHEET_NAME
    /// )->GetShownText( false )` — i.e. unescaped.
    pub fn sheet_shown_name(&self, node: &SheetNode) -> String {
        match self.sheet_item(node) {
            // NOTE(kicad parity): ${var} text-variable expansion in sheet
            // names is not ported (see COVERAGE.md).
            Some(sheet) => unescape_string(sheet.name()),
            None => String::new(),
        }
    }

    // ---- LoadSchematic fixups -------------------------------------------

    /// `SCH_SHEET_LIST::UpdateSymbolInstanceData` (`sch_sheet_path.cpp:1557`).
    fn update_symbol_instance_data(
        &mut self,
        sheet_list: &SheetList,
        symbol_instances: &[SchSymbolInstance],
    ) {
        for path in &sheet_list.paths {
            let Some(screen_idx) = path.last_screen() else {
                continue;
            };

            let sheet_kiid_path = path.kiid_path();
            let symbol_items: Vec<usize> = self.screens[screen_idx]
                .file
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| matches!(item, SchItem::Symbol(_)).then_some(i))
                .collect();

            for item_idx in symbol_items {
                let SchItem::Symbol(symbol) = &mut self.screens[screen_idx].file.items[item_idx]
                else {
                    continue;
                };

                let mut with_symbol = sheet_kiid_path.clone();
                with_symbol.0.push(symbol.common.uuid);

                let Some(instance) = symbol_instances.iter().find(|r| r.path == with_symbol)
                else {
                    continue;
                };

                // AddHierarchicalReference( sheetPath.Path(), ref, unit ):
                // removes existing, appends; first instance also updates the
                // REFERENCE field / m_unit — and then the field is set
                // explicitly anyway.
                let mut new_instance = SchSymbolInstance::new();
                new_instance.path = sheet_kiid_path.clone();
                new_instance.reference = instance.reference.clone();
                new_instance.unit = instance.unit;
                symbol.add_hierarchical_reference(new_instance);

                let reference = instance.reference.clone();

                if let Some(field) = symbol.field_mut(FieldT::Reference) {
                    field.set_text(&reference);
                }

                symbol.update_prefix();
            }
        }
    }

    /// `SCH_SHEET_LIST::UpdateSheetInstanceData` (`sch_sheet_path.cpp:1605`),
    /// plus the modern-file rule that an empty-path instance applies to the
    /// virtual root (`sch_io_kicad_sexpr_parser.cpp:2665`).
    fn update_sheet_instance_data(
        &mut self,
        sheet_list: &SheetList,
        sheet_instances: &[kicad_sch::SchSheetInstance],
    ) {
        let modern = self.screens[0].file.version >= 20221110;

        for instance in sheet_instances {
            if modern && instance.path.0.is_empty() {
                // Root page number.
                let root_node = SheetNode::root(self.root_screen);
                self.set_sheet_page_number(&root_node, &KiidPath::new(), &instance.page_number);
            }
        }

        for path in &sheet_list.paths {
            let kiid_path = path.kiid_path();

            let Some(instance) = sheet_instances.iter().find(|r| r.path == kiid_path) else {
                continue;
            };

            // SCH_SHEET_PATH::SetPageNumber: parent path = Path() minus the
            // last entry.
            let mut parent = kiid_path.clone();
            parent.0.pop();

            let node = *path.nodes.last().expect("sheet paths are never empty");
            self.set_sheet_page_number(&node, &parent, &instance.page_number);
        }
    }

    /// `SCH_SCREEN::FixLegacyPowerSymbolMismatches` (`sch_screen.cpp:1545`).
    fn fix_legacy_power_symbol_mismatches(&mut self) {
        for screen in &mut self.screens {
            for entry in &mut screen.symbols {
                let Some(lib) = &entry.lib_symbol else { continue };

                if !lib.is_global_power() {
                    continue;
                }

                // GetAllLibPins()[0]: first pin of the flattened lib symbol.
                let Some(first_pin) = entry.pins.first() else { continue };

                let is_power_in = first_pin.lib_pin.pin_type
                    == kicad_sch::pin_type::ElectricalPinType::PowerIn;
                let invisible = first_pin.lib_pin.hidden == Some(true);

                // SCH_PIN::IsGlobalPower() on the lib pin: power-in + parent
                // is global power.
                if is_power_in && invisible {
                    let name = first_pin.lib_pin.name.clone();
                    let SchItem::Symbol(symbol) = &mut screen.file.items[entry.item_idx] else {
                        continue;
                    };

                    if let Some(field) = symbol.field_mut(FieldT::Value) {
                        field.set_text(&name);
                    }
                }
            }
        }
    }

    /// `SCH_SHEET_PATH::CheckForMissingSymbolInstances`
    /// (`sch_sheet_path.cpp:864`) over the whole list.
    fn check_for_missing_symbol_instances(&mut self, sheet_list: &SheetList, project_name: &str) {
        if project_name.is_empty() {
            return;
        }

        for path in &sheet_list.paths {
            let Some(screen_idx) = path.last_screen() else {
                continue;
            };

            let kiid_path = path.kiid_path();
            let ref_count = self.screens[screen_idx].ref_count;
            let version = self.screens[screen_idx].file.version;

            let symbol_items: Vec<usize> = self.screens[screen_idx]
                .file
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| matches!(item, SchItem::Symbol(_)).then_some(i))
                .collect();

            for item_idx in symbol_items {
                let SchItem::Symbol(symbol) = &mut self.screens[screen_idx].file.items[item_idx]
                else {
                    continue;
                };

                if symbol.instance(&kiid_path).is_some() {
                    continue;
                }

                let mut instance = SchSymbolInstance::new();

                if ref_count <= 1 && version <= 20200310 {
                    // Legacy non-shared screens: reference field + unit.
                    instance.reference = symbol
                        .field(FieldT::Reference)
                        .map(|f| f.text.text.clone())
                        .unwrap_or_default();
                    instance.unit = symbol.common.unit;
                } else if !symbol.instances.is_empty() {
                    // Prefer an instance from the current project.
                    let source = symbol
                        .instances
                        .iter()
                        .find(|i| i.project_name == project_name)
                        .unwrap_or(&symbol.instances[0]);
                    instance = source.clone();
                } else {
                    instance.reference = symbol
                        .field(FieldT::Reference)
                        .map(|f| f.text.text.clone())
                        .unwrap_or_default();
                    instance.unit = symbol.common.unit;
                }

                instance.project_name = project_name.to_owned();
                instance.path = kiid_path.clone();
                symbol.add_hierarchical_reference(instance);
            }
        }
    }

    // ---- symbol accessors (SCH_SYMBOL methods needing the hierarchy) ----

    /// `SCH_SYMBOL::GetRef( const SCH_SHEET_PATH*, bool aIncludeUnit )`
    /// (`sch_symbol.cpp:884`).
    pub fn symbol_ref(&self, screen: usize, entry: &SymbolEntry, path: &SheetPath, include_unit: bool) -> String {
        let SchItem::Symbol(symbol) = &self.screens[screen].file.items[entry.item_idx] else {
            return String::new();
        };

        let kiid_path = path.kiid_path();
        let mut reference = String::new();
        let mut sub_ref = String::new();

        for instance in &symbol.instances {
            if instance.path == kiid_path {
                reference = instance.reference.clone();
                sub_ref = self.sub_reference(entry, instance.unit, true);
                break;
            }
        }

        if reference.is_empty() {
            if let Some(field) = symbol.field(FieldT::Reference) {
                if !field.text.text.is_empty() {
                    reference = field.text.text.clone();
                }
            }
        }

        if reference.is_empty() {
            // UTIL::GetRefDesUnannotated( m_prefix ): prefix + '?'.
            reference = format!("{}?", get_ref_des_prefix(&symbol.prefix));
        }

        let unit_count = entry
            .lib_symbol
            .as_ref()
            .map(|l| l.unit_count)
            .unwrap_or(0);

        if include_unit && unit_count > 1 {
            reference.push_str(&sub_ref);
        }

        reference
    }

    /// `SCH_SYMBOL::SubReference` (`sch_symbol.cpp:1132`) with the default
    /// schematic settings (separator 0, first id 'A').
    fn sub_reference(&self, entry: &SymbolEntry, unit: i32, _add_separator: bool) -> String {
        if unit < 1 {
            // SCHEMATIC_SETTINGS::SubReference returns "" for unit < 1.
            return String::new();
        }

        if let Some(lib) = &entry.lib_symbol {
            if let Some(name) = lib.unit_display_names.get(&unit) {
                if !name.is_empty() {
                    // Separator default is 0 → nothing prepended.
                    return name.clone();
                }
            }
        }

        // NOTE(kicad parity): project SCHEMATIC_SETTINGS may override the
        // subpart separator / first id; the defaults (0 / 'A') are used.
        LibSymbol::letter_sub_reference(unit, 'A')
    }

    /// `SCH_SYMBOL::GetUnitSelection` (`sch_symbol.cpp`).
    pub fn symbol_unit_selection(&self, screen: usize, entry: &SymbolEntry, path: &SheetPath) -> i32 {
        let SchItem::Symbol(symbol) = &self.screens[screen].file.items[entry.item_idx] else {
            return 1;
        };

        let kiid_path = path.kiid_path();

        for instance in &symbol.instances {
            if instance.path == kiid_path {
                return instance.unit;
            }
        }

        symbol.common.unit
    }

    /// `SCH_SYMBOL::IsAnnotated( const SCH_SHEET_PATH* )`
    /// (`sch_symbol.cpp:1091`).
    pub fn symbol_is_annotated(&self, screen: usize, entry: &SymbolEntry, path: &SheetPath) -> bool {
        let SchItem::Symbol(symbol) = &self.screens[screen].file.items[entry.item_idx] else {
            return false;
        };

        let kiid_path = path.kiid_path();

        for instance in &symbol.instances {
            if instance.path == kiid_path {
                return !instance.reference.is_empty() && !instance.reference.ends_with('?');
            }
        }

        false
    }

    /// `SCH_SYMBOL::GetValue( true, &path, false )` resolved like
    /// `SCH_FIELD::GetShownText` — i.e. unescaped.
    pub fn symbol_value(&self, screen: usize, entry: &SymbolEntry, _path: &SheetPath) -> String {
        let SchItem::Symbol(symbol) = &self.screens[screen].file.items[entry.item_idx] else {
            return String::new();
        };

        // NOTE(kicad parity): ${var} expansion and variant field overrides
        // are not ported (see COVERAGE.md).
        symbol
            .field(FieldT::Value)
            .map(|f| unescape_string(&f.text.text))
            .unwrap_or_default()
    }
}

/// `UTIL::GetRefDesPrefix` (`common/refdes_utils.cpp`): strip trailing
/// digits / '?' / '*'.
fn get_ref_des_prefix(source: &str) -> String {
    let mut prefix = source.to_owned();

    while let Some(last) = prefix.chars().last() {
        if last.is_ascii_digit() || last == '?' || last == '*' {
            prefix.pop();
        } else {
            break;
        }
    }

    prefix
}

/// `LIB_SYMBOL::Flatten()` (`lib_symbol.cpp`): resolve the `extends` chain
/// within the screen's lib-symbol cache and merge fields downward.
fn flatten_lib_symbol(cache: &[(String, LibSymbol)], symbol: &LibSymbol) -> LibSymbol {
    if symbol.parent_name.is_empty() {
        return symbol.clone();
    }

    // Build the parent chain (cycle-safe).
    let find_parent = |child: &LibSymbol| -> Option<&LibSymbol> {
        // Schematic caches key symbols by their full name (usually
        // "lib:item"); `extends` references the bare parent name within the
        // same library.
        let direct = cache.iter().find(|(n, _)| *n == child.parent_name);

        if let Some((_, sym)) = direct {
            return Some(sym);
        }

        let qualified = format!("{}:{}", child.lib_id.library_name, child.parent_name);
        cache.iter().find(|(n, _)| *n == qualified).map(|(_, s)| s)
    };

    let mut chain: Vec<&LibSymbol> = Vec::new();
    let mut visited: Vec<*const LibSymbol> = vec![symbol as *const _];
    let mut parent = find_parent(symbol);

    while let Some(p) = parent {
        if visited.contains(&(p as *const _)) {
            break;
        }

        visited.push(p as *const _);
        chain.push(p);
        parent = find_parent(p);
    }

    if chain.is_empty() {
        // Parent undefined: the C++ returns null and the symbol keeps no
        // lib link; returning the derived symbol unchanged is the closest
        // data-model equivalent.
        return symbol.clone();
    }

    // Start from the root and apply overrides down the chain.
    let mut flat = chain.last().copied().expect("chain not empty").clone();

    let is_mandatory = |id: FieldT| kicad_sch::template_fieldnames::MANDATORY_FIELDS.contains(&id);

    let apply_overrides = |flat: &mut LibSymbol, derived: &LibSymbol| {
        // Mandatory fields: override when the derived text is non-empty.
        for field in &derived.fields {
            if is_mandatory(field.id) {
                if !field.text.text.is_empty() {
                    if let Some(dst) = flat.field_mut(field.id) {
                        *dst = field.clone();
                    } else {
                        flat.fields.push(field.clone());
                    }
                }
            } else {
                // Non-mandatory fields: replace by name.
                if let Some(dst) = flat
                    .fields
                    .iter_mut()
                    .find(|f| !is_mandatory(f.id) && f.name == field.name)
                {
                    *dst = field.clone();
                } else {
                    flat.fields.push(field.clone());
                }
            }
        }

        if !derived.key_words.is_empty() {
            flat.key_words = derived.key_words.clone();
        }

        if !derived.fp_filters.is_empty() {
            flat.fp_filters = derived.fp_filters.clone();
        }
    };

    for derived in chain.iter().rev().skip(1) {
        apply_overrides(&mut flat, derived);
    }

    apply_overrides(&mut flat, symbol);

    flat.name = symbol.name.clone();
    flat.lib_id = symbol.lib_id.clone();
    flat.parent_name = String::new();

    // NOTE(kicad parity): IsGlobalPower()/IsLocalPower() on a derived symbol
    // resolve through the *root* symbol, so the flattened copy keeps the
    // root's m_options (the clone above already does).
    flat
}

/// `SCH_SYMBOL::UpdatePins()` (`sch_symbol.cpp:1660`) — build the effective
/// pin list for a placed symbol from the flattened library symbol.
fn update_pins(symbol: &kicad_sch::SchSymbol, lib: &LibSymbol) -> Vec<EffectivePin> {
    use std::collections::BTreeMap;

    // alt-pin bookkeeping from the file pins.
    let mut alt_pin_map: HashMap<String, String> = HashMap::new();

    // pinUuidMap: number → queue of file pins (file order).
    let mut pin_queue: BTreeMap<String, Vec<&kicad_sch::SchPin>> = BTreeMap::new();
    let mut unassigned_sch: Vec<&kicad_sch::SchPin> = Vec::new();

    for pin in &symbol.pins {
        pin_queue.entry(pin.number.clone()).or_default().push(pin);
        unassigned_sch.push(pin);

        if !pin.alt.is_empty() {
            alt_pin_map.insert(pin.number.clone(), pin.alt.clone());
        }
    }

    let body_style = symbol.common.body_style;
    let mut result: Vec<EffectivePin> = Vec::new();
    let mut unassigned_lib: Vec<&SchPin> = Vec::new();

    // m_part->GetPins(): all units / body styles, drawing order.
    let lib_pins: Vec<&SchPin> = lib
        .drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Pin(p) => Some(p),
            _ => None,
        })
        .collect();

    // Pass 1: match by number.  The C++ rewrites the matched SCH_PIN in
    // place (keeping its position in m_pins); the effective order is the
    // file order of matched pins followed by appended lib pins.  Matching
    // consumes file pins by number in file order.
    let mut matched: HashMap<*const kicad_sch::SchPin, &SchPin> = HashMap::new();

    for lib_pin in &lib_pins {
        if lib_pin.common.body_style != 0
            && body_style != 0
            && body_style != lib_pin.common.body_style
        {
            continue;
        }

        let Some(queue) = pin_queue.get_mut(&lib_pin.number) else {
            unassigned_lib.push(lib_pin);
            continue;
        };

        if queue.is_empty() {
            unassigned_lib.push(lib_pin);
            continue;
        }

        let sch_pin = queue.remove(0);
        matched.insert(sch_pin as *const _, lib_pin);
        unassigned_sch.retain(|p| !std::ptr::eq(*p, sch_pin));
    }

    // Emit matched pins in file order.
    for pin in &symbol.pins {
        if let Some(lib_pin) = matched.get(&(pin as *const _)) {
            result.push(make_effective_pin(pin.number.clone(), pin.common.uuid, lib_pin, &alt_pin_map));
        }
    }

    // Append lib pins that had no file pin (re-using leftover file pins'
    // uuids first, in file order).
    let mut leftover_iter = unassigned_sch.into_iter();

    for lib_pin in unassigned_lib {
        let uuid = leftover_iter
            .next()
            .map(|p| p.common.uuid)
            .unwrap_or_default();

        result.push(make_effective_pin(lib_pin.number.clone(), uuid, lib_pin, &alt_pin_map));
    }

    // Pins left in the symbol that are not in the library are dropped.
    result
}

fn make_effective_pin(
    number: String,
    uuid: Kiid,
    lib_pin: &SchPin,
    alt_pin_map: &HashMap<String, String>,
) -> EffectivePin {
    let mut alt = String::new();

    if let Some(alt_name) = alt_pin_map.get(&number) {
        // SCH_PIN::SetAlt validation: empty / base name / unknown → cleared.
        if !alt_name.is_empty()
            && *alt_name != lib_pin.name
            && lib_pin.alternates.contains_key(alt_name)
        {
            alt = alt_name.clone();
        }
    }

    EffectivePin {
        number,
        alt,
        uuid,
        lib_pin: lib_pin.clone(),
    }
}

/// Build the symbol entries for a screen.
fn prepare_screen_symbols(screen: &mut Screen) {
    let mut symbols = Vec::new();
    let mut item_to_symbol = HashMap::new();

    for (item_idx, item) in screen.file.items.iter().enumerate() {
        let SchItem::Symbol(symbol) = item else { continue };

        let lib_symbol = symbol.lib_symbol.as_deref().map(|raw| {
            if raw.is_derived() {
                flatten_lib_symbol(&screen.file.lib_symbols, raw)
            } else {
                raw.clone()
            }
        });

        let pins = match &lib_symbol {
            Some(lib) => update_pins(symbol, lib),
            None => Vec::new(),
        };

        item_to_symbol.insert(item_idx, symbols.len());
        symbols.push(SymbolEntry {
            item_idx,
            lib_symbol,
            pins,
        });
    }

    screen.symbols = symbols;
    screen.item_to_symbol = item_to_symbol;
}

/// `LIB_SYMBOL` power-classification helpers resolved per
/// `lib_symbol.cpp:758` (the flattened symbol already carries the root's
/// options).
pub fn lib_symbol_is_global_power(lib: &LibSymbol) -> bool {
    lib.options == LibSymbolOptions::GlobalPower
}

pub fn lib_symbol_is_local_power(lib: &LibSymbol) -> bool {
    lib.options == LibSymbolOptions::LocalPower
}
