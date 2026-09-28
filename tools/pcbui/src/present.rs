//! The presenter: shared "what everyone is looking at" state for `pcbui serve`,
//! driven by ONE small command language from both sides of the glass.
//!
//! An agent "showing" a design runs `pcbui show <cmd…>` (an HTTP POST to the
//! running server); a human clicks buttons / types into the command box in the
//! browser (a WebSocket `{type:"cmd"}`). Both land in [`Presenter::exec`], and
//! every state change is broadcast as a `{type:"present"}` frame, so any linked
//! browser follows along and the agent can read back where the human went.
//!
//! Commands (verbs are case-insensitive; the rest of the line is the argument):
//!
//! | command | effect |
//! |---|---|
//! | `sheet <page\|name\|/path/\|file>` (alias `page`) | show that schematic page |
//! | `sch` / `schematic` | back to the last shown sheet (root first time) |
//! | `board` / `pcb` | show the board |
//! | `next` / `prev` | step through pages, then the board |
//! | `up` | parent sheet |
//! | `focus <REF> [sch\|board]` | zoom to a symbol / footprint (searches the current view first) |
//! | `fit` | zoom the current view to fit |
//! | `say <text>` | show a caption banner to viewers (`say` alone clears it) |
//! | `status` / `sheets` | read-only: current view, pages, viewers |

use crate::project::SheetView;

/// Which document is up.
#[derive(Debug, Clone, PartialEq)]
pub enum View {
    /// A schematic page, by its KIID-path key.
    Sheet(String),
    Board,
}

/// Where to zoom inside the view.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Fit,
    /// Schematic box in SVG mm.
    SchBox(f64, f64, f64, f64),
    /// Board point in world IU (nm).
    BoardPt(f64, f64),
}

#[derive(Debug, Clone)]
pub struct Presenter {
    pub seq: u64,
    pub view: View,
    pub target: Target,
    /// Label of the focused thing (e.g. `R12`), shown in the UI.
    pub focus_label: Option<String>,
    pub note: Option<String>,
    /// Who issued the last change (`agent` / `ui` / `server`).
    pub by: String,
    last_sheet: Option<String>,
}

/// What a command sees of the project.
pub struct Ctx<'a> {
    pub sheets: &'a [SheetView],
    /// `(bytes, file name)` of the current board, if the project has one.
    pub board: Option<(&'a [u8], &'a str)>,
}

impl Presenter {
    pub fn new(initial: View) -> Presenter {
        let last_sheet = match &initial {
            View::Sheet(k) => Some(k.clone()),
            View::Board => None,
        };
        Presenter {
            seq: 1,
            view: initial,
            target: Target::Fit,
            focus_label: None,
            note: None,
            by: "server".into(),
            last_sheet,
        }
    }

