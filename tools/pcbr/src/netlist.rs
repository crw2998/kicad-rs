//! KiCad `kicadsexpr` netlist (`.net`) parsing — the shared front-end for
//! `init` (build a board from a netlist) and `netcheck` (compare a board's net
//! membership to a netlist).
//!
//! The file is an s-expression produced by
//! `kicad-cli-rs sch export netlist --format kicadsexpr`:
//!
//! ```text
//! (export (version "E")
//!   (components
//!     (comp (ref "R1") (value "10k")
//!           (footprint "Resistor_SMD:R_0603_1608Metric") …))
//!   (nets
//!     (net (code "1") (name "/VOUT")
//!          (node (ref "R1") (pin "2") …)
//!          (node (ref "C1") (pin "1") …))
//!     …))
//! ```
//!
//! We only need a few leaves, so this is a tiny hand-rolled tokeniser + tree
//! walk rather than a full reader: tokens are `(`, `)`, bare atoms, and
//! double-quoted strings (with `\"`/`\\` escapes). The tree is walked by tag.

use std::collections::BTreeMap;

use crate::load::die;

/// A parsed s-expression node: either an atom (string/identifier — quoting is
/// erased once parsed) or a list whose first element is conventionally the tag.
#[derive(Debug, Clone)]
pub enum Sexpr {
    Atom(String),
    List(Vec<Sexpr>),
}

impl Sexpr {
    /// The list's tag = its first atom, e.g. `(comp …)` → `"comp"`.
    fn tag(&self) -> Option<&str> {
        match self {
            Sexpr::List(items) => match items.first() {
                Some(Sexpr::Atom(a)) => Some(a.as_str()),
                _ => None,
            },
            Sexpr::Atom(_) => None,
        }
    }

    /// The first direct child list tagged `tag`.
    fn child(&self, tag: &str) -> Option<&Sexpr> {
        match self {
            Sexpr::List(items) => items.iter().find(|c| c.tag() == Some(tag)),
            Sexpr::Atom(_) => None,
        }
    }

    /// All direct child lists tagged `tag`.
    fn children<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Sexpr> + 'a {
        let slice: &[Sexpr] = match self {
            Sexpr::List(items) => items,
            Sexpr::Atom(_) => &[],
        };
        slice.iter().filter(move |c| c.tag() == Some(tag))
    }

    /// The string payload of a single-value child list, e.g. for `(ref "R1")`
    /// `field("ref")` → `Some("R1")`. Returns the SECOND element's atom text.
    fn field(&self, tag: &str) -> Option<&str> {
        match self.child(tag)? {
            Sexpr::List(items) => match items.get(1) {
                Some(Sexpr::Atom(a)) => Some(a.as_str()),
                _ => None,
            },
            Sexpr::Atom(_) => None,
        }
    }
}

/// Tokenise + parse the whole buffer into one root node. Errors are fatal
/// (these feed CLI commands); the source path is only for the message.
pub fn parse(input: &str, source: &str) -> Sexpr {
    let tokens = tokenise(input, source);
    let mut pos = 0;
    let node = parse_node(&tokens, &mut pos, source);
    // Trailing tokens (a second top-level form) are unexpected for a .net.
    if pos != tokens.len() {
        die(&format!("{source}: trailing tokens after top-level s-expr"));
    }
    node
}

/// One lexical token.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Open,
    Close,
    Atom(String),
}

