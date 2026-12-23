// Test expression and arithmetic purification for Bash scripts
//
// Handles: TestExpr (comparisons, file tests, logical ops) and ArithExpr

use super::{PurificationError, PurificationResult, Purifier};
use crate::bash_parser::ast::*;
use crate::bash_parser::codegen_test_expr::condition;
use crate::bash_parser::parser_expr::is_extended_glob;

impl Purifier {
    pub(super) fn purify_test_expr(&mut self, test: &TestExpr) -> PurificationResult<TestExpr> {
        if let Some(reason) = unsupported_in_posix(test) {
            return Err(PurificationError::UnsupportedInPosix(reason));
        }
        match test {
            TestExpr::StringLt(a, b) => Ok(TestExpr::StringLt(
                self.purify_expression(a)?,
                self.purify_expression(b)?,
            )),
            TestExpr::StringGt(a, b) => Ok(TestExpr::StringGt(
                self.purify_expression(a)?,
                self.purify_expression(b)?,
            )),
            TestExpr::PatternEq(word, pattern) => Ok(TestExpr::PatternEq(
                self.purify_expression(word)?,
                pattern.clone(),
            )),
            TestExpr::PatternNe(word, pattern) => Ok(TestExpr::PatternNe(
                self.purify_expression(word)?,
                pattern.clone(),
            )),
            TestExpr::RegexMatch(word, regex) => Ok(TestExpr::RegexMatch(
                self.purify_expression(word)?,
                regex.clone(),
            )),
            TestExpr::UnaryOp(op, operand) => {
                Ok(TestExpr::UnaryOp(*op, self.purify_expression(operand)?))
            }

            TestExpr::StringEq(a, b)
            | TestExpr::StringNe(a, b)
            | TestExpr::IntEq(a, b)
            | TestExpr::IntNe(a, b)
            | TestExpr::IntLt(a, b)
            | TestExpr::IntLe(a, b)
            | TestExpr::IntGt(a, b)
            | TestExpr::IntGe(a, b) => {
                let purified_a = self.purify_expression(a)?;
                let purified_b = self.purify_expression(b)?;

                Ok(match test {
                    TestExpr::StringEq(_, _) => TestExpr::StringEq(purified_a, purified_b),
                    TestExpr::StringNe(_, _) => TestExpr::StringNe(purified_a, purified_b),
                    TestExpr::IntEq(_, _) => TestExpr::IntEq(purified_a, purified_b),
                    TestExpr::IntNe(_, _) => TestExpr::IntNe(purified_a, purified_b),
                    TestExpr::IntLt(_, _) => TestExpr::IntLt(purified_a, purified_b),
                    TestExpr::IntLe(_, _) => TestExpr::IntLe(purified_a, purified_b),
                    TestExpr::IntGt(_, _) => TestExpr::IntGt(purified_a, purified_b),
                    TestExpr::IntGe(_, _) => TestExpr::IntGe(purified_a, purified_b),
                    _ => unreachable!(),
                })
            }

            TestExpr::FileExists(p)
            | TestExpr::FileReadable(p)
            | TestExpr::FileWritable(p)
            | TestExpr::FileExecutable(p)
            | TestExpr::FileDirectory(p) => {
                let purified_p = self.purify_expression(p)?;

                Ok(match test {
                    TestExpr::FileExists(_) => TestExpr::FileExists(purified_p),
                    TestExpr::FileReadable(_) => TestExpr::FileReadable(purified_p),
                    TestExpr::FileWritable(_) => TestExpr::FileWritable(purified_p),
                    TestExpr::FileExecutable(_) => TestExpr::FileExecutable(purified_p),
                    TestExpr::FileDirectory(_) => TestExpr::FileDirectory(purified_p),
                    _ => unreachable!(),
                })
            }

            TestExpr::StringEmpty(s) | TestExpr::StringNonEmpty(s) => {
                let purified_s = self.purify_expression(s)?;

                Ok(match test {
                    TestExpr::StringEmpty(_) => TestExpr::StringEmpty(purified_s),
                    TestExpr::StringNonEmpty(_) => TestExpr::StringNonEmpty(purified_s),
                    _ => unreachable!(),
                })
            }

            TestExpr::And(a, b) | TestExpr::Or(a, b) => {
                let purified_a = self.purify_test_expr(a)?;
                let purified_b = self.purify_test_expr(b)?;

                Ok(match test {
                    TestExpr::And(_, _) => {
                        TestExpr::And(Box::new(purified_a), Box::new(purified_b))
                    }
                    TestExpr::Or(_, _) => TestExpr::Or(Box::new(purified_a), Box::new(purified_b)),
                    _ => unreachable!(),
                })
            }

            TestExpr::Not(t) => {
                let purified_t = self.purify_test_expr(t)?;
                Ok(TestExpr::Not(Box::new(purified_t)))
            }
        }
    }

