//! A faithful, minimal re-implementation of the subset of the
//! `p-ranav/argparse` library (`thirdparty/argparse/include/argparse/
//! argparse.hpp`) behaviour that `kicad-cli` relies on.
//!
//! Byte-for-byte parity of the help text, usage line, and error messages
//! with the C++ binary is a hard requirement (the upstream pytest suite and
//! our golden tests assert on this output), so this module mirrors the C++
//! `operator<<`, `usage()`, `get_arguments_length()` and
//! `get_length_of_longest_argument()` algorithms exactly rather than using a
//! third-party Rust argument parser whose formatting we could not control.
//!
//! NOTE(kicad parity): subcommand iteration order is the alphabetical order
//! of `std::map<std::string, ...> m_subparser_map`; we therefore keep
//! subparsers in a `BTreeMap`-equivalent sorted `Vec`.

use std::collections::BTreeMap;

/// Outcome of dispatching args down the command tree.
pub enum Dispatch {
    /// The leaf command was reached; here are its full path (e.g.
    /// `kicad-cli sym upgrade`) and parsed values.
    Run { path: String, args: ParsedArgs },
    /// `-h`/`--help` was requested at some parser; print this parser's help to
    /// stdout and exit 0.
    Help(String),
    /// A parse error occurred at the given parser. The C++ prints the error to
    /// stdout (via wxPrintf), then the offending command's help, then exits 1.
    Error { message: String, help: String },
}

/// The parsed values of a single command, looked up by canonical arg key
/// (the last name, e.g. `--output`, `--format`, or `input`).
#[derive(Debug, Default, Clone)]
pub struct ParsedArgs {
    /// Single-valued args (positionals and `nargs 0..1` optionals).
    pub values: BTreeMap<String, String>,
    /// Flag presence (`--force`, `--help`, ...).
    pub flags: BTreeMap<String, bool>,
    /// Appended (`.append()`) optionals like `--define-var`.
    pub appended: BTreeMap<String, Vec<String>>,
    /// Which optionals were explicitly supplied on the command line.
    pub used: BTreeMap<String, bool>,
}

impl ParsedArgs {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(|s| s.as_str())
    }

    pub fn get_or_default<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.values.get(key).map(|s| s.as_str()).unwrap_or(default)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.flags.get(key).copied().unwrap_or(false)
    }

    pub fn is_used(&self, key: &str) -> bool {
        self.used.get(key).copied().unwrap_or(false)
    }

    pub fn appended(&self, key: &str) -> &[String] {
        self.appended.get(key).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

/// `details::get_levenshtein_distance` (argparse.hpp:540).
fn levenshtein(s1: &str, s2: &str) -> usize {
    let a: Vec<char> = s1.chars().collect();
    let b: Vec<char> = s2.chars().collect();
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            if i == 0 {
                dp[i][j] = j;
            } else if j == 0 {
                dp[i][j] = i;
            } else if a[i - 1] == b[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            } else {
                dp[i][j] = 1 + dp[i - 1][j].min(dp[i][j - 1]).min(dp[i - 1][j - 1]);
            }
        }
    }
    dp[a.len()][b.len()]
}

/// `details::get_most_similar_string` (argparse.hpp:563) — iterates the
/// subcommand map in sorted (BTreeMap) order, keeping the first minimum.
fn most_similar(map: &BTreeMap<String, String>, input: &str) -> String {
    let mut best = String::new();
    let mut min = usize::MAX;
    for key in map.keys() {
        let d = levenshtein(key, input);
        if d < min {
            min = d;
            best = key.clone();
        }
    }
    best
}

/// The kind of value an argument consumes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NArgs {
    /// A boolean flag (`.flag().nargs(0)`): min==max==0.
    Flag,
    /// An optional that consumes exactly one value but tolerates zero
    /// (`default_value` + single value): nargs 0..1.
    ZeroOrOne,
    /// A positional that requires exactly one value: nargs 1..1.
    ExactlyOne,
}

