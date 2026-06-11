//! A minimal `XNODE` tree plus the two serializers used by the KiCad XML and
//! KiCad s-expression netlist writers
//! (`common/xnode.cpp` `XNODE::Format`, and `wxXmlDocument::Save`).
//!
//! The model is deliberately tiny: an element has a name, an ordered list of
//! attributes, optional text content, and ordered element children.  This is
//! exactly the shape `NETLIST_EXPORTER_XML::node()` builds.

/// One XML element.
#[derive(Debug, Clone, Default)]
pub struct XNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// Direct text content (a single `wxXML_TEXT_NODE` child).
    pub text: Option<String>,
    /// Multiple text-node children (used only by `<tstamps>`): in s-expression
    /// output each token is a separate quoted atom; in XML they are
    /// concatenated, each followed by a space except where the builder omits
    /// it.
    pub text_tokens: Option<Vec<String>>,
    pub children: Vec<XNode>,
}

impl XNode {
    pub fn new(name: &str) -> XNode {
        XNode {
            name: name.to_owned(),
            ..Default::default()
        }
    }

    /// `node(name, text)` — element with optional textual content.
    pub fn with_text(name: &str, text: &str) -> XNode {
        let mut n = XNode::new(name);
        if !text.is_empty() {
            n.text = Some(text.to_owned());
        }
        n
    }

    pub fn attr(&mut self, name: &str, value: &str) -> &mut XNode {
        self.attrs.push((name.to_owned(), value.to_owned()));
        self
    }

    pub fn child(&mut self, c: XNode) -> &mut XNode {
        self.children.push(c);
        self
    }

    // ============================ s-expression ============================
    //
    // Mirrors `XNODE::Format` (`common/xnode.cpp`) followed by the 9.0.2
    // s-expression pretty layout used by the KiCad netlist writer: 2-space
    // indentation per depth, attributes inline as `(name "value")` with the
    // string quoting/escaping of `OUTPUTFORMATTER::Quotes`.

    /// Render the tree as the `kicadsexpr` netlist (no trailing newline).
    pub fn to_sexpr(&self) -> String {
        let mut out = String::new();
        self.write_sexpr(&mut out, 0);
        out
    }

    fn write_sexpr(&self, out: &mut String, depth: usize) {
        out.push('(');
        out.push_str(&self.name);

        for (k, v) in &self.attrs {
            out.push_str(" (");
            out.push_str(k);
            out.push(' ');
            out.push_str(&quote_sexpr(v));
            out.push(')');
        }

        if let Some(text) = &self.text {
            out.push(' ');
            out.push_str(&quote_sexpr(text));
        }

        if let Some(tokens) = &self.text_tokens {
            for tok in tokens {
                out.push(' ');
                out.push_str(&quote_sexpr(tok));
            }
        }

        if self.children.is_empty() {
            out.push(')');
        } else {
            for child in &self.children {
                out.push('\n');
                for _ in 0..(depth + 1) {
                    out.push_str("  ");
                }
                child.write_sexpr(out, depth + 1);
            }
            out.push(')');
        }
    }

    // ================================ XML =================================
    //
    // Mirrors `wxXmlDocument::Save(stream, 2)`: 2-space indentation, attribute
    // values and text escaped with the XML entity rules, empty elements
    // collapsed to `<name/>`.

    /// Render the tree as a full `kicadxml` document (with header + trailing
    /// newline) like `wxXmlDocument::Save`.
    pub fn to_xml_document(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        self.write_xml(&mut out, 0);
        out.push('\n');
        out
    }

    fn write_xml(&self, out: &mut String, depth: usize) {
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&escape_xml_attr(v));
            out.push('"');
        }

        let has_text = self.text.as_ref().map(|t| !t.is_empty()).unwrap_or(false)
            || self.text_tokens.as_ref().map(|t| !t.is_empty()).unwrap_or(false);

        if self.children.is_empty() && !has_text {
            out.push_str("/>");
            return;
        }

        out.push('>');

        if self.children.is_empty() {
            // Text-only element on one line.
            if let Some(text) = &self.text {
                out.push_str(&escape_xml_text(text));
            }
            if let Some(tokens) = &self.text_tokens {
                // Each token is followed by a space (the C++ appends ' ' to
                // every extra-unit uuid); the primary uuid is the last token
                // and the C++ does NOT append a space to it.
                for (i, tok) in tokens.iter().enumerate() {
                    out.push_str(&escape_xml_text(tok));
                    if i + 1 < tokens.len() {
                        out.push(' ');
                    }
                }
            }
            out.push_str("</");
            out.push_str(&self.name);
            out.push('>');
            return;
        }

        // Element children: each on its own indented line.
        // (KiCad netlist nodes never mix text and element children.)
        for child in &self.children {
            out.push('\n');
            child.write_xml(out, depth + 1);
        }
        out.push('\n');
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

/// `OUTPUTFORMATTER::Quotes` — always wrap in double quotes, escaping
/// `\n \r \\ "`.
fn quote_sexpr(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// wx XML attribute escaping: `&`, `<`, `>`, `"`, plus tab/newline/cr as
/// numeric entities (matching `wxXml`'s `OutputString` for attributes).
fn escape_xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            other => out.push(other),
        }
    }
    out
}

/// wx XML text-node escaping: `&`, `<`, `>` (and `\r`).
fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sexpr_leaf_inline_parent_breaks() {
        let mut net = XNode::new("net");
        net.attr("code", "6").attr("name", "/top.x");
        let mut node = XNode::new("node");
        node.attr("ref", "J1").attr("pin", "1");
        net.child(node);
        // Parent with element children breaks; the leaf node stays inline and
        // the close paren attaches to the last child.
        assert_eq!(
            net.to_sexpr(),
            "(net (code \"6\") (name \"/top.x\")\n  (node (ref \"J1\") (pin \"1\")))"
        );
    }

    #[test]
    fn sexpr_quote_escaping() {
        let mut n = XNode::new("v");
        n.attr("x", "a\"b\\c");
        assert_eq!(n.to_sexpr(), "(v (x \"a\\\"b\\\\c\"))");
    }

    #[test]
    fn xml_entity_escaping_and_empty_element() {
        let mut pin = XNode::new("pin");
        pin.attr("num", "1").attr("name", "A->B");
        // Self-closing for attribute-only elements; `>` becomes `&gt;`.
        assert_eq!(pin.to_xml_document().trim_start_matches(|c| c != '<').lines().nth(1).unwrap(), "<pin num=\"1\" name=\"A-&gt;B\"/>");
    }

    #[test]
    fn xml_text_content_one_line() {
        let n = XNode::with_text("value", "Conn_01x03");
        let doc = n.to_xml_document();
        assert!(doc.contains("<value>Conn_01x03</value>"));
    }

    #[test]
    fn tstamps_tokens_sexpr_vs_xml() {
        let mut n = XNode::new("tstamps");
        n.text_tokens = Some(vec!["u1".into(), "u2".into(), "prim".into()]);
        assert_eq!(n.to_sexpr(), "(tstamps \"u1\" \"u2\" \"prim\")");
        assert!(n.to_xml_document().contains("<tstamps>u1 u2 prim</tstamps>"));
    }
}