    /// Run one command line. `Ok((message, changed))`: `changed` means a new
    /// `present` frame must be broadcast. Read-only verbs (`status`) are
    /// answered by the server, not here.
    pub fn exec(&mut self, line: &str, by: &str, ctx: &Ctx) -> Result<(String, bool), String> {
        let line = line.trim();
        let (verb, rest) = match line.split_once(char::is_whitespace) {
            Some((v, r)) => (v, r.trim()),
            None => (line, ""),
        };
        let msg = match verb.to_ascii_lowercase().as_str() {
            "sheet" | "page" => {
                if rest.is_empty() {
                    return Err("sheet: which one? (page number, name, /path/ or file)".into());
                }
                let s = find_sheet(ctx.sheets, rest).ok_or_else(|| {
                    format!("sheet: no page matches '{rest}' (try `pcbui show sheets`)")
                })?;
                self.go(View::Sheet(s.key.clone()));
                format!("showing page {} {}", s.page, s.path)
            }
            "sch" | "schematic" => {
                let key = self
                    .last_sheet
                    .clone()
                    .filter(|k| ctx.sheets.iter().any(|s| &s.key == k))
                    .or_else(|| ctx.sheets.first().map(|s| s.key.clone()))
                    .ok_or("this project has no schematic")?;
                self.go(View::Sheet(key));
                format!("showing {}", self.title(ctx))
            }
            "board" | "pcb" => {
                if ctx.board.is_none() {
                    return Err("this project has no board".into());
                }
                self.go(View::Board);
                "showing the board".into()
            }
            "next" | "prev" | "previous" => {
                let order = self.order(ctx);
                if order.is_empty() {
                    return Err("nothing to show".into());
                }
                let i = order.iter().position(|v| *v == self.view).unwrap_or(0);
                let n = order.len();
                let j = if verb.eq_ignore_ascii_case("next") { (i + 1) % n } else { (i + n - 1) % n };
                self.go(order[j].clone());
                format!("showing {}", self.title(ctx))
            }
            "up" => {
                let View::Sheet(key) = &self.view else {
                    return Err("up: not on a schematic page".into());
                };
                let cur = ctx.sheets.iter().find(|s| &s.key == key).ok_or("up: page vanished")?;
                let parent = parent_path(&cur.path).ok_or("up: already at the root sheet")?;
                let p = ctx
                    .sheets
                    .iter()
                    .find(|s| s.path == parent)
                    .ok_or_else(|| format!("up: no page at {parent}"))?;
                self.go(View::Sheet(p.key.clone()));
                format!("showing page {} {}", p.page, p.path)
            }
            "focus" | "find" | "show" => {
                let mut it = rest.split_whitespace();
                let reference = it.next().ok_or("focus: which reference? (e.g. focus R12)")?;
                let scope = it.next().map(str::to_ascii_lowercase);
                self.focus(reference, scope.as_deref(), ctx)?
            }
            "fit" => {
                self.target = Target::Fit;
                self.focus_label = None;
                "fit".into()
            }
            "say" | "note" | "caption" => {
                let text = rest.trim_matches('"').trim();
                self.note = (!text.is_empty()).then(|| text.to_string());
                if self.note.is_some() { "caption set".into() } else { "caption cleared".into() }
            }
            "" => return Err("empty command".into()),
            other => return Err(format!("unknown command '{other}' (try: {})", VERBS)),
        };
        self.by = by.to_string();
        self.seq += 1;
        Ok((msg, true))
    }

    fn go(&mut self, v: View) {
        if let View::Sheet(k) = &v {
            self.last_sheet = Some(k.clone());
        }
        self.view = v;
        self.target = Target::Fit;
        self.focus_label = None;
    }

    fn focus(&mut self, reference: &str, scope: Option<&str>, ctx: &Ctx) -> Result<String, String> {
        let want_sch = scope.is_none_or(|s| s.starts_with("sch"));
        let want_board = scope.is_none_or(|s| s == "board" || s == "pcb");
        let board_first = scope.is_none() && self.view == View::Board;

        let try_sch = |me: &Presenter| -> Option<SchHit> {
            if !want_sch {
                return None;
            }
            // Current page first, then page order.
            let cur = match &me.view {
                View::Sheet(k) => ctx.sheets.iter().position(|s| &s.key == k),
                View::Board => None,
            };
            let order = cur.into_iter().chain((0..ctx.sheets.len()).filter(move |&i| Some(i) != cur));
            for i in order {
                let s = &ctx.sheets[i];
                if let Some(sym) = s.symbols.iter().find(|y| y.reference.eq_ignore_ascii_case(reference)) {
                    return Some((s.key.clone(), format!("{} ({}) on page {} {}", sym.reference, sym.value, s.page, s.path), sym.bbox));
                }
            }
            None
        };
        let try_board = || -> Option<(f64, f64)> {
            if !want_board {
                return None;
            }
            let (bytes, name) = ctx.board?;
            crate::project::board_footprint(bytes, name, reference)
        };

        let mut sch_hit = None;
        let mut board_hit = None;
        if board_first {
            board_hit = try_board();
            if board_hit.is_none() {
                sch_hit = try_sch(self);
            }
        } else {
            sch_hit = try_sch(self);
            if sch_hit.is_none() {
                board_hit = try_board();
            }
        }

        if let Some((key, what, (x0, y0, x1, y1))) = sch_hit {
            self.go(View::Sheet(key));
            self.target = Target::SchBox(x0, y0, x1, y1);
            self.focus_label = Some(reference.to_string());
            return Ok(format!("focused {what}"));
        }
        if let Some((x, y)) = board_hit {
            self.go(View::Board);
            self.target = Target::BoardPt(x, y);
            self.focus_label = Some(reference.to_string());
            return Ok(format!("focused {reference} on the board at ({:.2}, {:.2}) mm", x / 1e6, y / 1e6));
        }
        Err(format!("focus: no symbol or footprint '{reference}'"))
    }

