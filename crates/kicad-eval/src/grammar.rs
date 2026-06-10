//! Port of `common/libeval_compiler/grammar.lemon`.
//!
//! The C++ uses a lemon-generated LALR parser; this is a hand-written Pratt
//! (precedence climbing) parser that reproduces the lemon grammar's
//! precedence/associativity table and produces the same AST shapes
//! (`TREE_NODE` with `leaf[0]`/`leaf[1]`).
//!
//! Lemon precedence table (later directives bind tighter):
//!
//! ```text
//! %nonassoc G_IDENTIFIER G_ASSIGN G_SEMCOL.
//! %left G_COMMA.
//! %left G_BOOL_AND.
//! %left G_BOOL_OR.
//! %left G_BOOL_XOR.
//! %nonassoc G_LESS_THAN ... G_EQUAL G_NOT_EQUAL.
//! %right G_BOOL_NOT.
//! %left G_PLUS G_MINUS.
//! %left G_DIVIDE G_MULT.
//! %nonassoc G_STRUCT_REF.
//! %nonassoc G_UNIT.
//! ```
//!
//! NOTE(kicad parity): this table makes `||` bind *tighter* than `&&`
//! (`a && b || c` parses as `a && (b || c)`), and makes `!` bind *looser*
//! than `+ - * /` but tighter than comparisons (`!a + b` is `!(a + b)`,
//! `!a == b` is `(!a) == b`). Both oddities are ported as-is.
//! `%nonassoc` operators (comparisons, `.`) produce a syntax error when
//! chained (`a < b < c`, `A.B.C`), matching the lemon `ERROR` actions.

use crate::libeval_compiler::{
    CompilationStage, ErrorStatus, LexedToken, Lexer, TR_ARG_LIST, TR_IDENTIFIER, TR_NULL,
    TR_NUMBER, TR_OP_ADD, TR_OP_BOOL_AND, TR_OP_BOOL_NOT, TR_OP_BOOL_OR, TR_OP_DIV, TR_OP_EQUAL,
    TR_OP_FUNC_CALL, TR_OP_GREATER, TR_OP_GREATER_EQUAL, TR_OP_LESS, TR_OP_LESS_EQUAL, TR_OP_MUL,
    TR_OP_NOT_EQUAL, TR_OP_SUB, TR_STRING, TR_STRUCT_REF, TR_UNIT,
};

/// Token kinds, mirroring the `G_*` terminals of grammar.lemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// `G_ENDS` (end of input)
    Ends,
    /// `G_VALUE` (a number literal; the text is carried separately)
    Value,
    /// `G_UNIT` (a unit suffix; the resolver index is carried separately)
    Unit,
    /// `G_STRING`
    String,
    /// `G_IDENTIFIER`
    Identifier,
    /// `G_EQUAL` (`==`)
    Equal,
    /// `G_NOT_EQUAL` (`!=`)
    NotEqual,
    /// `G_LESS_EQUAL_THAN` (`<=`)
    LessEqual,
    /// `G_GREATER_EQUAL_THAN` (`>=`)
    GreaterEqual,
    /// `G_BOOL_AND` (`&&`)
    BoolAnd,
    /// `G_BOOL_OR` (`||`)
    BoolOr,
    /// `G_PLUS` (`+`)
    Plus,
    /// `G_BOOL_NOT` (`!`)
    BoolNot,
    /// `G_MINUS` (`-`)
    Minus,
    /// `G_MULT` (`*`)
    Mult,
    /// `G_DIVIDE` (`/`)
    Divide,
    /// `G_LESS_THAN` (`<`)
    Less,
    /// `G_GREATER_THAN` (`>`)
    Greater,
    /// `G_PARENL` (`(`)
    ParenL,
    /// `G_PARENR` (`)`)
    ParenR,
    /// `G_SEMCOL` (`;`) — lexed but used by no grammar rule, so always a
    /// syntax error, as in the C++.
    Semicolon,
    /// `G_STRUCT_REF` (`.`)
    StructRef,
    /// `G_COMMA` (`,`)
    Comma,
}

/// Port of `TREE_NODE` (include/libeval_compiler/libeval_compiler.h).
///
/// `op` carries the same numeric codes as the C++ (`TR_*` constants in
/// [`crate::libeval_compiler`]).
#[derive(Debug, Clone)]
pub struct TreeNode {
    pub op: i32,
    /// `value.str`
    pub value_str: Option<String>,
    /// `value.idx` (unit index for `TR_UNIT` nodes)
    pub value_idx: i32,
    pub leaf: [Option<Box<TreeNode>>; 2],
    pub src_pos: i32,
}

impl TreeNode {
    fn new(op: i32, src_pos: i32) -> Self {
        TreeNode { op, value_str: None, value_idx: -1, leaf: [None, None], src_pos }
    }
}

