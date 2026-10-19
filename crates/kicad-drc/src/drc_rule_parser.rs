//! Port of `drc_rule_parser.cpp`/`.h`: [`DrcRulesParser`]
//! (`DRC_RULES_PARSER`) — the `(version ...) (rule ...)` `.kicad_dru`
//! s-expression language, parsed over [`kicad_sexpr`]'s `DsnLexer` with the
//! [`DrcKeyword`] table.
//!
//! Diagnostics are collected into a [`Reporter`]; like the C++ (`reportError`),
//! a parse error without a reporter is fatal (returned as `Err`), whereas with
//! a reporter the parser records the message and keeps going where it can.
//! The expression-value sub-parser (`parseValueWithUnits`) uses the same
//! [`kicad_eval`] PCB evaluator the C++ does.

use kicad_eval::eda_units::{EdaIuScale, EdaUnits, PCB_IU_SCALE};
use kicad_eval::libeval_compiler::{Compiler, Context, Ucode, VarType};
use kicad_eval::pcbexpr_units::{PcbUnitResolver, PcbUnitlessResolver};
use kicad_sexpr::dsnlexer::{DsnLexer, Token};
use kicad_pcb::lset::Lset;

use crate::drc_rule::{
    ConstraintOption, DrcConstraint, DrcConstraintType, DrcRule, Severity, ZoneConnection,
    DRC_DISALLOW_BLIND_VIAS, DRC_DISALLOW_BURIED_VIAS, DRC_DISALLOW_FOOTPRINTS,
    DRC_DISALLOW_GRAPHICS, DRC_DISALLOW_HOLES, DRC_DISALLOW_MICRO_VIAS, DRC_DISALLOW_PADS,
    DRC_DISALLOW_TEXTS, DRC_DISALLOW_THROUGH_VIAS, DRC_DISALLOW_TRACKS, DRC_DISALLOW_ZONES,
};
use crate::drc_rule_condition::DrcRuleCondition;
use crate::drc_rules_lexer::DrcKeyword;

/// `DRC_RULE_FILE_VERSION`.
pub const DRC_RULE_FILE_VERSION: i32 = 20200610;

type Tok = Token<DrcKeyword>;

/// A diagnostic collector standing in for the C++ `REPORTER`.
#[derive(Debug, Default)]
pub struct Reporter {
    pub messages: Vec<(Severity, String)>,
}

impl Reporter {
    /// The `Severity::Error` messages recorded so far (empty when the source
    /// parsed cleanly; warnings such as deprecations are not included).
    pub fn error_messages(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|(s, _)| *s == Severity::Error)
            .map(|(_, m)| m.clone())
            .collect()
    }

    pub fn report(&mut self, severity: Severity, msg: impl Into<String>) {
        self.messages.push((severity, msg.into()));
    }

    /// `HasMessageOfSeverity(RPT_SEVERITY_ERROR)`.
    pub fn has_error(&self) -> bool {
        self.messages.iter().any(|(s, _)| *s == Severity::Error)
    }

    pub fn has_message(&self) -> bool {
        !self.messages.is_empty()
    }
}

/// Parse error returned when no reporter absorbs it (the `THROW_PARSE_ERROR`
/// path).
#[derive(Debug, thiserror::Error)]
#[error("{message} (line {line}, offset {offset})")]
pub struct DrcParseError {
    pub message: String,
    pub line: u32,
    pub offset: isize,
}

/// Port of `DRC_RULES_PARSER`.
pub struct DrcRulesParser<'a> {
    lexer: DsnLexer<'a, DrcKeyword>,
    required_version: i32,
    too_recent: bool,
}

impl<'a> DrcRulesParser<'a> {
    /// `DRC_RULES_PARSER( aSource, aSourceDescr )`.
    pub fn new(source: &'a str, source_descr: impl Into<String>) -> Self {
        DrcRulesParser {
            lexer: DsnLexer::with_keywords(source.as_bytes(), source_descr.into()),
            required_version: 0,
            too_recent: false,
        }
    }

    pub fn required_version(&self) -> i32 {
        self.required_version
    }

    pub fn too_recent(&self) -> bool {
        self.too_recent
    }

