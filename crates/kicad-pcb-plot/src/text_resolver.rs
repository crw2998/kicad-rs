//! Text-variable expansion for plotted text: `UnescapeString` + the
//! `${VAR}` machinery (`common/string_utils.cpp`, `common/common.cpp
//! ExpandTextVars`), `BOARD::ResolveTextVar` (`pcbnew/board.cpp`),
//! `FOOTPRINT::ResolveTextVar` (`pcbnew/footprint.cpp`) and
//! `TITLE_BLOCK::TextVarResolver` (`common/title_block.cpp`).
//!
//! NOTE(kicad parity): the master-only `\${...}` escape markers
//! (`<<<ESC_DOLLAR:`) and the `@{...}` EXPRESSION_EVALUATOR are not ported;
//! project-file (`.kicad_pro`) text variables are not available (only board
//! `(properties ...)` and the title block resolve).

use kicad_pcb::board::Board;
use kicad_pcb::footprint::Footprint;

/// Recursion limit (`ADVANCED_CFG m_ResolveTextRecursionDepth` default 10).
const MAX_DEPTH: i32 = 10;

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

/// `ExpandTextVars` (`common/common.cpp:74`), the `${...}` core.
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
            let mut brace_depth = 1;

            i += 2;
            while i < source_len {
                if chars[i] == '{' {
                    brace_depth += 1;
                    token.push(chars[i]);
                } else if chars[i] == '}' {
                    brace_depth -= 1;

                    if brace_depth == 0 {
                        break;
                    } else {
                        token.push(chars[i]);
                    }
                } else {
                    token.push(chars[i]);
                }

                i += 1;
            }

            if token.is_empty() {
                i += 1;
                continue;
            }

            // Recursively expand nested variables BEFORE the resolver.
            if token.contains("${") && depth < MAX_DEPTH {
                token = expand_text_vars(&token, resolver, depth + 1);
            }

            match resolver(&token, depth) {
                Some(resolved) => newbuf.push_str(&resolved),
                None => {
                    newbuf.push_str("${");
                    newbuf.push_str(&token);
                    newbuf.push('}');
                }
            }
        } else {
            newbuf.push(chars[i]);
        }

        i += 1;
    }

    newbuf
}

/// `TITLE_BLOCK::TextVarResolver` (`common/title_block.cpp`); the project
/// resolver and CURRENT_DATE/TIME tokens are not ported (clock-dependent).
pub fn title_block_resolve(board: &Board, token: &str) -> Option<String> {
    let tb = &board.title_block;

    let resolved = match token {
        "ISSUE_DATE" => Some(tb.date.clone()),
        "REVISION" => Some(tb.revision.clone()),
        "TITLE" => Some(tb.title.clone()),
        "COMPANY" => Some(tb.company.clone()),
        _ => {
            if let Some(stripped) = token.strip_prefix("COMMENT") {
                let mut it = stripped.chars();
                match (it.next(), it.next()) {
                    (Some(c @ '1'..='9'), None) => {
                        let idx = (c as usize) - ('1' as usize);
                        Some(tb.comments.get(idx).cloned().unwrap_or_default())
                    }
                    _ => None,
                }
            } else {
                None
            }
        }
    };

    // "This is the default fallback, so don't claim we resolved it"
    match resolved {
        Some(r) if r == format!("${{{token}}}") => None,
        other => other,
    }
}

/// `BOARD::ResolveTextVar` (`pcbnew/board.cpp`).
///
/// The `KIID:VAR` / `REF:VAR` cross-references resolve through the
/// footprint list (by reference designator only; KIID lookup falls back to
/// the same scan).
pub fn board_resolve_text_var(board: &Board, token: &str, depth: i32) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }

    if let Some(colon) = token.find(':') {
        let reference = &token[..colon];
        let remainder = &token[colon + 1..];

        // Try by footprint UUID, then by reference designator.
        for footprint in &board.footprints {
            if footprint.item.uuid.as_string() == reference
                || footprint.reference().eq_ignore_ascii_case(reference)
            {
                return match footprint_resolve_text_var(board, footprint, remainder, depth + 1) {
                    Some(r) => Some(r),
                    None => Some(format!("<Unresolved: {}:{}>", footprint.reference(), remainder)),
                };
            }
        }

        return Some(format!("<Unknown reference: {reference}>"));
    }

    match token {
        "FILENAME" => {
            let name = board.file_name.rsplit(['/', '\\']).next().unwrap_or("");
            return Some(name.to_owned());
        }
        "FILEPATH" => return Some(board.file_name.clone()),
        "VARIANT" => return Some(String::new()),
        "VARIANT_DESC" => return Some(String::new()),
        _ => {}
    }

    if let Some(value) = board.properties.get(token) {
        return Some(value.clone());
    }

    title_block_resolve(board, token)
}