    pub(super) fn purify_arithmetic(&mut self, arith: &ArithExpr) -> PurificationResult<ArithExpr> {
        match arith {
            ArithExpr::Variable(name) => {
                if self.non_deterministic_vars.contains(name)
                    && self.options.remove_non_deterministic
                {
                    self.report.determinism_fixes.push(format!(
                        "Removed non-deterministic variable in arithmetic: {}",
                        name
                    ));
                    return Ok(ArithExpr::Number(0));
                }
                Ok(arith.clone())
            }

            ArithExpr::Add(a, b)
            | ArithExpr::Sub(a, b)
            | ArithExpr::Mul(a, b)
            | ArithExpr::Div(a, b)
            | ArithExpr::Mod(a, b) => {
                let purified_a = self.purify_arithmetic(a)?;
                let purified_b = self.purify_arithmetic(b)?;

                Ok(match arith {
                    ArithExpr::Add(_, _) => {
                        ArithExpr::Add(Box::new(purified_a), Box::new(purified_b))
                    }
                    ArithExpr::Sub(_, _) => {
                        ArithExpr::Sub(Box::new(purified_a), Box::new(purified_b))
                    }
                    ArithExpr::Mul(_, _) => {
                        ArithExpr::Mul(Box::new(purified_a), Box::new(purified_b))
                    }
                    ArithExpr::Div(_, _) => {
                        ArithExpr::Div(Box::new(purified_a), Box::new(purified_b))
                    }
                    ArithExpr::Mod(_, _) => {
                        ArithExpr::Mod(Box::new(purified_a), Box::new(purified_b))
                    }
                    _ => unreachable!(),
                })
            }

            ArithExpr::Number(_) => Ok(arith.clone()),
        }
    }
}

/// Why POSIX sh cannot run this test, or `None` if it can.
fn unsupported_in_posix(test: &TestExpr) -> Option<String> {
    if reads_another_status(test) {
        return Some("`$?` after another part of the same test".to_string());
    }
    match test {
        TestExpr::RegexMatch(..) => Some("the regex match `=~`".to_string()),
        TestExpr::StringLt(..) => Some("the string comparison `<`".to_string()),
        TestExpr::StringGt(..) => Some("the string comparison `>`".to_string()),
        TestExpr::UnaryOp('v', BashExpr::Literal(name)) if is_name(name) => None,
        TestExpr::UnaryOp('v', _) => Some("`-v` on anything but a plain name".to_string()),
        TestExpr::UnaryOp(op @ ('k' | 'O' | 'G' | 'N'), _) => {
            Some(format!("the file test `-{op}`"))
        }
        TestExpr::PatternEq(_, pattern) | TestExpr::PatternNe(_, pattern)
            if is_extended_glob(pattern) =>
        {
            Some(format!("the extended glob `{pattern}`"))
        }
        TestExpr::IntEq(a, b)
        | TestExpr::IntNe(a, b)
        | TestExpr::IntLt(a, b)
        | TestExpr::IntLe(a, b)
        | TestExpr::IntGt(a, b)
        | TestExpr::IntGe(a, b) => [a, b]
            .into_iter()
            .find_map(|side| non_integer_text(side))
            .map(|text| format!("`{text}` as an integer (`[ ]` rejects it, and `[[ ]]` evaluates it as arithmetic)")),
        _ => None,
    }
}