    /// Navigation order: pages (page order) then the board.
    fn order(&self, ctx: &Ctx) -> Vec<View> {
        let mut v: Vec<View> = ctx.sheets.iter().map(|s| View::Sheet(s.key.clone())).collect();
        if ctx.board.is_some() {
            v.push(View::Board);
        }
        v
    }

    fn title(&self, ctx: &Ctx) -> String {
        match &self.view {
            View::Board => "the board".into(),
            View::Sheet(k) => ctx
                .sheets
                .iter()
                .find(|s| &s.key == k)
                .map(|s| format!("page {} {}", s.page, s.path))
                .unwrap_or_else(|| "a page that no longer exists".into()),
        }
    }

    /// The broadcast frame. `view.idx` is the page index into the latest `sch`
    /// frame's `sheets` (null for the board / a vanished page).
    pub fn frame(&self, ctx: &Ctx) -> serde_json::Value {
        let view = match &self.view {
            View::Board => serde_json::json!({"kind": "board"}),
            View::Sheet(k) => {
                let idx = ctx.sheets.iter().position(|s| &s.key == k);
                serde_json::json!({"kind": "sheet", "key": k, "idx": idx})
            }
        };
        let target = match self.target {
            Target::Fit => serde_json::json!({"kind": "fit"}),
            Target::SchBox(x0, y0, x1, y1) => serde_json::json!({"kind": "box", "x0": x0, "y0": y0, "x1": x1, "y1": y1}),
            Target::BoardPt(x, y) => serde_json::json!({"kind": "point", "x": x, "y": y}),
        };
        serde_json::json!({
            "type": "present",
            "seq": self.seq,
            "view": view,
            "title": self.title(ctx),
            "target": target,
            "focus": self.focus_label,
            "note": self.note,
            "by": self.by,
        })
    }
}

/// A schematic `focus` hit: (page key, description, symbol box in SVG mm).
type SchHit = (String, String, (f64, f64, f64, f64));

const VERBS: &str = "sheet, sch, board, next, prev, up, focus, fit, say, status";

/// Match a page by, in order: page number, hierarchical path, sheet name,
/// file name — all exact (case-insensitive), then a unique name prefix.
pub fn find_sheet<'a>(sheets: &'a [SheetView], sel: &str) -> Option<&'a SheetView> {
    let sel = sel.trim();
    let norm_path = |p: &str| p.trim_matches('/').to_ascii_lowercase();
    let file_stem = |f: &str| {
        let base = f.rsplit('/').next().unwrap_or(f);
        base.strip_suffix(".kicad_sch").unwrap_or(base).to_ascii_lowercase()
    };
    let lsel = sel.to_ascii_lowercase();
    let lsel_stem = lsel.strip_suffix(".kicad_sch").unwrap_or(&lsel).to_string();
    sheets
        .iter()
        .find(|s| s.page == sel)
        .or_else(|| sel.contains('/').then(|| sheets.iter().find(|s| norm_path(&s.path) == norm_path(sel))).flatten())
        .or_else(|| (lsel == "root").then(|| sheets.first()).flatten())
        .or_else(|| sheets.iter().find(|s| s.name.eq_ignore_ascii_case(sel)))
        .or_else(|| sheets.iter().find(|s| file_stem(&s.file) == lsel_stem))
        .or_else(|| {
            let mut hits = sheets.iter().filter(|s| s.name.to_ascii_lowercase().starts_with(&lsel));
            match (hits.next(), hits.next()) {
                (Some(h), None) => Some(h),
                _ => None,
            }
        })
}