    fn next_tok(&mut self) -> Result<Tok, DrcParseError> {
        self.lexer.next_tok().map_err(|e| self.make_error(e.to_string(), 0))
    }

    fn make_error(&self, message: impl Into<String>, offset: isize) -> DrcParseError {
        DrcParseError {
            message: message.into(),
            line: self.lexer.cur_line_number(),
            offset: self.lexer.cur_offset() + offset,
        }
    }

    /// `reportError`: with a reporter, record; without, return Err. The `|`
    /// detail-splitting of the C++ is preserved (the part before `|` is the
    /// headline).
    fn report_error(
        &self,
        reporter: Option<&mut Reporter>,
        message: &str,
        offset: isize,
    ) -> Result<(), DrcParseError> {
        let first = message.split('|').next().unwrap_or(message).to_string();

        match reporter {
            Some(r) => {
                // `reportError` with a reporter: "ERROR: <a href='line:offset'>…".
                r.report(
                    Severity::Error,
                    format!(
                        "ERROR: line {}, offset {}: {message}",
                        self.lexer.cur_line_number(),
                        self.lexer.cur_offset() + offset
                    ),
                );
                Ok(())
            }
            None => Err(self.make_error(first, offset)),
        }
    }

    fn report_deprecation(reporter: Option<&mut Reporter>, old_token: &str, new_token: &str) {
        if let Some(r) = reporter {
            r.report(
                Severity::Warning,
                format!(
                    "The '{old_token}' keyword has been deprecated.  Please use '{new_token}' instead."
                ),
            );
        }
    }

    /// `FromUTF8()` equivalent.
    fn cur_text(&self) -> String {
        self.lexer.curr_text().to_string()
    }

    /// `GetCurStrAsToken()`: re-interpret a quoted string as a keyword.
    fn cur_str_as_token(&self) -> Tok {
        match DrcKeyword::from_token_pub(self.lexer.curr_text()) {
            Some(kw) => Token::Keyword(kw),
            None => Token::String,
        }
    }

