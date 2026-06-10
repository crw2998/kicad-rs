//! Ported from `include/markup_parser.h` and `common/markup_parser.cpp`.
//!
//! The C++ uses a PEGTL grammar; this is a hand-rolled recursive-descent
//! parser producing the same parse tree (the same nodes the PEGTL
//! `parse_tree::selector` stores: content for `anyString`,
//! `anyStringWithinBraces` and `url`; empty container nodes for
//! `subscript`/`superscript`/`overbar`, discarded when childless).
//!
//! Grammar (markup_parser.h:55-101):
//! ```text
//! markup                : subscript | superscript | overbar
//! anyString             : ( !markup !url any )+
//! escapeSequence        : '{' identifier '}'
//! anyStringWithinBraces : ( ( !markup escapeSequence ) | ( !markup [^}] ) )+
//! url                   : ( "http://" | "https://" ) [^ ]+
//! braces<C>             : C '{' ( anyStringWithinBraces | subscript
//!                                 | superscript | overbar )* '}'
//! superscript           : braces<'^'>     subscript : braces<'_'>
//! overbar               : braces<'~'>
//! grammar               : until( eof, anyString | url | subscript
//!                                     | superscript | overbar )
//! ```

/// Node type, mirroring the PEGTL rule each node was created from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeType {
    /// The parse-tree root (`is_root()` in C++).
    Root,
    /// `MARKUP::anyString`
    AnyString,
    /// `MARKUP::anyStringWithinBraces`
    AnyStringWithinBraces,
    /// `MARKUP::url`
    Url,
    /// `MARKUP::subscript`
    Subscript,
    /// `MARKUP::superscript`
    Superscript,
    /// `MARKUP::overbar`
    Overbar,
}

/// `MARKUP::NODE`
#[derive(Debug, Clone)]
pub struct MarkupNode {
    pub node_type: NodeType,
    /// Stored content (only for `AnyString`, `AnyStringWithinBraces`, `Url`).
    pub content: Option<String>,
    pub children: Vec<MarkupNode>,
}

impl MarkupNode {
    fn new(node_type: NodeType) -> Self {
        MarkupNode { node_type, content: None, children: Vec::new() }
    }

    /// `NODE::is_root()`
    pub fn is_root(&self) -> bool {
        self.node_type == NodeType::Root
    }

    /// `parse_tree::basic_node::has_content()`
    pub fn has_content(&self) -> bool {
        self.content.is_some()
    }

    /// `parse_tree::basic_node::string()` / `NODE::asWxString()`
    pub fn string(&self) -> &str {
        self.content.as_deref().unwrap_or("")
    }

    /// `NODE::isOverbar()`
    pub fn is_overbar(&self) -> bool {
        self.node_type == NodeType::Overbar
    }

    /// `NODE::isSubscript()`
    pub fn is_subscript(&self) -> bool {
        self.node_type == NodeType::Subscript
    }

    /// `NODE::isSuperscript()`
    pub fn is_superscript(&self) -> bool {
        self.node_type == NodeType::Superscript
    }

    /// `NODE::isURL()`
    pub fn is_url(&self) -> bool {
        self.node_type == NodeType::Url
    }

    /// `NODE::typeString()`
    pub fn type_string(&self) -> &'static str {
        match self.node_type {
            NodeType::Subscript => "SUBSCRIPT",
            NodeType::Superscript => "SUPERSCRIPT",
            NodeType::Overbar => "OVERBAR",
            NodeType::AnyString => "ANYSTRING",
            NodeType::Url => "URL",
            NodeType::AnyStringWithinBraces => "ANYSTRINGWITHINBRACES",
            NodeType::Root => "other",
        }
    }
}

/// `MARKUP::MARKUP_PARSER`
pub struct MarkupParser<'a> {
    input: &'a str,
}

impl<'a> MarkupParser<'a> {
    pub fn new(source: &'a str) -> Self {
        MarkupParser { input: source }
    }

    /// `MARKUP_PARSER::Parse`.
    ///
    /// The C++ returns nullptr on a PEGTL `parse_error`; with guaranteed
    /// valid UTF-8 input the grammar is total, so this always succeeds.
    pub fn parse(&self) -> MarkupNode {
        let bytes = self.input.as_bytes();
        let mut root = MarkupNode::new(NodeType::Root);
        let mut pos = 0;

        // grammar : until< eof, anything >
        while pos < bytes.len() {
            // anything : sor< anyString, url, subscript, superscript, overbar >
            if let Some((node, next)) = self.any_string(pos) {
                root.children.push(node);
                pos = next;
            } else if let Some((node, next)) = self.url(pos) {
                root.children.push(node);
                pos = next;
            } else if let Some((node, next)) = self.markup(pos) {
                if let Some(node) = node {
                    root.children.push(node);
                }
                pos = next;
            } else {
                // Unreachable: anyString only fails at a position where url
                // or markup matches. Defensive: consume one char as content.
                let next = next_char_boundary(self.input, pos);
                root.children.push(MarkupNode {
                    node_type: NodeType::AnyString,
                    content: Some(self.input[pos..next].to_string()),
                    children: Vec::new(),
                });
                pos = next;
            }
        }

        root
    }