/// Representation used for the `[default: ...]` suffix in help text.
#[derive(Clone, Debug)]
pub enum DefaultRepr {
    /// No default was set.
    None,
    /// A string default, rendered as `"value"`.
    Str(String),
    /// An empty appended-vector default, rendered as `{}`.
    EmptyMap,
}

/// A single argument definition.
#[derive(Clone, Debug)]
pub struct Arg {
    /// All accepted names, e.g. `["-o", "--output"]`, or `["input"]` for a
    /// positional. The first is the canonical key.
    pub names: Vec<String>,
    /// Metavar shown in help/usage (e.g. `INPUT_FILE`, `OUTPUT_FILE`).
    pub metavar: Option<String>,
    pub help: String,
    pub nargs: NArgs,
    pub default: DefaultRepr,
    /// `.append()` — may be supplied multiple times (collects into a vector).
    pub repeatable: bool,
}

impl Arg {
    pub fn is_positional(&self) -> bool {
        !self.names[0].starts_with('-')
    }

    /// `Argument::get_arguments_length()` (argparse.hpp:1166).
    fn arguments_length(&self) -> usize {
        let names_size: usize = self.names.iter().map(|s| s.len()).sum();

        if self.is_positional() {
            if let Some(mv) = &self.metavar {
                return 2 + mv.len();
            }
            return 2 + names_size + (self.names.len() - 1);
        }

        let mut size = names_size + 2 * (self.names.len() - 1);
        if let Some(mv) = &self.metavar {
            if self.nargs == NArgs::ExactlyOne {
                size += mv.len() + 1;
            }
        }
        size + 2
    }

    /// `Argument::get_inline_usage()` (argparse.hpp:1136) — for the usage line.
    fn inline_usage(&self) -> String {
        let longest = self
            .names
            .iter()
            .max_by_key(|s| s.len())
            .cloned()
            .unwrap_or_default();
        let mut out = String::new();
        out.push('['); // never required in our command set
        out.push_str(&longest);
        let metavar = self.metavar.clone().unwrap_or_else(|| "VAR".to_string());
        // max > 0 for ZeroOrOne and ExactlyOne; Flag has max == 0.
        if self.nargs != NArgs::Flag {
            out.push(' ');
            out.push_str(&metavar);
            // max > 1 never happens for our args.
        }
        out.push(']');
        out
    }

    /// `Argument::get_usage_full()` (argparse.hpp:1122): `name1/name2 METAVAR`.
    fn usage_full(&self) -> String {
        let mut out = self.names.join("/");
        let metavar = self.metavar.clone().unwrap_or_else(|| "VAR".to_string());
        if self.nargs != NArgs::Flag {
            out.push(' ');
            out.push_str(&metavar);
        }
        out
    }

