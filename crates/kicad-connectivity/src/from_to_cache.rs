//! `FROM_TO_CACHE`: from/to path caching for length-matching DRC.
//!
//! Port of `pcbnew/connectivity/from_to_cache.cpp`. Endpoint names use
//! `<reference>-<pad>` and `<reference>`; wildcard matching mirrors
//! `WildCompareString`.

use std::collections::BTreeSet;

use kicad_pcb::board::Board;

use crate::board_index::{BoardItemRef, ItemKind};
use crate::connectivity_data::{ConnectivityData, EXCLUDE_ZONES};
use crate::connectivity_items::CnItemId;

/// A from/to endpoint (a pad with one or more match names).
#[derive(Debug, Clone)]
struct FtEndpoint {
    name: String,
    pad: BoardItemRef,
}

/// A cached from/to path.
#[derive(Debug, Clone)]
pub struct FtPath {
    pub net: i32,
    pub from: BoardItemRef,
    pub to: Option<BoardItemRef>,
    pub from_name: String,
    pub to_name: String,
    pub from_wildcard: String,
    pub to_wildcard: String,
    pub is_unique: bool,
    pub path_items: BTreeSet<BoardItemRef>,
}

#[derive(Default)]
pub struct FromToCache {
    endpoints: Vec<FtEndpoint>,
    paths: Vec<FtPath>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathStatus {
    Ok,
    MultiplePaths,
    NoPath,
}

impl FromToCache {
    pub fn new() -> Self {
        FromToCache::default()
    }

    /// `FROM_TO_CACHE::Rebuild` -> `buildEndpointList`.
    pub fn rebuild(&mut self, board: &Board) {
        self.endpoints.clear();
        self.paths.clear();
        for (f, fp) in board.footprints.iter().enumerate() {
            let reference = fp.reference().to_string();
            for (p, pad) in fp.pads.iter().enumerate() {
                let pad_ref = BoardItemRef::Pad(f, p);
                self.endpoints.push(FtEndpoint {
                    name: format!("{}-{}", reference, pad.number),
                    pad: pad_ref,
                });
                self.endpoints.push(FtEndpoint {
                    name: reference.clone(),
                    pad: pad_ref,
                });
            }
        }
    }

    /// `FROM_TO_CACHE::IsOnFromToPath`.
    pub fn is_on_from_to_path(
        &mut self,
        item: BoardItemRef,
        from: &str,
        to: &str,
        conn: &mut ConnectivityData,
    ) -> bool {
        for _ in 0..2 {
            let mut found = 0;
            for ft in &self.paths {
                if ft.from_wildcard == from && ft.to_wildcard == to {
                    found += 1;
                    if ft.path_items.contains(&item) {
                        return true;
                    }
                }
            }
            if found == 0 {
                self.cache_from_to_paths(from, to, conn);
            } else {
                return false;
            }
        }
        false
    }

    /// `FROM_TO_CACHE::cacheFromToPaths`.
    fn cache_from_to_paths(&mut self, from: &str, to: &str, conn: &mut ConnectivityData) -> usize {
        // Seed paths from "from" endpoint matches.
        let mut paths: Vec<FtPath> = Vec::new();
        for ep in &self.endpoints {
            if wild_compare(from, &ep.name) {
                paths.push(FtPath {
                    net: conn.algo().access.net_code(ep.pad),
                    from: ep.pad,
                    to: None,
                    from_name: String::new(),
                    to_name: String::new(),
                    from_wildcard: String::new(),
                    to_wildcard: String::new(),
                    is_unique: false,
                    path_items: BTreeSet::new(),
                });
            }
        }

        for path in &mut paths {
            let mut count = 0;
            let from_name = endpoint_full_name(conn.algo().access.board, path.from);

            let candidates = conn.connected_items(path.from, EXCLUDE_ZONES);
            for pitem in candidates {
                if pitem == path.from {
                    continue;
                }
                if pitem.kind() != ItemKind::Pad {
                    continue;
                }
                let to_name = endpoint_full_name(conn.algo().access.board, pitem);
                // Match against "to" wildcard over the endpoint names.
                let matches = self
                    .endpoints
                    .iter()
                    .any(|ep| ep.pad == pitem && wild_compare(to, &ep.name));
                if matches {
                    count += 1;
                    path.to = Some(pitem);
                    path.from_name = from_name.clone();
                    path.to_name = to_name;
                    path.from_wildcard = from.to_string();
                    path.to_wildcard = to.to_string();
                    if count >= 2 {
                        path.to = None;
                    }
                }
            }
        }

        let mut new_paths = 0;
        for mut path in paths {
            let (from, to_opt) = (path.from, path.to);
            let to = match to_opt {
                Some(t) => t,
                None => continue,
            };

            let cn_from = conn.algo().item_map.get(&from).and_then(|v| v.first().copied());
            let cn_to = conn.algo().item_map.get(&to).and_then(|v| v.first().copied());
            let (cn_from, cn_to) = match (cn_from, cn_to) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };

            let mut upath: Vec<CnItemId> = Vec::new();
            let result = unique_path_between_nodes(conn, cn_from, cn_to, &mut upath);
            path.is_unique = result == PathStatus::Ok;
            if result == PathStatus::NoPath {
                continue;
            }
            for &cn in &upath {
                path.path_items.insert(conn.algo().list.items[cn].parent);
            }
            self.paths.push(path);
            new_paths += 1;
        }
        new_paths
    }