/// `/a/b/` → `/a/`; `/` → None.
fn parent_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let cut = trimmed.rfind('/')?;
    Some(format!("{}/", &trimmed[..cut]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SymbolRef;

    fn sheet(page: &str, name: &str, path: &str, refs: &[&str]) -> SheetView {
        SheetView {
            page: page.into(),
            name: name.into(),
            path: path.into(),
            key: format!("k{page}"),
            file: format!("{}.kicad_sch", name.to_lowercase()),
            depth: path.matches('/').count() - 1,
            svg: Default::default(),
            sha: String::new(),
            symbols: refs
                .iter()
                .map(|r| SymbolRef { reference: r.to_string(), value: "v".into(), bbox: (1.0, 2.0, 3.0, 4.0) })
                .collect(),
            items: Default::default(),
        }
    }

    fn fixture() -> Vec<SheetView> {
        vec![
            sheet("1", "Root", "/", &["J1"]),
            sheet("2", "Power", "/Power/", &["U1", "C1"]),
            sheet("3", "Filter", "/Power/Filter/", &["R12"]),
        ]
    }

    #[test]
    fn sheet_selectors() {
        let s = fixture();
        assert_eq!(find_sheet(&s, "2").unwrap().name, "Power");
        assert_eq!(find_sheet(&s, "/Power/Filter/").unwrap().page, "3");
        assert_eq!(find_sheet(&s, "power/filter").unwrap().page, "3");
        assert_eq!(find_sheet(&s, "filter").unwrap().page, "3");
        assert_eq!(find_sheet(&s, "power.kicad_sch").unwrap().page, "2");
        assert_eq!(find_sheet(&s, "fil").unwrap().page, "3"); // unique prefix
        assert_eq!(find_sheet(&s, "root").unwrap().page, "1");
        assert!(find_sheet(&s, "nope").is_none());
    }

    #[test]
    fn navigation_and_focus() {
        let s = fixture();
        let ctx = Ctx { sheets: &s, board: None };
        let mut p = Presenter::new(View::Sheet("k1".into()));
        let seq0 = p.seq;

        p.exec("next", "agent", &ctx).unwrap();
        assert_eq!(p.view, View::Sheet("k2".into()));
        assert!(p.seq > seq0);
        assert_eq!(p.by, "agent");

        p.exec("prev", "ui", &ctx).unwrap();
        p.exec("prev", "ui", &ctx).unwrap(); // wraps (no board)
        assert_eq!(p.view, View::Sheet("k3".into()));

        p.exec("up", "ui", &ctx).unwrap();
        assert_eq!(p.view, View::Sheet("k2".into()));
        p.exec("up", "ui", &ctx).unwrap();
        assert_eq!(p.view, View::Sheet("k1".into()));
        assert!(p.exec("up", "ui", &ctx).is_err());

        let (msg, _) = p.exec("focus r12", "agent", &ctx).unwrap();
        assert!(msg.contains("R12"), "{msg}");
        assert_eq!(p.view, View::Sheet("k3".into()));
        assert_eq!(p.target, Target::SchBox(1.0, 2.0, 3.0, 4.0));
        let f = p.frame(&ctx);
        assert_eq!(f["view"]["idx"], 2);
        assert_eq!(f["focus"], "r12");

        p.exec("fit", "ui", &ctx).unwrap();
        assert_eq!(p.target, Target::Fit);

        assert!(p.exec("board", "ui", &ctx).is_err(), "no board in this project");
        assert!(p.exec("focus Q99", "ui", &ctx).is_err());
        assert!(p.exec("bogus", "ui", &ctx).is_err());

        p.exec("say \"look at the filter\"", "agent", &ctx).unwrap();
        assert_eq!(p.note.as_deref(), Some("look at the filter"));
        p.exec("say", "agent", &ctx).unwrap();
        assert!(p.note.is_none());

        p.exec("sheet 1", "ui", &ctx).unwrap();
        p.exec("board", "ui", &ctx).unwrap_err();
        p.exec("sheet Filter", "ui", &ctx).unwrap();
        p.exec("sheet 1", "ui", &ctx).unwrap();
        p.exec("sch", "ui", &ctx).unwrap();
        assert_eq!(p.view, View::Sheet("k1".into()), "sch returns to the last page");
    }

    #[test]
    fn parent_paths() {
        assert_eq!(parent_path("/a/b/").as_deref(), Some("/a/"));
        assert_eq!(parent_path("/a/").as_deref(), Some("/"));
        assert_eq!(parent_path("/"), None);
    }
}