    /// NArgsRange `operator<<` (argparse.hpp:1347). Includes the trailing
    /// space the C++ emits.
    fn nargs_spec(&self) -> &'static str {
        match self.nargs {
            // min==max==0 (flag) or ==1 (exact positional): nothing printed.
            NArgs::Flag | NArgs::ExactlyOne => "",
            NArgs::ZeroOrOne => "[nargs=0..1] ",
        }
    }

    /// The full help line, mirroring the `Argument` `operator<<`
    /// (argparse.hpp:1191). `width` is the column width
    /// (`get_length_of_longest_argument()`).
    fn format_help_line(&self, width: usize) -> String {
        // name_stream
        let mut name = String::from("  ");
        if self.is_positional() {
            if let Some(mv) = &self.metavar {
                name.push_str(mv);
            } else {
                name.push_str(&self.names.join(" "));
            }
        } else {
            name.push_str(&self.names.join(", "));
            if let Some(mv) = &self.metavar {
                if self.nargs == NArgs::ExactlyOne {
                    name.push(' ');
                    name.push_str(mv);
                }
            }
        }

        let mut out = String::new();
        // std::left << std::setw(width) << name
        out.push_str(&name);
        if name.len() < width {
            out.push_str(&" ".repeat(width - name.len()));
        }

        let hspace = "  ";
        // Our help strings may contain '\n'; replicate the multiline indent.
        if self.help.contains('\n') {
            // NOTE(kicad parity): continuation lines print `name_padding`
            // (= name length) but under `stream.width(width)`, so the field is
            // padded out to the column width (argparse.hpp:1233). The result is
            // therefore `max(name.len(), width)` spaces, i.e. width-aligned.
            let pad_len = name.len().max(width);
            let name_padding = " ".repeat(pad_len);
            let mut first = true;
            // Split keeping the structure: C++ writes each line including its
            // trailing '\n' inline, padding subsequent lines.
            let mut prev = 0usize;
            let bytes = self.help.as_bytes();
            for (i, b) in bytes.iter().enumerate() {
                if *b == b'\n' {
                    let line = &self.help[prev..=i];
                    if first {
                        out.push_str(hspace);
                        out.push_str(line);
                        first = false;
                    } else {
                        out.push_str(&name_padding);
                        out.push_str(hspace);
                        out.push_str(line);
                    }
                    prev = i + 1;
                }
            }
            if prev < self.help.len() {
                let leftover = &self.help[prev..];
                out.push_str(&name_padding);
                out.push_str(hspace);
                out.push_str(leftover);
            }
        } else {
            out.push_str(hspace);
            out.push_str(&self.help);
        }

        if !self.help.is_empty() {
            out.push(' ');
        }
        out.push_str(self.nargs_spec());

        match &self.default {
            DefaultRepr::None => {}
            DefaultRepr::Str(s) if self.nargs != NArgs::Flag => {
                out.push_str(&format!("[default: \"{s}\"]"));
            }
            DefaultRepr::Str(_) => {}
            DefaultRepr::EmptyMap if self.nargs != NArgs::Flag => {
                out.push_str("[default: {}]");
            }
            DefaultRepr::EmptyMap => {}
        }

        out.push('\n');
        out
    }
}

/// Recompute a parser's `route_path` (and its whole subtree) from a new prefix.
fn set_route_path(parser: &mut Parser, new_path: String) {
    for child in parser.children.values_mut() {
        let child_path = format!("{} {}", new_path, child.name);
        set_route_path(child, child_path);
    }
    parser.route_path = new_path;
}

/// A parser for one command (mirrors `argparse::ArgumentParser`).
pub struct Parser {
    /// Full path used in `Usage:` (e.g. `kicad-cli sym upgrade`). For the
    /// root parser this is just the program name. NOTE: for nested commands
    /// this is the *parent's name* + child name (e.g. `export svg`), matching
    /// the C++ argparse usage rendering — so it is NOT unique across the tree
    /// (`pcb export svg` and `sch export svg` share `export svg`). Use
    /// [`Parser::route_path`] for routing.
    pub path: String,
    /// The full unambiguous chain from the root (e.g. `kicad-cli pcb export
    /// svg`), used only for handler routing (never rendered). Set by
    /// `add_subparser`.
    pub route_path: String,
    /// The single-token program name of this parser (e.g. `upgrade`).
    pub name: String,
    pub description: String,
    pub positionals: Vec<Arg>,
    pub optionals: Vec<Arg>,
    /// command -> description, alphabetically ordered (BTreeMap == std::map).
    pub subcommands: BTreeMap<String, String>,
    /// Child parsers keyed by subcommand name (sorted == std::map order).
    pub children: BTreeMap<String, Parser>,
}

impl Parser {
    pub fn new(name: &str) -> Self {
        let mut p = Parser {
            path: name.to_string(),
            route_path: name.to_string(),
            name: name.to_string(),
            description: String::new(),
            positionals: Vec::new(),
            optionals: Vec::new(),
            subcommands: BTreeMap::new(),
            children: BTreeMap::new(),
        };
        // Every COMMAND adds -h/--help first (command.cpp:40).
        p.optionals.push(Arg {
            names: vec!["-h".into(), "--help".into()],
            metavar: None,
            help: "Shows help message and exits".into(),
            nargs: NArgs::Flag,
            default: DefaultRepr::None,
            repeatable: false,
        });
        p
    }

    pub fn add_optional(&mut self, arg: Arg) {
        self.optionals.push(arg);
    }

