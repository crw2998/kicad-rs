//! `SCH_SHEET_PATH` / `SCH_SHEET_LIST` (`eeschema/sch_sheet_path.cpp`).
//!
//! The C++ stores `SCH_SHEET*` pointers; this port stores [`SheetNode`]s
//! that identify the `SCH_SHEET` item inside its owning screen.  The first
//! node of every path is the (virtual) root, whose UUID is the root file's
//! UUID (`sch_io_kicad_sexpr_parser.cpp:2886`).

use kicad_core::kiid::{Kiid, KiidPath};

use crate::schematic::Schematic;
use crate::string_utils::{escape_string_netname, str_num_cmp};

/// One step of a sheet path: a `SCH_SHEET` item (or the virtual root).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SheetNode {
    /// Screen that *contains* the sheet item (`usize::MAX` for the root).
    pub owner_screen: usize,
    /// Item index within the owner screen (`usize::MAX` for the root).
    pub item_idx: usize,
    /// The screen this sheet displays (resolved from the sheet file name);
    /// `None` when the file was missing.
    pub screen: Option<usize>,
    /// `EDA_ITEM::m_Uuid` of the sheet (root: root file UUID).
    pub uuid: Kiid,
}

impl SheetNode {
    pub fn root(root_screen: usize) -> SheetNode {
        SheetNode {
            owner_screen: usize::MAX,
            item_idx: usize::MAX,
            screen: Some(root_screen),
            uuid: Kiid::nil(), // patched by SheetList::build
        }
    }

    pub fn is_root(&self) -> bool {
        self.owner_screen == usize::MAX
    }
}

/// `SCH_SHEET_PATH`.
#[derive(Debug, Clone)]
pub struct SheetPath {
    /// Root-first chain of sheets.
    pub nodes: Vec<SheetNode>,
    /// `m_virtualPageNumber` (set by `BuildSheetList` / re-set by sorts).
    pub virtual_page_number: i32,
    /// `m_cached_page_number` (filled by `CachePageNumber`).
    pub cached_page_number: String,
}

impl PartialEq for SheetPath {
    fn eq(&self, other: &Self) -> bool {
        // C++ compares m_current_hash, which is a hash over the sheet UUIDs.
        self.uuids().eq(other.uuids())
    }
}

impl Eq for SheetPath {}

impl SheetPath {
    pub fn new() -> SheetPath {
        SheetPath {
            nodes: Vec::new(),
            virtual_page_number: 1,
            cached_page_number: String::new(),
        }
    }

    fn uuids(&self) -> impl Iterator<Item = Kiid> + '_ {
        self.nodes.iter().map(|n| n.uuid)
    }

    /// `SCH_SHEET_PATH::Path()` — includes the root UUID.
    pub fn kiid_path(&self) -> KiidPath {
        KiidPath(self.uuids().collect())
    }

    /// `SCH_SHEET_PATH::Last()`.
    pub fn last(&self) -> Option<&SheetNode> {
        self.nodes.last()
    }

    /// `SCH_SHEET_PATH::LastScreen()`.
    pub fn last_screen(&self) -> Option<usize> {
        self.nodes.last().and_then(|n| n.screen)
    }

    pub fn size(&self) -> usize {
        self.nodes.len()
    }

    /// `SCH_SHEET_PATH::Cmp()` (`sch_sheet_path.cpp:197`).
    pub fn cmp_path(&self, other: &SheetPath) -> std::cmp::Ordering {
        use std::cmp::Ordering;

        match self.nodes.len().cmp(&other.nodes.len()) {
            Ordering::Equal => {}
            other => return other,
        }

        for (a, b) in self.nodes.iter().zip(&other.nodes) {
            match a.uuid.cmp(&b.uuid) {
                Ordering::Equal => {}
                other => return other,
            }
        }

        Ordering::Equal
    }

    /// `SCH_SHEET_PATH::GetPageNumber()` (`sch_sheet_path.cpp:745`).
    pub fn page_number(&self, sch: &Schematic) -> String {
        let Some(last) = self.nodes.last() else {
            return String::new();
        };

        let mut parent = self.kiid_path();

        if parent.0.is_empty() {
            return String::new();
        }

        parent.0.pop();

        sch.sheet_page_number(last, &parent)
    }

    /// `SCH_SHEET_PATH::PathHumanReadable( aUseShortRootName = true,
    /// aStripTrailingSeparator, aEscapeSheetNames )`
    /// (`sch_sheet_path.cpp:464`).  Only the short-root flavour is needed.
    ///
    /// NOTE(kicad parity): multiple top-level sheets (master-only feature)
    /// would include the top-level sheet name; this port always has exactly
    /// one top-level sheet.
    pub fn path_human_readable(
        &self,
        sch: &Schematic,
        strip_trailing_separator: bool,
        escape_sheet_names: bool,
    ) -> String {
        let mut s = String::from("/");

        for node in self.nodes.iter().skip(1) {
            let mut sheet_name = sch.sheet_shown_name(node);

            if escape_sheet_names {
                sheet_name = escape_string_netname(&sheet_name);
            }

            s.push_str(&sheet_name);
            s.push('/');
        }

        if strip_trailing_separator && s.ends_with('/') {
            s.pop();
        }

        s
    }
}