/// Equivalent of `formatNode()` — the node's string value or "".
pub fn format_node(node: &TreeNode) -> String {
    node.value_str.clone().unwrap_or_default()
}

/// Maximum expression nesting depth.
///
/// NOTE(kicad parity): lemon uses a fixed 100-entry parser stack; rather than
/// reproducing its overflow behaviour we bound recursion and report a syntax
/// error so that pathological untrusted input cannot overflow the call stack.
const MAX_DEPTH: u32 = 256;

/// Binding powers, 10 * lemon precedence level.
const BP_COMMA: u8 = 20;
const BP_BOOL_AND: u8 = 30;
const BP_BOOL_OR: u8 = 40;
const BP_COMPARE: u8 = 60;
const BP_BOOL_NOT: u8 = 70;
const BP_ADD_SUB: u8 = 80;
const BP_MUL_DIV: u8 = 90;
const BP_STRUCT_REF: u8 = 100;

/// (tree op, left binding power, is `%nonassoc`)
fn binary_info(kind: TokenKind) -> Option<(i32, u8, bool)> {
    match kind {
        TokenKind::Comma => Some((TR_ARG_LIST, BP_COMMA, false)),
        TokenKind::BoolAnd => Some((TR_OP_BOOL_AND, BP_BOOL_AND, false)),
        TokenKind::BoolOr => Some((TR_OP_BOOL_OR, BP_BOOL_OR, false)),
        TokenKind::Less => Some((TR_OP_LESS, BP_COMPARE, true)),
        TokenKind::Greater => Some((TR_OP_GREATER, BP_COMPARE, true)),
        TokenKind::LessEqual => Some((TR_OP_LESS_EQUAL, BP_COMPARE, true)),
        TokenKind::GreaterEqual => Some((TR_OP_GREATER_EQUAL, BP_COMPARE, true)),
        TokenKind::Equal => Some((TR_OP_EQUAL, BP_COMPARE, true)),
        TokenKind::NotEqual => Some((TR_OP_NOT_EQUAL, BP_COMPARE, true)),
        TokenKind::Plus => Some((TR_OP_ADD, BP_ADD_SUB, false)),
        TokenKind::Minus => Some((TR_OP_SUB, BP_ADD_SUB, false)),
        TokenKind::Mult => Some((TR_OP_MUL, BP_MUL_DIV, false)),
        TokenKind::Divide => Some((TR_OP_DIV, BP_MUL_DIV, false)),
        TokenKind::StructRef => Some((TR_STRUCT_REF, BP_STRUCT_REF, true)),
        _ => None,
    }
}

struct Parser<'a> {
    lexer: &'a mut Lexer,
    la: LexedToken,
}

/// Parse a whole input. `Ok(None)` means the input contained no expression
/// (empty/whitespace only), which the compiler turns into a constant `1.0`
/// ("empty expression returns true").
pub(crate) fn parse(lexer: &mut Lexer) -> Result<Option<Box<TreeNode>>, ErrorStatus> {
    let first = lexer.next_token()?;

    if first.kind == TokenKind::Ends {
        return Ok(None);
    }

    let mut parser = Parser { lexer, la: first };
    let tree = parser.parse_expr(0, 0)?;

    // `stmt ::= nt G_ENDS`
    if parser.la.kind != TokenKind::Ends {
        return Err(parser.syntax_error());
    }

    Ok(Some(tree))
}