    pub fn add_positional(&mut self, arg: Arg) {
        self.positionals.push(arg);
    }

    /// `add_subparser` (argparse.hpp:2263): the child's `m_parser_path`
    /// becomes "<parent program-name> <child program-name>". Note this uses
    /// the parent's *name*, not its full path, so nested commands show e.g.
    /// `sym upgrade` and `export svg` (not `kicad-cli sym upgrade`).
    pub fn add_subparser(&mut self, mut child: Parser) {
        child.path = format!("{} {}", self.name, child.name);
        // route_path is the full chain from the root. Since parsers are built
        // bottom-up, recompute the child's whole route subtree from this
        // parent's route_path.
        let child_route = format!("{} {}", self.route_path, child.name);
        set_route_path(&mut child, child_route);
        self.subcommands
            .insert(child.name.clone(), child.description.clone());
        self.children.insert(child.name.clone(), child);
    }

    /// Canonical key for an argument = its last name (argparse stores
    /// `--output` over `-o`, `--define-var` over its short form, etc.). We use
    /// the longest/last `--` name where present.
    fn key_of(arg: &Arg) -> String {
        arg.names
            .iter()
            .find(|n| n.starts_with("--"))
            .cloned()
            .unwrap_or_else(|| arg.names[0].clone())
    }

    fn find_optional(&self, name: &str) -> Option<&Arg> {
        self.optionals.iter().find(|a| a.names.iter().any(|n| n == name))
    }

    /// Dispatch the token stream (NOT including the program name) into the
    /// command tree, mirroring `parse_args_internal` (argparse.hpp:2354).
    pub fn dispatch(&self, args: &[String]) -> Dispatch {
        let mut parsed = ParsedArgs::default();
        let mut pos_idx = 0usize;
        let mut i = 0usize;

        while i < args.len() {
            let cur = &args[i];

            // Handle `--name=value` splitting (argparse preprocess_arguments).
            let (token, inline_val): (&str, Option<String>) =
                if cur.starts_with("--") {
                    if let Some(eq) = cur.find('=') {
                        let (n, v) = cur.split_at(eq);
                        if self.find_optional(n).is_some() {
                            (n, Some(v[1..].to_string()))
                        } else {
                            (cur.as_str(), None)
                        }
                    } else {
                        (cur.as_str(), None)
                    }
                } else {
                    (cur.as_str(), None)
                };

            let is_positional = !token.starts_with('-') || token == "-";

            if is_positional {
                if pos_idx >= self.positionals.len() {
                    // Try subparsers.
                    if let Some(child) = self.children.get(token) {
                        return child.dispatch(&args[i + 1..]);
                    }

                    if self.positionals.is_empty() {
                        if !self.subcommands.is_empty() {
                            let suggestion = most_similar(&self.subcommands, token);
                            return Dispatch::Error {
                                message: format!(
                                    "Failed to parse '{token}', did you mean '{suggestion}'"
                                ),
                                help: self.help(),
                            };
                        }
                        // Suggest a value-taking optional, else generic.
                        for opt in &self.optionals {
                            if opt.nargs != NArgs::Flag {
                                let key = Self::key_of(opt);
                                if !parsed.is_used(&key) {
                                    return Dispatch::Error {
                                        message: format!(
                                            "Zero positional arguments expected, did you mean {}",
                                            opt.usage_full()
                                        ),
                                        help: self.help(),
                                    };
                                }
                            }
                        }
                        return Dispatch::Error {
                            message: "Zero positional arguments expected".into(),
                            help: self.help(),
                        };
                    } else {
                        return Dispatch::Error {
                            message: format!(
                                "Maximum number of positional arguments exceeded, failed to parse '{token}'"
                            ),
                            help: self.help(),
                        };
                    }
                }

                let key = Self::key_of(&self.positionals[pos_idx]);
                parsed.values.insert(key, token.to_string());
                pos_idx += 1;
                i += 1;
                continue;
            }

            // Optional argument.
            if token == "-h" || token == "--help" {
                return Dispatch::Help(self.help());
            }

            if let Some(opt) = self.find_optional(token) {
                let key = Self::key_of(opt);
                parsed.used.insert(key.clone(), true);
                match opt.nargs {
                    NArgs::Flag => {
                        parsed.flags.insert(key, true);
                        i += 1;
                    }
                    NArgs::ZeroOrOne | NArgs::ExactlyOne => {
                        let value = if let Some(v) = inline_val {
                            i += 1;
                            v
                        } else if i + 1 < args.len() {
                            let v = args[i + 1].clone();
                            i += 2;
                            v
                        } else {
                            // nargs 0..1 tolerates no value; keep default.
                            i += 1;
                            continue;
                        };
                        if opt.repeatable {
                            parsed.appended.entry(key).or_default().push(value);
                        } else {
                            parsed.values.insert(key, value);
                        }
                    }
                }
                continue;
            }

            return Dispatch::Error {
                message: format!("Unknown argument: {token}"),
                help: self.help(),
            };
        }

        // Post-parse validation: required positionals must be filled.
        if pos_idx < self.positionals.len() {
            let missing = &self.positionals[pos_idx];
            // `input: 1 argument(s) expected. 0 provided.`
            let label = missing.names[0].clone();
            return Dispatch::Error {
                message: format!("{label}: 1 argument(s) expected. 0 provided."),
                help: self.help(),
            };
        }

        Dispatch::Run {
            path: self.route_path.clone(),
            args: parsed,
        }
    }