/// Hand-rolled s-expr lexer: parens, whitespace-delimited bare atoms, and
/// double-quoted strings with `\` escapes (KiCad quotes `"` and `\`).
fn tokenise(input: &str, source: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'(' => {
                out.push(Token::Open);
                i += 1;
            }
            b')' => {
                out.push(Token::Close);
                i += 1;
            }
            b'"' => {
                // Quoted string: consume to the matching unescaped quote.
                // Accumulate BYTES (not `char as u8` latin1 views) so multibyte
                // UTF-8 names survive, exactly like the bare-atom path below —
                // then decode the whole run once. [review A10]
                i += 1;
                let mut buf: Vec<u8> = Vec::new();
                loop {
                    if i >= bytes.len() {
                        die(&format!("{source}: unterminated string literal"));
                    }
                    let ch = bytes[i];
                    if ch == b'\\' {
                        // Escape: take the next byte verbatim.
                        i += 1;
                        if i >= bytes.len() {
                            die(&format!("{source}: dangling escape in string"));
                        }
                        buf.push(bytes[i]);
                        i += 1;
                    } else if ch == b'"' {
                        i += 1;
                        break;
                    } else {
                        // Collect the raw byte; KiCad strings are UTF-8 and we
                        // only index ASCII delimiters, so a multibyte char's
                        // continuation bytes pass through untouched.
                        buf.push(ch);
                        i += 1;
                    }
                }
                let atom = String::from_utf8(buf)
                    .unwrap_or_else(|_| die(&format!("{source}: non-utf8 string literal")));
                out.push(Token::Atom(atom));
            }
            _ if c.is_ascii_whitespace() => {
                i += 1;
            }
            _ => {
                // Bare atom: run to the next delimiter.
                let start = i;
                while i < bytes.len() {
                    let d = bytes[i];
                    if d == b'(' || d == b')' || d == b'"' || d.is_ascii_whitespace() {
                        break;
                    }
                    i += 1;
                }
                let atom = std::str::from_utf8(&bytes[start..i])
                    .unwrap_or_else(|_| die(&format!("{source}: non-utf8 atom")))
                    .to_string();
                out.push(Token::Atom(atom));
            }
        }
    }
    out
}

/// Recursive-descent: a node is either `( … )` or a single atom.
fn parse_node(tokens: &[Token], pos: &mut usize, source: &str) -> Sexpr {
    match tokens.get(*pos) {
        Some(Token::Open) => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                match tokens.get(*pos) {
                    Some(Token::Close) => {
                        *pos += 1;
                        return Sexpr::List(items);
                    }
                    None => die(&format!("{source}: unbalanced '(' (missing ')')")),
                    Some(_) => items.push(parse_node(tokens, pos, source)),
                }
            }
        }
        Some(Token::Atom(a)) => {
            let node = Sexpr::Atom(a.clone());
            *pos += 1;
            node
        }
        Some(Token::Close) => die(&format!("{source}: unexpected ')'")),
        None => die(&format!("{source}: empty / truncated s-expr")),
    }
}

// ---------------------------------------------------------------------------
// Typed views over the parsed tree
// ---------------------------------------------------------------------------

/// A component instance from `(components (comp …))`.
#[derive(Debug, Clone)]
pub struct Comp {
    pub reference: String,
    pub value: String,
    /// The `LIB:NAME` footprint id, if the schematic assigned one.
    pub footprint: Option<String>,
}

/// One `(node (ref R) (pin P))` membership entry of a net.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub reference: String,
    pub pin: String,
}

/// A net from `(nets (net …))`.
#[derive(Debug, Clone)]
pub struct Net {
    /// The netlist's own code (advisory only — board codes renumber on save,
    /// so equivalence is by name).
    pub code: i32,
    pub name: String,
    pub nodes: Vec<Node>,
}

/// The whole netlist reduced to what `init`/`netcheck` consume.
#[derive(Debug, Clone)]
pub struct Netlist {
    pub components: Vec<Comp>,
    pub nets: Vec<Net>,
}

/// Parse a `.net` file path into the reduced model.
pub fn load_netlist(path: &str) -> Netlist {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    parse_netlist(&text, path)
}