    fn check_unresolved_text_variable(
        &self,
        reporter: Option<&mut Reporter>,
    ) -> Result<bool, DrcParseError> {
        if let Some(pos) = self.lexer.curr_text().find("${") {
            self.report_error(reporter, "Unresolved text variable", pos as isize)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// `Parse()`. Collects every `(rule ...)` into the returned vector.
    pub fn parse(
        &mut self,
        reporter: &mut Reporter,
    ) -> Result<Vec<DrcRule>, DrcParseError> {
        let mut rules = Vec::new();
        let mut have_version = false;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Eof {
                break;
            }

            if self.check_unresolved_text_variable(Some(reporter))? {
                continue;
            }

            if token != Token::Left {
                self.report_error(Some(reporter), "Missing '('.", 0)?;
            }

            token = self.next_tok()?;

            if !have_version && token != Token::Keyword(DrcKeyword::Version) {
                self.report_error(Some(reporter), "Missing version statement.", 0)?;
                have_version = true;
            }

            match token {
                Token::Keyword(DrcKeyword::Version) => {
                    have_version = true;
                    self.parse_version(Some(reporter))?;
                }
                Token::Keyword(DrcKeyword::Rule) => {
                    rules.push(self.parse_drc_rule(Some(reporter))?);
                }
                Token::Eof => {
                    self.report_error(Some(reporter), "Incomplete statement.", 0)?;
                }
                _ => {
                    self.expected(Some(reporter), "rule or version")?;
                }
            }
        }

        if !reporter.has_message() {
            reporter.report(Severity::Info, "No errors found.");
        }

        Ok(rules)
    }

    fn parse_version(&mut self, mut reporter: Option<&mut Reporter>) -> Result<(), DrcParseError> {
        let token = self.next_tok()?;

        if token == Token::Right {
            self.report_error(reporter, "Missing version number.", 0)?;
        } else if token == Token::Number {
            self.required_version =
                self.lexer.curr_text().parse::<i64>().unwrap_or(0) as i32;
            self.too_recent = self.required_version > DRC_RULE_FILE_VERSION;

            if self.next_tok()? != Token::Right {
                self.report_error(reporter.as_deref_mut(), "Missing ')'.", 0)?;
            }
        } else {
            self.expected(reporter, "version number")?;
        }
        Ok(())
    }

    fn expected(
        &mut self,
        reporter: Option<&mut Reporter>,
        expected_tokens: &str,
    ) -> Result<(), DrcParseError> {
        let msg = if self.lexer.curr_text().starts_with("${") {
            "Unresolved text variable.".to_string()
        } else {
            format!(
                "Unrecognized item '{}'.| Expected {}.",
                self.cur_text(),
                expected_tokens
            )
        };

        self.report_error(reporter, &msg, 0)?;
        self.parse_unknown()?;
        Ok(())
    }

    /// `parseUnknown()`: skip a balanced subtree.
    fn parse_unknown(&mut self) -> Result<(), DrcParseError> {
        let mut depth = 1;
        loop {
            let token = self.next_tok()?;
            if token == Token::Eof {
                break;
            }
            if token == Token::Left {
                depth += 1;
            }
            if token == Token::Right {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    /// `parseExpression()`: read a balanced subtree as a space-joined string.
    fn parse_expression(&mut self, reporter: &mut Reporter) -> Result<String, DrcParseError> {
        let mut expr = String::new();
        let mut depth = 1;

        loop {
            let token = self.next_tok()?;
            if token == Token::Eof {
                break;
            }
            if token == Token::Left {
                depth += 1;
            }
            if token == Token::Right {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }

            if !expr.is_empty() {
                expr.push(' '); // CurSeparator()
            }

            self.check_unresolved_text_variable(Some(reporter))?;
            expr.push_str(self.lexer.curr_text());
        }

        Ok(expr)
    }

    fn parse_drc_rule(&mut self, mut reporter: Option<&mut Reporter>) -> Result<DrcRule, DrcParseError> {
        let mut rule = DrcRule::new();

        let mut token = self.next_tok()?;

        if !token.is_symbol() {
            self.report_error(reporter.as_deref_mut(), "Missing rule name.", 0)?;
        }

        self.check_unresolved_text_variable(reporter.as_deref_mut())?;
        rule.name = self.cur_text();

        loop {
            token = self.next_tok()?;
            if token == Token::Right || token == Token::Eof {
                break;
            }

            if self.check_unresolved_text_variable(reporter.as_deref_mut())? {
                continue;
            }

            if token != Token::Left {
                self.report_error(reporter.as_deref_mut(), "Missing '('.", 0)?;
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(DrcKeyword::Constraint) => {
                    self.parse_constraint(&mut rule, reporter.as_deref_mut())?;
                }
                Token::Keyword(DrcKeyword::Condition) => {
                    self.parse_rule_condition(&mut rule, reporter.as_deref_mut())?;
                }
                Token::Keyword(DrcKeyword::Layer) => {
                    if rule.layer_condition != Lset::all_layers_mask() {
                        self.report_error(
                            reporter.as_deref_mut(),
                            "'layer' keyword already present.",
                            0,
                        )?;
                    }
                    rule.layer_condition =
                        self.parse_layer(&mut rule.layer_source, reporter.as_deref_mut())?;
                }
                Token::Keyword(DrcKeyword::Severity) => {
                    rule.severity = self.parse_severity(reporter.as_deref_mut())?;
                }
                Token::Eof => {
                    self.report_error(reporter.as_deref_mut(), "Incomplete statement.", 0)?;
                    return Ok(rule);
                }
                _ => {
                    self.expected(reporter.as_deref_mut(), "constraint, condition, or disallow")?;
                }
            }
        }

        if self.lexer.cur_tok() != Token::Right {
            self.report_error(reporter, "Missing ')'.", 0)?;
        }

        Ok(rule)
    }

    fn parse_rule_condition(
        &mut self,
        rule: &mut DrcRule,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let token = self.next_tok()?;

        if token == Token::Right {
            self.report_error(reporter, "Missing condition expression.", 0)?;
        } else if token.is_symbol() {
            self.check_unresolved_text_variable(reporter.as_deref_mut())?;
            let mut cond = DrcRuleCondition::new(self.cur_text());

            if let Err(msgs) = cond.compile() {
                if let Some(r) = reporter.as_deref_mut() {
                    let line = self.lexer.cur_line_number();
                    for m in msgs {
                        r.report(Severity::Error, format!("ERROR: line {line}: {m}"));
                    }
                } else {
                    return Err(self.make_error(
                        format!("Could not parse expression '{}'.", self.cur_text()),
                        0,
                    ));
                }
            }

            rule.condition = Some(cond);

            if self.next_tok()? != Token::Right {
                self.report_error(reporter, "Missing ')'.", 0)?;
            }
        } else {
            self.expected(reporter, "quoted expression")?;
        }
        Ok(())
    }

    fn parse_constraint(
        &mut self,
        rule: &mut DrcRule,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let mut c = DrcConstraint::new(DrcConstraintType::Null);
        let mut units_type = UnitsType::Unitless;
        let mut allows_time_domain = false;

        let mut token = self.next_tok()?;

        if self.check_unresolved_text_variable(reporter.as_deref_mut())? {
            return Ok(());
        }

        // Deprecation rewrites.
        token = match token {
            Token::Keyword(DrcKeyword::MechanicalClearance) => {
                Self::report_deprecation(
                    reporter.as_deref_mut(),
                    "mechanical_clearance",
                    "physical_clearance",
                );
                Token::Keyword(DrcKeyword::PhysicalClearance)
            }
            Token::Keyword(DrcKeyword::MechanicalHoleClearance) => {
                Self::report_deprecation(
                    reporter.as_deref_mut(),
                    "mechanical_hole_clearance",
                    "physical_hole_clearance",
                );
                Token::Keyword(DrcKeyword::PhysicalHoleClearance)
            }
            Token::Keyword(DrcKeyword::Hole) => {
                Self::report_deprecation(reporter.as_deref_mut(), "hole", "hole_size");
                Token::Keyword(DrcKeyword::HoleSize)
            }
            other => other,
        };

        if token == Token::Right || token == Token::Eof {
            self.report_error(reporter, "Missing constraint type.|  Expected ...", 0)?;
            return Ok(());
        }

        c.constraint_type = match token {
            Token::Keyword(kw) => match constraint_type_for_keyword(kw) {
                Some(ct) => ct,
                None => {
                    self.expected(reporter, "a constraint type")?;
                    return Ok(());
                }
            },
            _ => {
                self.expected(reporter, "a constraint type")?;
                return Ok(());
            }
        };

        if rule.find_constraint(c.constraint_type).is_some() {
            self.report_error(
                reporter.as_deref_mut(),
                &format!("Rule already has a '{}' constraint.", self.cur_text()),
                0,
            )?;
        }

        let unitless = matches!(
            c.constraint_type,
            DrcConstraintType::ViaCount
                | DrcConstraintType::MinResolvedSpokes
                | DrcConstraintType::TrackAngle
                | DrcConstraintType::ViaDangling
                | DrcConstraintType::BridgedMask
        );

        allows_time_domain = allows_time_domain
            || matches!(
                c.constraint_type,
                DrcConstraintType::Length
                    | DrcConstraintType::NetChainLength
                    | DrcConstraintType::NetChainStubLength
                    | DrcConstraintType::Skew
            );

        // Special-cased constraint bodies.
        match c.constraint_type {
            DrcConstraintType::Disallow => {
                return self.parse_disallow(rule, c, reporter);
            }
            DrcConstraintType::NetChainReturnPath => {
                return self.parse_return_path(rule, c, reporter);
            }
            DrcConstraintType::ZoneConnection => {
                return self.parse_zone_connection(rule, c, reporter);
            }
            DrcConstraintType::MinResolvedSpokes => {
                return self.parse_min_spokes(rule, c, reporter);
            }
            DrcConstraintType::Assertion => {
                return self.parse_assertion(rule, c, reporter);
            }
            _ => {}
        }

        // Generic (min/opt/max/within_diff_pairs) body.
        loop {
            token = self.next_tok()?;
            if token == Token::Right || token == Token::Eof {
                break;
            }
            if token != Token::Left {
                self.report_error(reporter.as_deref_mut(), "Missing '('.", 0)?;
            }
            token = self.next_tok()?;

            match token {
                Token::Keyword(DrcKeyword::WithinDiffPairs) => {
                    if c.constraint_type == DrcConstraintType::Skew {
                        c.set_option(ConstraintOption::SkewWithinDiffPairs);
                    } else {
                        self.report_error(
                            reporter.as_deref_mut(),
                            "within_diff_pairs option invalid for constraint type.",
                            0,
                        )?;
                    }
                    if self.next_tok()? != Token::Right {
                        self.report_error(reporter.as_deref_mut(), "Missing ')'.", 0)?;
                    }
                }
                Token::Keyword(kw @ (DrcKeyword::Min | DrcKeyword::Max | DrcKeyword::Opt)) => {
                    let label = match kw {
                        DrcKeyword::Min => "min",
                        DrcKeyword::Max => "max",
                        _ => "opt",
                    };
                    let expr = self.parse_expression(reporter.as_deref_mut().unwrap_or(&mut Reporter::default()))?;
                    if expr.is_empty() {
                        self.report_error(
                            reporter.as_deref_mut(),
                            &format!("Missing {label} value."),
                            0,
                        )?;
                        continue;
                    }
                    let (value, units) = parse_value_with_units(&expr, unitless);
                    self.validate_and_set_value(
                        &mut c,
                        &mut units_type,
                        allows_time_domain,
                        value,
                        units,
                        kw,
                        reporter.as_deref_mut(),
                    )?;
                }
                Token::Eof => {
                    self.report_error(reporter, "Incomplete statement.", 0)?;
                    return Ok(());
                }
                _ => {
                    self.expected(reporter.as_deref_mut(), "min, max, opt, or within_diff_pairs")?;
                }
            }
        }

        rule.add_constraint(c);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_and_set_value(
        &self,
        c: &mut DrcConstraint,
        units_type: &mut UnitsType,
        allows_time_domain: bool,
        value: i32,
        units: EdaUnits,
        which: DrcKeyword,
        reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let new_type = units_type_from_units(units);

        let mut rep = reporter;

        if !allows_time_domain && new_type == UnitsType::Time {
            self.report_error(rep.as_deref_mut(), "Time based units not allowed for constraint type.", 0)?;
        }

        let has_any = c.value.has_min() || c.value.has_max() || c.value.has_opt();
        if has_any && *units_type != new_type {
            self.report_error(rep, "Mixed units for constraint values.", 0)?;
        }

        *units_type = new_type;

        match which {
            DrcKeyword::Min => c.value.set_min(value),
            DrcKeyword::Max => c.value.set_max(value),
            DrcKeyword::Opt => c.value.set_opt(value),
            _ => {}
        }

        if allows_time_domain {
            if *units_type == UnitsType::Time {
                c.set_option(ConstraintOption::TimeDomain);
                c.clear_option(ConstraintOption::SpaceDomain);
            } else {
                c.set_option(ConstraintOption::SpaceDomain);
                c.clear_option(ConstraintOption::TimeDomain);
            }
        }

        Ok(())
    }

    fn parse_disallow(
        &mut self,
        rule: &mut DrcRule,
        mut c: DrcConstraint,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }
            if token == Token::String {
                token = self.cur_str_as_token();
            }

            match token {
                Token::Keyword(DrcKeyword::Track) => c.disallow_flags |= DRC_DISALLOW_TRACKS,
                Token::Keyword(DrcKeyword::Via) => {
                    c.disallow_flags |= DRC_DISALLOW_THROUGH_VIAS
                        | DRC_DISALLOW_BLIND_VIAS
                        | DRC_DISALLOW_BURIED_VIAS
                        | DRC_DISALLOW_MICRO_VIAS
                }
                Token::Keyword(DrcKeyword::ThroughVia) => {
                    c.disallow_flags |= DRC_DISALLOW_THROUGH_VIAS
                }
                Token::Keyword(DrcKeyword::BlindVia) => c.disallow_flags |= DRC_DISALLOW_BLIND_VIAS,
                Token::Keyword(DrcKeyword::BuriedVia) => {
                    c.disallow_flags |= DRC_DISALLOW_BURIED_VIAS
                }
                Token::Keyword(DrcKeyword::MicroVia) => c.disallow_flags |= DRC_DISALLOW_MICRO_VIAS,
                Token::Keyword(DrcKeyword::Pad) => c.disallow_flags |= DRC_DISALLOW_PADS,
                Token::Keyword(DrcKeyword::Zone) => c.disallow_flags |= DRC_DISALLOW_ZONES,
                Token::Keyword(DrcKeyword::Text) => c.disallow_flags |= DRC_DISALLOW_TEXTS,
                Token::Keyword(DrcKeyword::Graphic) => c.disallow_flags |= DRC_DISALLOW_GRAPHICS,
                Token::Keyword(DrcKeyword::Hole) => c.disallow_flags |= DRC_DISALLOW_HOLES,
                Token::Keyword(DrcKeyword::Footprint) => {
                    c.disallow_flags |= DRC_DISALLOW_FOOTPRINTS
                }
                Token::Eof => {
                    self.report_error(reporter, "Missing ')'.", 0)?;
                    return Ok(());
                }
                _ => {
                    self.expected(
                        reporter.as_deref_mut(),
                        "track, via, through_via, blind_via, micro_via, buried_via, pad, zone, text, graphic, hole, or footprint.",
                    )?;
                    return Ok(());
                }
            }
        }

        if self.lexer.cur_tok() != Token::Right {
            self.report_error(reporter, "Missing ')'.", 0)?;
        }

        rule.add_constraint(c);
        Ok(())
    }

    fn parse_return_path(
        &mut self,
        rule: &mut DrcRule,
        mut c: DrcConstraint,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }
            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(DrcKeyword::Layer) => {
                    self.lexer.need_symbol_or_number().map_err(|e| self.make_error(e.to_string(), 0))?;
                    c.reference_layer = self.cur_text();
                    self.lexer.need_right().map_err(|e| self.make_error(e.to_string(), 0))?;
                }
                Token::Keyword(DrcKeyword::Net) => {
                    self.lexer.need_symbol_or_number().map_err(|e| self.make_error(e.to_string(), 0))?;
                    c.reference_net = self.cur_text();
                    self.lexer.need_right().map_err(|e| self.make_error(e.to_string(), 0))?;
                }
                Token::Eof => {
                    self.report_error(reporter, "Missing ')'.", 0)?;
                    return Ok(());
                }
                _ => {
                    // Unknown sub-option; skip its subtree.
                    while self.next_tok()? != Token::Right {}
                }
            }
            // Silence unused-mut warnings on the reporter binding path.
            let _ = reporter.as_deref_mut();
        }

        rule.add_constraint(c);
        Ok(())
    }