    /// `get_length_of_longest_argument()` (argparse.hpp:2545).
    fn longest_argument(&self) -> usize {
        let mut max = 0usize;
        for a in self.positionals.iter().chain(self.optionals.iter()) {
            max = max.max(a.arguments_length());
        }
        for command in self.subcommands.keys() {
            max = max.max(command.len());
        }
        max
    }

    /// `usage()` (argparse.hpp:2104), single-line variant (KiCad never sets
    /// `set_usage_max_line_width`).
    pub fn usage(&self) -> String {
        let mut curline = String::from("Usage: ");
        curline.push_str(&self.path);

        for a in &self.optionals {
            curline.push(' ');
            curline.push_str(&a.inline_usage());
        }
        for a in &self.positionals {
            let pos = a.metavar.clone().unwrap_or_else(|| a.names[0].clone());
            curline.push(' ');
            curline.push_str(&pos);
        }
        if !self.subcommands.is_empty() {
            curline.push_str(" {");
            let mut first = true;
            for command in self.subcommands.keys() {
                if first {
                    curline.push_str(command);
                    first = false;
                } else {
                    curline.push(',');
                    curline.push_str(command);
                }
            }
            curline.push('}');
        }
        curline
    }

    /// The full help message (`operator<<`, argparse.hpp:2003).
    pub fn help(&self) -> String {
        let width = self.longest_argument();
        let mut out = String::new();
        out.push_str(&self.usage());
        out.push_str("\n\n");

        if !self.description.is_empty() {
            out.push_str(&self.description);
            out.push_str("\n\n");
        }

        let has_positionals = !self.positionals.is_empty();
        if has_positionals {
            out.push_str("Positional arguments:\n");
            for a in &self.positionals {
                out.push_str(&a.format_help_line(width));
            }
        }

        if !self.optionals.is_empty() {
            if has_positionals {
                out.push('\n');
            }
            out.push_str("Optional arguments:\n");
            for a in &self.optionals {
                out.push_str(&a.format_help_line(width));
            }
        }

        if !self.subcommands.is_empty() {
            // prefix newline unless there were neither positionals nor optionals
            if has_positionals || !self.optionals.is_empty() {
                out.push('\n');
            }
            out.push_str("Subcommands:\n");
            for (command, desc) in &self.subcommands {
                // std::setw(2) << " " then setw(width-2) << command
                out.push_str("  ");
                out.push_str(command);
                let pad = width.saturating_sub(2);
                if command.len() < pad {
                    out.push_str(&" ".repeat(pad - command.len()));
                }
                out.push(' ');
                out.push_str(desc);
                out.push('\n');
            }
        }

        out
    }
}
