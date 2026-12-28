//! Grammar validation for bash `[[ ... ]]` conditional expressions.
//!
//! Validates the tokenized words of a `Kind::Cond` against bash's conditional
//! expression grammar (`parse.y`) using an iterative state machine (O(1) stack
//! space, so deeply nested parentheses cannot overflow the stack).

use super::R;
use crate::bash_parser::shell_ast::{Part, Unparsed, Word};

/// Single-letter unary conditional operators accepted by bash inside `[[ ]]`.
const COND_UNARY: &str = "abcdefghknoprstuvwxzGLNORS";

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    ExpectTerm,
    ExpectConnective,
}

struct CondCtx<'a> {
    words: &'a [Word],
    nl_before: &'a [Option<usize>],
    src: &'a [char],
    base: usize,
    close_line: usize,
}

fn err(line: usize, reason: impl Into<String>) -> Unparsed {
    Unparsed {
        line,
        reason: reason.into(),
        is_limit: false,
    }
}

/// Unquoted `-<c>` where `<c>` is one of bash's conditional unary operators.
/// Checking `w.text` ensures quoted or escaped forms (`"-z"`, `\-z`) are plain words.
fn is_unary_op(w: &Word) -> bool {
    let bytes = w.text.as_bytes();
    bytes.len() == 2 && bytes[0] == b'-' && COND_UNARY.as_bytes().contains(&bytes[1])
}

/// Unquoted metacharacter tokens emitted by `cond_operator()` that cannot act
/// as plain operands.
fn is_cond_meta(w: &Word) -> bool {
    matches!(
        w.text.as_str(),
        "(" | ")" | "<" | ">" | "&&" | "||" | "&" | "|"
    )
}

fn is_pattern_op(w: &Word) -> bool {
    matches!(w.text.as_str(), "=" | "==" | "!=")
}

fn is_plain_binary_op(w: &Word) -> bool {
    matches!(
        w.text.as_str(),
        "<" | ">" | "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" | "-nt" | "-ot" | "-ef"
    )
}

fn is_regex_atom(w: &Word) -> bool {
    matches!(w.text.as_str(), "|" | "||") || !is_cond_meta(w)
}

/// Whether `w` ends with an unquoted, unescaped extglob prefix (`@`, `?`, `*`, `+`, `!`),
/// including special parameters `$@`, `$?`, `$*`, `$!` which bash's lexer treats as
/// extglob openers when immediately followed by `(`.
fn ends_with_unescaped_extglob_prefix(w: &Word) -> bool {
    let last_unquoted = matches!(w.parts.last(), Some(Part::Lit { .. } | Part::Param { .. }));
    if !last_unquoted {
        return false;
    }
    let bytes = w.text.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    if !matches!(last, b'@' | b'?' | b'*' | b'+' | b'!') {
        return false;
    }
    let backslashes = bytes[..bytes.len() - 1]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count();
    backslashes.is_multiple_of(2)
}

impl<'a> CondCtx<'a> {
    /// Reject an unescaped newline immediately before token index `i`.
    fn reject_nl(&self, i: usize, after: Option<&str>) -> R<()> {
        if let Some(nl_line) = self.nl_before.get(i).copied().flatten() {
            let msg = match after {
                Some(op) => format!("unexpected newline after `{op}` in conditional expression"),
                None => "unexpected newline in conditional expression".to_string(),
            };
            return Err(err(nl_line, msg));
        }
        Ok(())
    }

    /// Whether `prev` and `next` are adjacent in the source (touching, or separated
    /// only by `\\\n` line continuations).
    fn are_adjacent(&self, prev: &Word, next: &Word) -> bool {
        let start = prev.span.end.saturating_sub(self.base);
        let end = next.span.start.saturating_sub(self.base);
        if start > end || end > self.src.len() {
            return false;
        }
        let gap = &self.src[start..end];
        gap.len().is_multiple_of(2) && gap.chunks_exact(2).all(|p| p == ['\\', '\n'])
    }

    /// Consume a balanced `(...)` group starting at `self.words[*i]` (`"("`).
    fn consume_balanced_parens(&self, i: &mut usize) -> R<()> {
        let mut depth: usize = 1;
        *i += 1;
        while depth > 0 {
            let Some(w) = self.words.get(*i) else {
                return Err(err(
                    self.close_line,
                    "unclosed `(` in conditional expression",
                ));
            };
            if w.text == "(" {
                depth += 1;
            } else if w.text == ")" {
                depth -= 1;
            }
            *i += 1;
        }
        Ok(())
    }