    fn parse_zone_connection(
        &mut self,
        rule: &mut DrcRule,
        mut c: DrcConstraint,
        reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let mut token = self.next_tok()?;
        if token == Token::String {
            token = self.cur_str_as_token();
        }

        match token {
            Token::Keyword(DrcKeyword::Solid) => c.zone_connection = ZoneConnection::Full,
            Token::Keyword(DrcKeyword::ThermalReliefs) => {
                c.zone_connection = ZoneConnection::Thermal
            }
            Token::Keyword(DrcKeyword::None) => c.zone_connection = ZoneConnection::None,
            Token::Eof => {
                self.report_error(reporter, "Missing ')'.", 0)?;
                return Ok(());
            }
            _ => {
                self.expected(reporter, "solid, thermal_reliefs or none.")?;
                return Ok(());
            }
        }

        if self.next_tok()? != Token::Right {
            self.report_error(reporter, "Missing ')'.", 0)?;
        }

        rule.add_constraint(c);
        Ok(())
    }

    fn parse_min_spokes(
        &mut self,
        rule: &mut DrcRule,
        mut c: DrcConstraint,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let token = self.next_tok()?;

        if token == Token::Number {
            let value = self.lexer.curr_text().parse::<i64>().unwrap_or(0) as i32;
            c.value.set_min(value);
            if self.next_tok()? != Token::Right {
                self.report_error(reporter.as_deref_mut(), "Missing ')'.", 0)?;
            }
        } else {
            self.expected(reporter, "number")?;
        }

        rule.add_constraint(c);
        Ok(())
    }