    /// `anyString : plus< seq< not_at<markup>, not_at<url>, utf8::any > >`
    fn any_string(&self, start: usize) -> Option<(MarkupNode, usize)> {
        let mut pos = start;

        while pos < self.input.len() {
            if self.markup(pos).is_some() || self.url(pos).is_some() {
                break;
            }

            pos = next_char_boundary(self.input, pos);
        }

        if pos == start {
            return None;
        }

        let node = MarkupNode {
            node_type: NodeType::AnyString,
            content: Some(self.input[start..pos].to_string()),
            children: Vec::new(),
        };

        Some((node, pos))
    }

    /// `url : seq< sor<"http://", "https://">, plus< utf8::not_one<' '> > >`
    fn url(&self, start: usize) -> Option<(MarkupNode, usize)> {
        let rest = &self.input[start..];

        let scheme_len = if rest.starts_with("http://") {
            7
        } else if rest.starts_with("https://") {
            8
        } else {
            return None;
        };

        let mut pos = start + scheme_len;
        let body_start = pos;

        while pos < self.input.len() && self.input.as_bytes()[pos] != b' ' {
            pos = next_char_boundary(self.input, pos);
        }

        if pos == body_start {
            return None; // plus<> requires at least one char
        }

        let node = MarkupNode {
            node_type: NodeType::Url,
            content: Some(self.input[start..pos].to_string()),
            children: Vec::new(),
        };

        Some((node, pos))
    }

    /// `markup : sor< subscript, superscript, overbar >`
    ///
    /// On success the node is `None` if it was discarded by the
    /// `parse_tree::discard_empty` transform (no children).
    fn markup(&self, start: usize) -> Option<(Option<MarkupNode>, usize)> {
        let bytes = self.input.as_bytes();

        if start + 1 >= self.input.len() || bytes[start + 1] != b'{' {
            return None;
        }

        let node_type = match bytes[start] {
            b'_' => NodeType::Subscript,
            b'^' => NodeType::Superscript,
            b'~' => NodeType::Overbar,
            _ => return None,
        };

        let mut node = MarkupNode::new(node_type);
        let mut pos = start + 2;

        // until< string<'}'>, sor< anyStringWithinBraces, subscript,
        //                          superscript, overbar > >
        loop {
            if pos < bytes.len() && bytes[pos] == b'}' {
                pos += 1;
                break;
            }

            if let Some((child, next)) = self.any_string_within_braces(pos) {
                node.children.push(child);
                pos = next;
            } else if let Some((child, next)) = self.markup(pos) {
                if let Some(child) = child {
                    node.children.push(child);
                }
                pos = next;
            } else {
                // Closing '}' never found: the whole markup rule fails
                // (and the leading "~{" falls back into anyString).
                return None;
            }
        }

        // parse_tree::discard_empty: drop the node if it has no children.
        if node.children.is_empty() {
            Some((None, pos))
        } else {
            Some((Some(node), pos))
        }
    }

    /// `anyStringWithinBraces : plus< sor< seq< not_at<markup>, escapeSequence >,
    ///                                     seq< not_at<markup>, utf8::not_one<'}'> > > >`
    fn any_string_within_braces(&self, start: usize) -> Option<(MarkupNode, usize)> {
        let bytes = self.input.as_bytes();
        let mut pos = start;

        while pos < self.input.len() {
            if self.markup(pos).is_some() {
                break;
            }

            if let Some(next) = self.escape_sequence(pos) {
                pos = next;
                continue;
            }

            if bytes[pos] == b'}' {
                break;
            }

            pos = next_char_boundary(self.input, pos);
        }

        if pos == start {
            return None;
        }

        let node = MarkupNode {
            node_type: NodeType::AnyStringWithinBraces,
            content: Some(self.input[start..pos].to_string()),
            children: Vec::new(),
        };

        Some((node, pos))
    }

    /// `escapeSequence : seq< string<'{'>, identifier, string<'}'> >`
    ///
    /// PEGTL `identifier` is `[a-zA-Z_][a-zA-Z0-9_]*`.
    fn escape_sequence(&self, start: usize) -> Option<usize> {
        let bytes = self.input.as_bytes();

        if start >= bytes.len() || bytes[start] != b'{' {
            return None;
        }

        let mut pos = start + 1;

        if pos >= bytes.len() || !(bytes[pos].is_ascii_alphabetic() || bytes[pos] == b'_') {
            return None;
        }

        pos += 1;

        while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') {
            pos += 1;
        }

        if pos < bytes.len() && bytes[pos] == b'}' {
            Some(pos + 1)
        } else {
            None
        }
    }
}

/// Advance one UTF-8 code point (`utf8::any`).
fn next_char_boundary(s: &str, pos: usize) -> usize {
    let mut next = pos + 1;

    while next < s.len() && !s.is_char_boundary(next) {
        next += 1;
    }

    next.min(s.len())
}