impl Default for SheetPath {
    fn default() -> Self {
        SheetPath::new()
    }
}

/// `SCH_SHEET::ComparePageNum` (`sch_sheet.cpp`).
pub fn compare_page_num(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    if a == b {
        return Ordering::Equal;
    }

    let page_a = a.parse::<i64>();
    let page_b = b.parse::<i64>();

    match (page_a, page_b) {
        (Ok(na), Ok(nb)) => {
            if na < nb {
                Ordering::Less
            } else {
                // NOTE(kicad parity): the C++ returns 1 when the numbers are
                // equal but the strings differ (e.g. "01" vs "1").
                Ordering::Greater
            }
        }
        // Numerical page numbers always before strings.
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => str_num_cmp(a, b),
    }
}

/// `SCH_SHEET_LIST`.
#[derive(Debug, Clone, Default)]
pub struct SheetList {
    pub paths: Vec<SheetPath>,
}

impl SheetList {
    /// `SCH_SHEET_LIST::BuildSheetList( root, false )`
    /// (`sch_sheet_path.cpp:1009`).
    pub fn build(sch: &Schematic) -> SheetList {
        let mut list = SheetList { paths: Vec::new() };
        let mut current = SheetPath::new();

        let mut root = SheetNode::root(sch.root_screen);
        root.uuid = sch.root_uuid;

        list.build_recursive(sch, root, &mut current);
        list
    }

    fn build_recursive(&mut self, sch: &Schematic, node: SheetNode, current: &mut SheetPath) {
        current.nodes.push(node);
        current.virtual_page_number = self.paths.len() as i32 + 1;
        self.paths.push(current.clone());

        if let Some(screen_idx) = node.screen {
            // SCH_SCREEN::GetSheets(): children sorted by X, then Y, then
            // UUID (`sch_screen.cpp:1213`).
            let screen = &sch.screens[screen_idx];
            let mut children: Vec<(usize, &kicad_sch::SchSheet)> = screen
                .file
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| match item {
                    kicad_sch::sch_screen::SchItem::Sheet(sheet) => Some((i, sheet)),
                    _ => None,
                })
                .collect();

            children.sort_by(|(_, a), (_, b)| {
                a.pos
                    .x
                    .cmp(&b.pos.x)
                    .then(a.pos.y.cmp(&b.pos.y))
                    .then(a.common.uuid.cmp(&b.common.uuid))
            });

            for (item_idx, sheet) in children {
                // Simple recursion guard (BuildSheetList checks the file
                // names of child vs parent).
                let target = sch.sheet_target_screen(screen_idx, item_idx);

                if target == Some(screen_idx) {
                    continue;
                }

                // Deeper recursion guard: a screen may not appear twice in
                // its own ancestry.
                if let Some(t) = target {
                    if current.nodes.iter().any(|n| n.screen == Some(t)) {
                        continue;
                    }
                }

                let child = SheetNode {
                    owner_screen: screen_idx,
                    item_idx,
                    screen: target,
                    uuid: sheet.common.uuid,
                };

                self.build_recursive(sch, child, current);
            }
        }

        current.nodes.pop();
    }

    /// `SCH_SHEET_LIST::SortByPageNumbers` (`sch_sheet_path.cpp:1150`).
    pub fn sort_by_page_numbers(&mut self, sch: &Schematic, update_virtual_page_nums: bool) {
        for path in &mut self.paths {
            path.cached_page_number = path.page_number(sch);
        }

        // C++ uses std::sort with a strict-weak comparator that ends in a
        // hash comparison; the UUID-path comparison plays the same
        // deterministic tie-breaker role here.
        self.paths.sort_by(|a, b| {
            compare_page_num(&a.cached_page_number, &b.cached_page_number)
                .then_with(|| a.virtual_page_number.cmp(&b.virtual_page_number))
                .then_with(|| a.cmp_path(b))
        });

        if update_virtual_page_nums {
            for (i, path) in self.paths.iter_mut().enumerate() {
                path.virtual_page_number = i as i32 + 1;
            }
        }
    }

    /// `SCH_SHEET_LIST::GetSheetPathByKIIDPath` (`sch_sheet_path.cpp`).
    pub fn sheet_path_by_kiid_path(&self, path: &KiidPath) -> Option<&SheetPath> {
        self.paths.iter().find(|p| &p.kiid_path() == path)
    }

    /// `SCH_SHEET_LIST::NameExists`.
    pub fn name_exists(&self, sch: &Schematic, sheet_name: &str) -> bool {
        self.paths.iter().any(|p| {
            p.last()
                .map(|n| sch.sheet_shown_name(n) == sheet_name)
                .unwrap_or(false)
        })
    }
}