    fn parse_assertion(
        &mut self,
        rule: &mut DrcRule,
        mut c: DrcConstraint,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<(), DrcParseError> {
        let token = self.next_tok()?;

        if token == Token::Right {
            self.report_error(reporter.as_deref_mut(), "Missing assertion expression.", 0)?;
        }

        if token.is_symbol() {
            let mut cond = DrcRuleCondition::new(self.cur_text());
            let _ = cond.compile();
            c.test = Some(cond);

            if self.next_tok()? != Token::Right {
                self.report_error(reporter, "Missing ')'.", 0)?;
            }
        } else {
            self.expected(reporter, "quoted expression")?;
        }

        rule.add_constraint(c);
        Ok(())
    }

    /// `parseLayer()`.
    fn parse_layer(
        &mut self,
        source: &mut String,
        mut reporter: Option<&mut Reporter>,
    ) -> Result<Lset, DrcParseError> {
        let token = self.next_tok()?;

        let result = if token == Token::Right {
            self.report_error(reporter, "Missing layer name or type.", 0)?;
            return Ok(Lset::all_cu());
        } else if token == Token::Keyword(DrcKeyword::Outer) {
            *source = "outer".to_string();
            Lset::external_cu_mask()
        } else if token == Token::Keyword(DrcKeyword::Inner) {
            *source = "inner".to_string();
            Lset::internal_cu_mask()
        } else {
            let layer_name = self.cur_text();
            let mut ret = Lset::new();

            // Match canonical and user names (wildcards via Matches()).
            for layer in kicad_pcb::layer_ids::PcbLayerId::ALL {
                let name = Lset::name(layer);
                if kicad_eval::string_utils::wild_compare_string(&layer_name, &name, false) {
                    *source = layer_name.clone();
                    ret.set(layer);
                }
            }

            if ret.count() == 0 {
                if !self.check_unresolved_text_variable(reporter.as_deref_mut())? {
                    self.report_error(
                        reporter.as_deref_mut(),
                        &format!("Unrecognized layer '{layer_name}'."),
                        0,
                    )?;
                }
                ret.set(kicad_pcb::layer_ids::PcbLayerId::Rescue);
            }

            ret
        };

        if self.next_tok()? != Token::Right {
            self.report_error(reporter, "Missing ')'.", 0)?;
        }

        Ok(result)
    }

    fn parse_severity(&mut self, reporter: Option<&mut Reporter>) -> Result<Severity, DrcParseError> {
        let token = self.next_tok()?;
        let mut rep = reporter;

        if token == Token::Right || token == Token::Eof {
            self.report_error(rep, "Missing severity name.", 0)?;
            return Ok(Severity::Undefined);
        }

        let sev = match token {
            Token::Keyword(DrcKeyword::Ignore) => Severity::Ignore,
            Token::Keyword(DrcKeyword::Warning) => Severity::Warning,
            Token::Keyword(DrcKeyword::Error) => Severity::Error,
            Token::Keyword(DrcKeyword::Exclusion) => Severity::Exclusion,
            _ => {
                self.expected(rep.as_deref_mut(), "ignore, warning, error, or exclusion")?;
                Severity::Undefined
            }
        };

        if self.next_tok()? != Token::Right {
            self.report_error(rep, "Missing ')'.", 0)?;
        }

        Ok(sev)
    }
}

/// Map a keyword to its constraint type (`parseConstraint`'s switch).
fn constraint_type_for_keyword(kw: DrcKeyword) -> Option<DrcConstraintType> {
    use DrcConstraintType as T;
    Some(match kw {
        DrcKeyword::Assertion => T::Assertion,
        DrcKeyword::Clearance => T::Clearance,
        DrcKeyword::Creepage => T::Creepage,
        DrcKeyword::HoleClearance => T::HoleClearance,
        DrcKeyword::EdgeClearance => T::EdgeClearance,
        DrcKeyword::HoleSize => T::HoleSize,
        DrcKeyword::HoleToHole => T::HoleToHole,
        DrcKeyword::CourtyardClearance => T::CourtyardClearance,
        DrcKeyword::SilkClearance => T::SilkClearance,
        DrcKeyword::TextHeight => T::TextHeight,
        DrcKeyword::TextThickness => T::TextThickness,
        DrcKeyword::TrackWidth => T::TrackWidth,
        DrcKeyword::TrackAngle => T::TrackAngle,
        DrcKeyword::TrackSegmentLength => T::TrackSegmentLength,
        DrcKeyword::ConnectionWidth => T::ConnectionWidth,
        DrcKeyword::AnnularWidth => T::AnnularWidth,
        DrcKeyword::ViaDiameter => T::ViaDiameter,
        DrcKeyword::ViaDangling => T::ViaDangling,
        DrcKeyword::ZoneConnection => T::ZoneConnection,
        DrcKeyword::ThermalReliefGap => T::ThermalReliefGap,
        DrcKeyword::ThermalSpokeWidth => T::ThermalSpokeWidth,
        DrcKeyword::MinResolvedSpokes => T::MinResolvedSpokes,
        DrcKeyword::SolderMaskExpansion => T::SolderMaskExpansion,
        DrcKeyword::SolderMaskSliver => T::SolderMaskSliver,
        DrcKeyword::SolderPasteAbsMargin => T::SolderPasteAbsMargin,
        DrcKeyword::SolderPasteRelMargin => T::SolderPasteRelMargin,
        DrcKeyword::Disallow => T::Disallow,
        DrcKeyword::Length => T::Length,
        DrcKeyword::NetChainLength => T::NetChainLength,
        DrcKeyword::StubLength => T::NetChainStubLength,
        DrcKeyword::ReturnPath => T::NetChainReturnPath,
        DrcKeyword::Skew => T::Skew,
        DrcKeyword::ViaCount => T::ViaCount,
        DrcKeyword::DiffPairGap => T::DiffPairGap,
        DrcKeyword::DiffPairUncoupled => T::MaxUncoupled,
        DrcKeyword::PhysicalClearance => T::PhysicalClearance,
        DrcKeyword::PhysicalHoleClearance => T::PhysicalHoleClearance,
        DrcKeyword::BridgedMask => T::BridgedMask,
        _ => return None,
    })
}

/// `EDA_DATA_TYPE`-ish discriminant relevant to mixed-units checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitsType {
    Unitless,
    Distance,
    Angle,
    Time,
}