/// `FOOTPRINT::ResolveTextVar` (`pcbnew/footprint.cpp`).
pub fn footprint_resolve_text_var(
    board: &Board,
    footprint: &Footprint,
    token: &str,
    depth: i32,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }

    match token {
        "REFERENCE" => {
            if let Some(field) = footprint.reference_field() {
                return Some(shown_text_no_extra(board, Some(footprint), &field.text.text.text, depth + 1));
            }
            return Some(String::new());
        }
        "VALUE" => {
            if let Some(field) = footprint.value_field() {
                return Some(shown_text_no_extra(board, Some(footprint), &field.text.text.text, depth + 1));
            }
            return Some(String::new());
        }
        "LAYER" => return Some(board.layer_name(footprint.item.layer)),
        "FOOTPRINT_LIBRARY" => return Some(footprint.fpid.library_name.clone()),
        "FOOTPRINT_NAME" => return Some(footprint.fpid.item_name.clone()),
        _ => {}
    }

    let net_fns = ["SHORT_NET_NAME(", "NET_NAME(", "NET_CLASS(", "PIN_NAME("];

    if net_fns.iter().any(|p| token.starts_with(p)) {
        let pad_number = token
            .split_once('(')
            .map(|(_, rest)| rest.rsplit_once(')').map(|(num, _)| num).unwrap_or(rest))
            .unwrap_or("");

        for pad in &footprint.pads {
            if pad.number == pad_number {
                let net = board.net_info.net_by_code(pad.connected.net_code);

                if token.starts_with("SHORT_NET_NAME") {
                    return Some(net.map(|n| n.short_netname().to_owned()).unwrap_or_default());
                } else if token.starts_with("NET_NAME") {
                    return Some(net.map(|n| n.net_name.clone()).unwrap_or_default());
                } else if token.starts_with("NET_CLASS") {
                    // Netclasses are project-side; not resolvable here.
                    return Some(String::new());
                } else {
                    return Some(pad.pin_function.clone());
                }
            }
        }

        return None;
    }

    // Named fields.
    for field in &footprint.fields {
        if field_name(field) == token {
            return Some(shown_text_no_extra(board, Some(footprint), &field.text.text.text, depth + 1));
        }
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

fn resolve_with_context(
    board: &Board,
    footprint: Option<&Footprint>,
    token: &str,
    depth: i32,
) -> Option<String> {
    if let Some(fp) = footprint {
        if let Some(r) = footprint_resolve_text_var(board, fp, token, depth) {
            return Some(r);
        }
    }

    board_resolve_text_var(board, token, depth)
}

fn shown_text_impl(board: &Board, footprint: Option<&Footprint>, raw: &str, depth: i32) -> String {
    // EDA_TEXT::SetText caches m_shown_text = UnescapeString(m_text).
    let text = unescape_string(raw);

    if text.contains("${") && depth <= MAX_DEPTH {
        expand_text_vars(
            &text,
            &|token: &str, d: i32| resolve_with_context(board, footprint, token, d),
            depth,
        )
    } else {
        text
    }
}

/// `PCB_TEXT::GetShownText( true )`: the unescaped text with `${...}`
/// variables resolved against the parent footprint then the board.
pub fn shown_text(board: &Board, footprint: Option<&Footprint>, raw: &str) -> String {
    shown_text_impl(board, footprint, raw, 0)
}

fn shown_text_no_extra(board: &Board, footprint: Option<&Footprint>, raw: &str, depth: i32) -> String {
    shown_text_impl(board, footprint, raw, depth)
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
