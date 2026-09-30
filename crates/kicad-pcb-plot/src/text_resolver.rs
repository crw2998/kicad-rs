//! Text-variable expansion for plotted text: `UnescapeString` + the
//! `${VAR}` machinery (`common/string_utils.cpp`, `common/common.cpp
//! ExpandTextVars`), `BOARD::ResolveTextVar` (`pcbnew/board.cpp`),
//! `FOOTPRINT::ResolveTextVar` (`pcbnew/footprint.cpp`) and
//! `TITLE_BLOCK::TextVarResolver` (`common/title_block.cpp`).
//!
//! Ported from KiCad 9.0.2. Project text variables resolve through
//! `Board::project` when the host associated a project with the board.

use kicad_pcb::board::{Board, BoardProject};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;

/// `ADVANCED_CFG::m_ResolveTextRecursionDepth` (9.0.2 default 3).
const RESOLVE_TEXT_RECURSION_DEPTH: i32 = 3;

/// `UnescapeString` (`common/string_utils.cpp`).
pub fn unescape_string(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let source_len = chars.len();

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

/// `ExpandTextVars` (`common/common.cpp:71`, KiCad 9.0.2), the `${...}`
/// core: a token runs to the first `}` (no nested braces, no recursive
/// pre-expansion), unresolved tokens are kept verbatim, and user-defined
/// `ERC_/DRC_WARNING|ERROR` tokens are dropped outside ERC/DRC (no
/// `FOR_ERC_DRC` flag is ever passed by the plot paths). `depth` is handed to
/// the resolver for its own recursion limit.
pub fn expand_text_vars(
    source: &str,
    resolver: &dyn Fn(&str, i32) -> Option<String>,
    depth: i32,
) -> String {
    let chars: Vec<char> = source.chars().collect();
    let source_len = chars.len();
    let mut newbuf = String::with_capacity(source_len);
    let mut i = 0usize;

    while i < source_len {
        if chars[i] == '$' && i + 1 < source_len && chars[i + 1] == '{' {
            let mut token = String::new();

            i += 2;
            while i < source_len {
                if chars[i] == '}' {
                    break;
                }
                token.push(chars[i]);
                i += 1;
            }

            if token.is_empty() {
                i += 1;
                continue;
            }

            if is_user_defined_warning_error(&token) {
                // Only show user-defined warnings/errors during ERC/DRC
            } else {
                match resolver(&token, depth) {
                    Some(resolved) => newbuf.push_str(&resolved),
                    None => {
                        // Token not resolved: leave the reference unchanged
                        newbuf.push_str("${");
                        newbuf.push_str(&token);
                        newbuf.push('}');
                    }
                }
            }
        } else {
            newbuf.push(chars[i]);
        }

        i += 1;
    }

    newbuf
}

/// `^(ERC|DRC)_(WARNING|ERROR).*$` (`common.cpp:74`).
fn is_user_defined_warning_error(token: &str) -> bool {
    ["ERC_WARNING", "ERC_ERROR", "DRC_WARNING", "DRC_ERROR"]
        .iter()
        .any(|p| token.starts_with(p))
}

/// `TITLE_BLOCK::GetCurrentDate()` — today's date, ISO format.
///
/// NOTE(kicad parity): KiCad formats the *local* date; the port uses UTC
/// (kicad-plot's clock helper).
fn current_date() -> String {
    let now = kicad_plot::format::iso8601_datetime('T');
    now.split('T').next().unwrap_or_default().to_owned()
}

/// `PROJECT::TextVarResolver` (`common/project.cpp:73`, 9.0.2).
pub fn project_resolve(project: &BoardProject, token: &str) -> Option<String> {
    if token == "PROJECTNAME" {
        Some(project.name.clone())
    } else if token == "CURRENT_DATE" {
        Some(current_date())
    } else {
        project.text_vars.get(token).cloned()
    }
}

/// `ExpandTextVars( text, project )` (`common/common.cpp:59`).
pub fn expand_project_text_vars(source: &str, project: &BoardProject) -> String {
    expand_text_vars(source, &|token: &str, _d: i32| project_resolve(project, token), 0)
}

/// `TITLE_BLOCK::TextVarResolver( token, project )`
/// (`common/title_block.cpp:109`, 9.0.2): resolved title-block values are
/// themselves expanded against the board's project.
pub fn title_block_resolve(board: &Board, token: &str) -> Option<String> {
    let tb = &board.title_block;

    let resolved = match token {
        "ISSUE_DATE" => Some(tb.date.clone()),
        "CURRENT_DATE" => Some(current_date()),
        "REVISION" => Some(tb.revision.clone()),
        "TITLE" => Some(tb.title.clone()),
        "COMPANY" => Some(tb.company.clone()),
        _ => {
            // aToken->Left( aToken->Len() - 1 ).IsSameAs( "COMMENT" )
            let mut chars = token.chars();
            let last = chars.next_back();
            match (chars.as_str(), last) {
                ("COMMENT", Some(c @ '1'..='9')) => {
                    let idx = (c as usize) - ('1' as usize);
                    Some(tb.comments.get(idx).cloned().unwrap_or_default())
                }
                _ => None,
            }
        }
    };

    let mut resolved = resolved?;

    if resolved == "CURRENT_DATE" {
        resolved = current_date();
    } else if let Some(project) = board.project.as_ref() {
        resolved = expand_project_text_vars(&resolved, project);
    }

    // "This is the default fallback, so don't claim we resolved it"
    if resolved == format!("${{{token}}}") {
        return None;
    }

    Some(resolved)
}

/// `BOARD::ResolveTextVar` (`pcbnew/board.cpp:440`, 9.0.2).
pub fn board_resolve_text_var(board: &Board, token: &str, depth: i32) -> Option<String> {
    if let Some((reference, remainder)) = token.split_once(':') {
        // GetItem( KIID( ref ) ): only a footprint KIID cross-reference.
        if let Some(fp) = board.footprints.iter().find(|fp| fp.item.uuid.as_string() == reference) {
            if let Some(r) = footprint_resolve_text_var(board, fp, remainder, depth + 1) {
                return Some(r);
            }
        }
    }

    match token {
        "FILENAME" => {
            let name = board.file_name.rsplit(['/', '\\']).next().unwrap_or("");
            return Some(name.to_owned());
        }
        "FILEPATH" => return Some(board.file_name.clone()),
        "PROJECTNAME" => {
            if let Some(p) = board.project.as_ref() {
                return Some(p.name.clone());
            }
        }
        _ => {}
    }

    if let Some(value) = board.properties.get(token) {
        return Some(value.clone());
    }

    if let Some(r) = title_block_resolve(board, token) {
        return Some(r);
    }

    board.project.as_ref().and_then(|p| project_resolve(p, token))
}

/// `FOOTPRINT::ResolveTextVar` (`pcbnew/footprint.cpp:1047`, 9.0.2).
pub fn footprint_resolve_text_var(
    board: &Board,
    footprint: &Footprint,
    token: &str,
    depth: i32,
) -> Option<String> {
    match token {
        "REFERENCE" => {
            // Reference().GetShownText( false, aDepth + 1 )
            let (raw, layer) = footprint
                .reference_field()
                .map(|f| (f.text.text.text.as_str(), Some(f.text.item.layer)))
                .unwrap_or(("", None));
            return Some(shown_text_impl(board, Some(footprint), raw, layer, depth + 1));
        }
        "VALUE" => {
            let (raw, layer) = footprint
                .value_field()
                .map(|f| (f.text.text.text.as_str(), Some(f.text.item.layer)))
                .unwrap_or(("", None));
            return Some(shown_text_impl(board, Some(footprint), raw, layer, depth + 1));
        }
        "LAYER" => return Some(board.layer_name(footprint.item.layer)),
        "FOOTPRINT_LIBRARY" => return Some(footprint.fpid.library_name.clone()),
        "FOOTPRINT_NAME" => return Some(footprint.fpid.item_name.clone()),
        _ => {}
    }

    let net_fns = ["SHORT_NET_NAME(", "NET_NAME(", "NET_CLASS(", "PIN_NAME("];

    if net_fns.iter().any(|p| token.starts_with(p)) {
        // padNumber = AfterFirst( '(' ).BeforeLast( ')' )
        let after = token.split_once('(').map(|(_, r)| r).unwrap_or("");
        let pad_number = after.rsplit_once(')').map(|(n, _)| n).unwrap_or("");

        for pad in &footprint.pads {
            if pad.number == pad_number {
                let net = board.net_info.net_by_code(pad.connected.net_code);

                return Some(if token.starts_with("SHORT_NET_NAME") {
                    net.map(|n| n.short_netname().to_owned()).unwrap_or_default()
                } else if token.starts_with("NET_NAME") {
                    net.map(|n| n.net_name.clone()).unwrap_or_default()
                } else if token.starts_with("NET_CLASS") {
                    // NOTE(kicad parity): net classes live in the project's
                    // net settings, which the board model does not carry.
                    String::new()
                } else {
                    pad.pin_function.clone()
                });
            }
        }
    } else if footprint.fields.iter().any(|f| f.canonical_name() == token) {
        // HasFieldByName( token ) → GetFieldText( token ): the raw text.
        return footprint
            .fields
            .iter()
            .find(|f| field_name(f) == token || f.canonical_name() == token)
            .map(|f| f.text.text.text.clone());
    }

    board_resolve_text_var(board, token, depth + 1)
}

/// `PCB_FIELD::GetName`: mandatory fields have canonical names.
fn field_name(field: &kicad_pcb::pcb_field::PcbField) -> &str {
    use kicad_pcb::pcb_field::FieldT;

    match field.id {
        FieldT::Reference => "Reference",
        FieldT::Value => "Value",
        FieldT::Footprint => "Footprint",
        FieldT::Datasheet => "Datasheet",
        FieldT::Description => "Description",
        _ => &field.name,
    }
}

/// `PCB_TEXT::GetShownText( aAllowExtraText, aDepth )` (`pcb_text.cpp:140`,
/// 9.0.2): the unescaped text, expanded once (when it has variables and the
/// depth is below `m_ResolveTextRecursionDepth`) against the parent
/// footprint, the text's own `${LAYER}`, then the board.
fn shown_text_impl(
    board: &Board,
    footprint: Option<&Footprint>,
    raw: &str,
    layer: Option<PcbLayerId>,
    depth: i32,
) -> String {
    // EDA_TEXT::SetText caches m_shown_text = UnescapeString(m_text).
    let text = unescape_string(raw);

    if text.contains("${") && depth < RESOLVE_TEXT_RECURSION_DEPTH {
        let resolver = |token: &str, _d: i32| -> Option<String> {
            if let Some(fp) = footprint {
                if let Some(r) = footprint_resolve_text_var(board, fp, token, depth + 1) {
                    return Some(r);
                }
            }

            if token == "LAYER" {
                if let Some(l) = layer {
                    return Some(board.layer_name(l));
                }
            }

            board_resolve_text_var(board, token, depth + 1)
        };
        expand_text_vars(&text, &resolver, depth)
    } else {
        text
    }
}

/// `PCB_TEXT::GetShownText( true )` for a text without a known layer.
pub fn shown_text(board: &Board, footprint: Option<&Footprint>, raw: &str) -> String {
    shown_text_impl(board, footprint, raw, None, 0)
}

/// `PCB_TEXT::GetShownText( true )` for a text on `layer` (resolves
/// `${LAYER}` for board-level texts).
pub fn shown_text_on_layer(board: &Board, footprint: Option<&Footprint>, raw: &str, layer: PcbLayerId) -> String {
    shown_text_impl(board, footprint, raw, Some(layer), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_basics() {
        assert_eq!(unescape_string("a{slash}b"), "a/b");
        assert_eq!(unescape_string("R1"), "R1");
        assert_eq!(unescape_string("~{ABC}"), "~{ABC}");
    }

    #[test]
    fn expand_unresolved_kept() {
        let r = expand_text_vars("x ${NOPE} y", &|_t, _d| None, 0);
        assert_eq!(r, "x ${NOPE} y");
    }

    #[test]
    fn expand_title_block() {
        let mut board = Board::default();
        board.title_block.title = "My Board".to_owned();
        let out = shown_text(&board, None, "T: ${TITLE}");
        assert_eq!(out, "T: My Board");
    }
}