    /// Consume touching extglob / suffix tokens of a `=`, `==`, or `!=` RHS.
    fn consume_pattern_tail(&self, i: &mut usize) -> R<()> {
        while let Some(next) = self.words.get(*i) {
            let prev = &self.words[*i - 1];
            if !self.are_adjacent(prev, next) {
                break;
            }
            if next.text == "(" && ends_with_unescaped_extglob_prefix(prev) {
                self.consume_balanced_parens(i)?;
            } else if prev.text == ")" && !is_cond_meta(next) {
                *i += 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Consume the right-hand operand of `=`, `==`, or `!=` (allowing extglob `@(...)`).
    fn consume_pattern_rhs(&self, i: &mut usize, op: &str) -> R<()> {
        self.reject_nl(*i, Some(op))?;
        match self.words.get(*i) {
            None => {
                return Err(err(
                    self.close_line,
                    format!("missing right operand for `{op}` in conditional expression"),
                ));
            }
            Some(w) if is_cond_meta(w) => {
                return Err(err(
                    w.line,
                    format!(
                        "unexpected `{}` after `{op}` in conditional expression",
                        w.text
                    ),
                ));
            }
            Some(_) => *i += 1,
        }
        self.consume_pattern_tail(i)
    }

    /// Consume touching continuation tokens of a `=~` regex at paren depth 0.
    fn consume_regex_tail(&self, i: &mut usize) -> R<()> {
        while let Some(next) = self.words.get(*i) {
            if !self.are_adjacent(&self.words[*i - 1], next) {
                break;
            }
            if next.text == "(" {
                self.consume_balanced_parens(i)?;
            } else if is_regex_atom(next) {
                *i += 1;
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Consume the right-hand operand of `=~` (unquoted regex with balanced `(...)` and `|`).
    fn consume_regex_rhs(&self, i: &mut usize) -> R<()> {
        self.reject_nl(*i, Some("=~"))?;
        let Some(w) = self.words.get(*i) else {
            return Err(err(
                self.close_line,
                "missing right operand for `=~` in conditional expression",
            ));
        };
        // In bash PST_REGEXP mode, `&&` and `)` terminate the regex as empty ""
        // without consuming `&&` or `)`, leaving them for the outer grammar.
        if matches!(w.text.as_str(), "&&" | ")") {
            return Ok(());
        }
        if w.text == "(" {
            self.consume_balanced_parens(i)?;
        } else if is_regex_atom(w) {
            *i += 1;
        } else {
            return Err(err(
                w.line,
                format!(
                    "unexpected `{}` after `=~` in conditional expression",
                    w.text
                ),
            ));
        }
        self.consume_regex_tail(i)
    }

    /// Consume a single plain operand for unary or non-pattern binary operators.
    fn consume_plain_operand(&self, i: &mut usize, op: &str) -> R<()> {
        self.reject_nl(*i, Some(op))?;
        match self.words.get(*i) {
            None => Err(err(
                self.close_line,
                format!("missing operand for `{op}` in conditional expression"),
            )),
            Some(w) if is_cond_meta(w) => Err(err(
                w.line,
                format!(
                    "unexpected `{}` after `{op}` in conditional expression",
                    w.text
                ),
            )),
            Some(_) => {
                *i += 1;
                Ok(())
            }
        }
    }

    /// Consume an optional binary operator and its right-hand side after a left operand.
    fn consume_optional_binary_rhs(&self, i: &mut usize) -> R<()> {
        // In GNU bash parse_cond_term, peeking after a bare word does not skip newlines.
        self.reject_nl(*i, None)?;
        let Some(op) = self.words.get(*i) else {
            return Ok(());
        };
        if op.text == "=~" {
            *i += 1;
            return self.consume_regex_rhs(i);
        }
        if is_pattern_op(op) {
            let op_text = op.text.as_str();
            *i += 1;
            return self.consume_pattern_rhs(i, op_text);
        }
        if is_plain_binary_op(op) {
            let op_text = op.text.as_str();
            *i += 1;
            return self.consume_plain_operand(i, op_text);
        }
        Ok(())
    }

    /// Process one step while expecting a conditional term (`!`, `(`, unary, or operand).
    fn step_expect_term(&self, i: &mut usize, paren_depth: &mut usize) -> R<State> {
        let Some(w) = self.words.get(*i) else {
            let msg = if self.words.is_empty() {
                "empty conditional expression `[[ ]]`"
            } else {
                "missing conditional expression before `]]`"
            };
            return Err(err(self.close_line, msg));
        };
        if w.text == "!" {
            *i += 1;
            return Ok(State::ExpectTerm);
        }
        if w.text == "(" {
            *paren_depth += 1;
            *i += 1;
            return Ok(State::ExpectTerm);
        }
        if is_unary_op(w) {
            let op = w.text.as_str();
            *i += 1;
            self.consume_plain_operand(i, op)?;
            return Ok(State::ExpectConnective);
        }
        if is_cond_meta(w) {
            return Err(err(
                w.line,
                format!("unexpected `{}` in conditional expression", w.text),
            ));
        }
        *i += 1;
        self.consume_optional_binary_rhs(i)?;
        Ok(State::ExpectConnective)
    }

    /// Process one step after a completed term (`)`, `&&`, `||`, or end of condition).
    fn step_expect_connective(&self, i: &mut usize, paren_depth: &mut usize) -> R<Option<State>> {
        let Some(w) = self.words.get(*i) else {
            if *paren_depth > 0 {
                return Err(err(
                    self.close_line,
                    "unclosed `(` in conditional expression",
                ));
            }
            return Ok(None);
        };
        if w.text == ")" {
            if *paren_depth == 0 {
                return Err(err(w.line, "unexpected `)` in conditional expression"));
            }
            *paren_depth -= 1;
            *i += 1;
            return Ok(Some(State::ExpectConnective));
        }
        if w.text == "&&" || w.text == "||" {
            *i += 1;
            return Ok(Some(State::ExpectTerm));
        }
        Err(err(
            w.line,
            format!("unexpected `{}` in conditional expression", w.text),
        ))
    }
}

/// Validate that `words` form a syntactically valid bash `[[ ... ]]` condition.
pub(super) fn validate_cond(
    words: &[Word],
    nl_before: &[Option<usize>],
    src: &[char],
    base: usize,
    close_line: usize,
) -> R<()> {
    let ctx = CondCtx {
        words,
        nl_before,
        src,
        base,
        close_line,
    };
    let mut state = State::ExpectTerm;
    let mut paren_depth: usize = 0;
    let mut i: usize = 0;

    loop {
        match state {
            State::ExpectTerm => {
                state = ctx.step_expect_term(&mut i, &mut paren_depth)?;
            }
            State::ExpectConnective => {
                match ctx.step_expect_connective(&mut i, &mut paren_depth)? {
                    Some(next) => state = next,
                    None => return Ok(()),
                }
            }
        }
    }
}