/// Parse `.net` text into the reduced model (split out for testing).
pub fn parse_netlist(text: &str, source: &str) -> Netlist {
    let root = parse(text, source);
    if root.tag() != Some("export") {
        die(&format!(
            "{source}: not a kicadsexpr netlist (expected a top-level (export …))"
        ));
    }

    // components
    let mut components = Vec::new();
    if let Some(comps) = root.child("components") {
        for comp in comps.children("comp") {
            let reference = comp.field("ref").unwrap_or("").to_string();
            if reference.is_empty() {
                continue; // a comp with no ref is unusable; skip quietly
            }
            let value = comp.field("value").unwrap_or("").to_string();
            let footprint = comp.field("footprint").map(|s| s.to_string());
            components.push(Comp {
                reference,
                value,
                footprint,
            });
        }
    }

    // nets
    let mut nets = Vec::new();
    if let Some(net_list) = root.child("nets") {
        for net in net_list.children("net") {
            let code = net
                .field("code")
                .and_then(|c| c.parse::<i32>().ok())
                .unwrap_or(-1);
            let name = net.field("name").unwrap_or("").to_string();
            let mut nodes = Vec::new();
            for node in net.children("node") {
                let reference = node.field("ref").unwrap_or("").to_string();
                let pin = node.field("pin").unwrap_or("").to_string();
                if reference.is_empty() || pin.is_empty() {
                    continue;
                }
                nodes.push(Node { reference, pin });
            }
            nets.push(Net { code, name, nodes });
        }
    }

    Netlist { components, nets }
}

/// Net membership keyed by net NAME → the SORTED, DEDUPED set of `(ref,pin)`
/// nodes. This is the canonical form `netcheck` diffs against the board: codes
/// are dropped (they renumber), and the set is normalised so the comparison is
/// order-independent. Nets with empty names are keyed by a synthetic
/// `"<unnamed code N>"` so they still participate.
pub fn membership_by_name(nl: &Netlist) -> BTreeMap<String, Vec<Node>> {
    let mut map: BTreeMap<String, Vec<Node>> = BTreeMap::new();
    for net in &nl.nets {
        let key = if net.name.is_empty() {
            format!("<unnamed code {}>", net.code)
        } else {
            net.name.clone()
        };
        let entry = map.entry(key).or_default();
        for n in &net.nodes {
            entry.push(n.clone());
        }
    }
    for v in map.values_mut() {
        v.sort();
        v.dedup();
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
    (export (version "E")
      (components
        (comp (ref "R1") (value "10k")
              (footprint "Resistor_SMD:R_0603_1608Metric"))
        (comp (ref "C1") (value "100nF")
              (footprint "Capacitor_SMD:C_0603_1608Metric")))
      (nets
        (net (code "1") (name "/VOUT")
             (node (ref "R1") (pin "2"))
             (node (ref "C1") (pin "1")))
        (net (code "2") (name "GND")
             (node (ref "C1") (pin "2")))))
    "#;

    #[test]
    fn parses_components_and_nets() {
        let nl = parse_netlist(SAMPLE, "sample");
        assert_eq!(nl.components.len(), 2);
        assert_eq!(nl.components[0].reference, "R1");
        assert_eq!(nl.components[0].value, "10k");
        assert_eq!(
            nl.components[0].footprint.as_deref(),
            Some("Resistor_SMD:R_0603_1608Metric")
        );
        assert_eq!(nl.nets.len(), 2);
        assert_eq!(nl.nets[0].name, "/VOUT");
        assert_eq!(nl.nets[0].nodes.len(), 2);
    }

    #[test]
    fn membership_is_sorted_and_keyed_by_name() {
        let nl = parse_netlist(SAMPLE, "sample");
        let m = membership_by_name(&nl);
        let vout = m.get("/VOUT").unwrap();
        assert_eq!(
            vout,
            &vec![
                Node { reference: "C1".into(), pin: "1".into() },
                Node { reference: "R1".into(), pin: "2".into() },
            ]
        );
        assert!(m.contains_key("GND"));
    }

    #[test]
    fn handles_escaped_quotes_in_strings() {
        let s = r#"(export (components (comp (ref "U\"1") (value "a\\b"))))"#;
        let nl = parse_netlist(s, "esc");
        assert_eq!(nl.components[0].reference, "U\"1");
        assert_eq!(nl.components[0].value, "a\\b");
    }

    #[test]
    fn handles_multibyte_utf8_in_quoted_strings() {
        // A quoted value with multibyte UTF-8 (µΩ and an emoji) must survive
        // verbatim — the old `char as u8` latin1 round-trip mangled these.
        // [review A10]
        let s = "(export (components (comp (ref \"R1\") (value \"4.7µΩ 💩\"))))";
        let nl = parse_netlist(s, "utf8");
        assert_eq!(nl.components[0].value, "4.7µΩ 💩");
    }
}