impl Parser<'_> {
    /// The `%syntax_error` handler: `pEval->parseError( "Syntax error" )`,
    /// positioned at the offending token (`m_sourcePos`).
    fn syntax_error(&self) -> ErrorStatus {
        ErrorStatus {
            stage: CompilationStage::Parse,
            message: "Syntax error".to_string(),
            src_pos: self.la.start as i32,
        }
    }

    /// Consume the lookahead and fetch the next token.
    fn advance(&mut self) -> Result<LexedToken, ErrorStatus> {
        let next = self.lexer.next_token()?;
        Ok(std::mem::replace(&mut self.la, next))
    }

    /// Node source positions: the C++ lemon parser creates nodes during
    /// reductions, which happen once the *next* token has been read, so
    /// `TREE_NODE::srcPos` is the start position of the lookahead token
    /// (i.e. just past the end of the construct). We reproduce that.
    fn here(&self) -> i32 {
        self.la.start as i32
    }

    fn parse_expr(&mut self, min_bp: u8, depth: u32) -> Result<Box<TreeNode>, ErrorStatus> {
        if depth > MAX_DEPTH {
            return Err(self.syntax_error());
        }

        let mut lhs = self.parse_prefix(depth)?;

        // For `%nonassoc` levels, lemon's tie-break on equal precedence is an
        // ERROR action: chaining two operators of the same nonassoc level is
        // a syntax error.
        let mut last_lbp: Option<u8> = None;

        while let Some((op, lbp, nonassoc)) = binary_info(self.la.kind) {
            if lbp < min_bp {
                break;
            }

            if nonassoc && last_lbp == Some(lbp) {
                return Err(self.syntax_error());
            }

            self.advance()?;

            // All binary levels reduce on tie (left assoc), hence lbp + 1.
            let rhs = self.parse_expr(lbp + 1, depth + 1)?;

            let mut node = TreeNode::new(op, self.here());
            node.leaf[0] = Some(lhs);
            node.leaf[1] = Some(rhs);
            lhs = Box::new(node);

            last_lbp = Some(lbp);
        }

        Ok(lhs)
    }

    fn parse_prefix(&mut self, depth: u32) -> Result<Box<TreeNode>, ErrorStatus> {
        if depth > MAX_DEPTH {
            return Err(self.syntax_error());
        }

        match self.la.kind {
            TokenKind::Value => {
                // nt ::= G_VALUE.  /  nt ::= G_VALUE G_UNIT.
                let tok = self.advance()?;
                let mut unit_leaf = None;

                if self.la.kind == TokenKind::Unit {
                    let unit = self.advance()?;
                    let mut unode = TreeNode::new(TR_UNIT, self.here());
                    unode.value_idx = unit.idx;
                    unit_leaf = Some(Box::new(unode));
                }

                let mut node = TreeNode::new(TR_NUMBER, self.here());
                node.value_str = tok.text;
                node.leaf[0] = unit_leaf;
                Ok(Box::new(node))
            }

            TokenKind::String => {
                // nt ::= G_STRING.
                let tok = self.advance()?;
                let mut node = TreeNode::new(TR_STRING, self.here());
                node.value_str = tok.text;
                Ok(Box::new(node))
            }

            TokenKind::Identifier => {
                let tok = self.advance()?;

                if self.la.kind == TokenKind::ParenL {
                    // nt ::= G_IDENTIFIER G_PARENL [nt] G_PARENR.
                    self.advance()?;

                    let args: Box<TreeNode> = if self.la.kind == TokenKind::ParenR {
                        self.advance()?;
                        Box::new(TreeNode::new(TR_NULL, self.here()))
                    } else {
                        let args = self.parse_expr(0, depth + 1)?;

                        if self.la.kind != TokenKind::ParenR {
                            return Err(self.syntax_error());
                        }

                        self.advance()?;
                        args
                    };

                    let mut name = TreeNode::new(TR_IDENTIFIER, self.here());
                    name.value_str = tok.text;

                    let mut node = TreeNode::new(TR_OP_FUNC_CALL, self.here());
                    node.leaf[0] = Some(Box::new(name));
                    node.leaf[1] = Some(args);
                    Ok(Box::new(node))
                } else {
                    // nt ::= G_IDENTIFIER.
                    let mut node = TreeNode::new(TR_IDENTIFIER, self.here());
                    node.value_str = tok.text;
                    Ok(Box::new(node))
                }
            }

            TokenKind::ParenL => {
                // nt ::= G_PARENL nt G_PARENR.  (the C++ action copies the
                // inner node; returning it directly is equivalent)
                self.advance()?;
                let inner = self.parse_expr(0, depth + 1)?;

                if self.la.kind != TokenKind::ParenR {
                    return Err(self.syntax_error());
                }

                self.advance()?;
                Ok(inner)
            }

            TokenKind::BoolNot => {
                // nt ::= G_BOOL_NOT nt.   (%right, level 7: binds looser than
                // arithmetic, tighter than comparisons)
                self.advance()?;
                let operand = self.parse_expr(BP_BOOL_NOT, depth + 1)?;
                let mut node = TreeNode::new(TR_OP_BOOL_NOT, self.here());
                node.leaf[0] = Some(operand);
                Ok(Box::new(node))
            }

            TokenKind::Minus => {
                // nt ::= G_MINUS nt.  Produces SUB( NUMBER(<empty>), nt );
                // the empty NUMBER compiles to 0.0. The rule has the +/- level
                // (left assoc), so the operand absorbs `* / .` but not `+ -`.
                self.advance()?;
                let operand = self.parse_expr(BP_ADD_SUB + 1, depth + 1)?;

                let zero = TreeNode::new(TR_NUMBER, self.here());
                let mut node = TreeNode::new(TR_OP_SUB, self.here());
                node.leaf[0] = Some(Box::new(zero));
                node.leaf[1] = Some(operand);
                Ok(Box::new(node))
            }

            TokenKind::Plus => {
                // nt ::= G_PLUS nt.  Unary plus is the identity (the C++
                // action copies the operand node).
                self.advance()?;
                self.parse_expr(BP_ADD_SUB + 1, depth + 1)
            }

            _ => Err(self.syntax_error()),
        }
    }
}