    /// The cached `m_ftPaths`. Read-only; exposed so a caller (and the parity
    /// tests) can inspect `FT_PATH::isUnique` and the cached `pathItems`
    /// together, which `QueryFromToPath` (an exact item-set lookup) cannot do.
    pub fn paths(&self) -> &[FtPath] {
        &self.paths
    }

    /// `FROM_TO_CACHE::QueryFromToPath`.
    pub fn query_from_to_path(&self, items: &BTreeSet<BoardItemRef>) -> Option<&FtPath> {
        self.paths.iter().find(|p| &p.path_items == items)
    }
}

fn endpoint_full_name(board: &Board, pad: BoardItemRef) -> String {
    if let BoardItemRef::Pad(f, p) = pad {
        let fp = &board.footprints[f];
        format!("{}-{}", fp.reference(), fp.pads[p].number)
    } else {
        String::new()
    }
}

/// `uniquePathBetweenNodes` — BFS over connected CN_ITEMs, detecting whether the
/// path is unique.
fn unique_path_between_nodes(
    conn: &ConnectivityData,
    u: CnItemId,
    v: CnItemId,
    out_path: &mut Vec<CnItemId>,
) -> PathStatus {
    let list = &conn.algo().list;
    let mut queue: std::collections::VecDeque<Vec<CnItemId>> = std::collections::VecDeque::new();
    queue.push_back(vec![u]);
    let mut path_found = false;

    while let Some(path) = queue.pop_front() {
        let last = *path.last().unwrap();
        if last == v {
            *out_path = path.clone();
            if path_found {
                return PathStatus::MultiplePaths;
            }
            path_found = true;
        }
        for &ci in &list.items[last].connected {
            let mut visited = path.contains(&ci);
            if !visited {
                for p in &queue {
                    if p.contains(&ci) {
                        visited = true;
                        break;
                    }
                }
            }
            if !visited {
                let mut newpath = path.clone();
                newpath.push(ci);
                queue.push_back(newpath);
            }
        }
    }

    if path_found {
        PathStatus::Ok
    } else {
        PathStatus::NoPath
    }
}

/// `WildCompareString` — `*` and `?` wildcards, case-sensitive (the C++ call
/// uses `aForceFCmp=false`, i.e. case-sensitive).
fn wild_compare(pattern: &str, candidate: &str) -> bool {
    fn helper(p: &[u8], s: &[u8]) -> bool {
        if p.is_empty() {
            return s.is_empty();
        }
        match p[0] {
            b'*' => {
                // Match zero or more characters.
                if helper(&p[1..], s) {
                    return true;
                }
                if !s.is_empty() && helper(p, &s[1..]) {
                    return true;
                }
                false
            }
            b'?' => !s.is_empty() && helper(&p[1..], &s[1..]),
            c => !s.is_empty() && s[0] == c && helper(&p[1..], &s[1..]),
        }
    }
    helper(pattern.as_bytes(), candidate.as_bytes())
}