fn units_type_from_units(units: EdaUnits) -> UnitsType {
    match units {
        EdaUnits::Fs | EdaUnits::Ps | EdaUnits::PsPerInch | EdaUnits::PsPerCm | EdaUnits::PsPerMm => {
            UnitsType::Time
        }
        EdaUnits::Degrees => UnitsType::Angle,
        EdaUnits::Unscaled | EdaUnits::Percent => UnitsType::Unitless,
        _ => UnitsType::Distance,
    }
}

/// `parseValueWithUnits()`: evaluate `expr` through the PCB expression
/// evaluator and return `(result_iu, units)`. Mirrors `PCBEXPR_EVALUATOR`.
fn parse_value_with_units(expr: &str, unitless: bool) -> (i32, EdaUnits) {
    let mut compiler: Compiler = if unitless {
        Compiler::with_unit_resolver(Box::new(PcbUnitlessResolver))
    } else {
        Compiler::with_unit_resolver(Box::new(PcbUnitResolver))
    };

    let mut ucode = Ucode::new();
    let mut preflight = Context::new();
    let resolver = kicad_eval::libeval_compiler::NullResolver;

    if !compiler.compile(expr, &mut ucode, &mut preflight, &resolver) {
        return (0, EdaUnits::Unscaled);
    }

    let mut eval_ctx = Context::new();
    let result = ucode.run(&mut eval_ctx);

    if result.get_type() == VarType::Numeric {
        let _scale: &EdaIuScale = &PCB_IU_SCALE;
        (ki_round(result.as_double()), result.units())
    } else {
        (0, EdaUnits::Unscaled)
    }
}

/// `KiROUND` — round-half-away-from-zero to i32.
fn ki_round(v: f64) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i64 as i32
    } else {
        (v - 0.5) as i64 as i32
    }
}

impl DrcKeyword {
    /// Public re-export of the keyword lookup for the parser's
    /// `GetCurStrAsToken` helper.
    pub fn from_token_pub(tok: &str) -> Option<Self> {
        <DrcKeyword as kicad_sexpr::dsnlexer::Keyword>::from_token(tok)
    }
}