/// Whether sh would read another `$?` here than bash. Each part of a compound test
/// becomes a command of its own in sh and sets `$?`, which bash does only after the
/// whole test. Bash also sets it after each `$(...)`, and sh does not.
fn reads_another_status(test: &TestExpr) -> bool {
    match test {
        TestExpr::And(left, right) | TestExpr::Or(left, right) => {
            !ends_with_a_command(left) && reads_status(&condition(right), true)
        }
        TestExpr::Not(_) | TestExpr::StringNonEmpty(BashExpr::CommandCondition(_)) => false,
        _ => reads_status(&condition(test), false),
    }
}

/// Whether this is a list whose last part is a command. `[ ]` cannot hold one, so
/// the list was a list in the source too.
fn ends_with_a_command(test: &TestExpr) -> bool {
    match test {
        TestExpr::And(_, last) | TestExpr::Or(_, last) | TestExpr::Not(last) => {
            ends_with_a_command(last)
        }
        TestExpr::StringNonEmpty(BashExpr::CommandCondition(_)) => true,
        _ => false,
    }
}

/// Whether the shell text reads `$?` after something has changed it: from the start
/// if `changed`, and after the first `$(...)` or backquoted command.
fn reads_status(text: &str, changed: bool) -> bool {
    let mut scan = StatusScan {
        changed,
        ..StatusScan::default()
    };
    let mut escaped = false;
    text.char_indices().any(|(at, c)| {
        if std::mem::take(&mut escaped) {
            scan.last = None;
            return false;
        }
        escaped = c == '\\';
        let here = &text[at..];
        let read = here.starts_with("$?") || here.starts_with("${?");
        let found = read && scan.changed && !scan.own_status;
        scan.step(c, here);
        scan.last = Some(c);
        found
    })
}

/// How far a reading of shell text is, as to what `$?` holds.
#[derive(Default)]
struct StatusScan {
    /// It is no longer the status from before the test
    changed: bool,
    /// Open `(` since the `$(` of a substitution, or since its backquote
    depth: usize,
    /// The substitution began with a backquote
    backquoted: bool,
    /// In a substitution, one of its own commands has set it
    own_status: bool,
    /// The character before this one, unless a backslash escapes that one
    last: Option<char>,
}

impl StatusScan {
    fn step(&mut self, c: char, here: &str) {
        match c {
            '(' | ')' | '`' => self.bracket(c, here),
            ';' | '\n' if self.depth == 1 => self.own_status = true,
            '&' | '|' if self.depth == 1 && self.last == Some(c) => self.own_status = true,
            _ => {}
        }
    }

    fn bracket(&mut self, c: char, here: &str) {
        let is_substitution = self.last == Some('$') && !here.starts_with("((");
        match c {
            '(' if self.depth > 0 || is_substitution => self.depth += 1,
            ')' if self.depth > 0 => self.close(),
            '`' if self.depth == 0 => (self.depth, self.backquoted) = (1, true),
            '`' if self.depth == 1 && self.backquoted => self.close(),
            _ => {}
        }
    }

    fn close(&mut self) {
        self.depth -= 1;
        if self.depth == 0 {
            self.changed = true;
            self.own_status = false;
            self.backquoted = false;
        }
    }
}

fn is_name(text: &str) -> bool {
    !text.starts_with(|c: char| c.is_ascii_digit())
        && !text.is_empty()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Fixed text that `[ ]` would reject as an integer. Text holding an expansion
/// is only known at run time, so it passes.
fn non_integer_text(side: &BashExpr) -> Option<&str> {
    match side {
        BashExpr::Literal(text)
            if !text.contains(['$', '`']) && text.trim().parse::<i64>().is_err() =>
        {
            Some(text)
        }
        _ => None,
    }
}
