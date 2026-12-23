//! POSIX code for test expressions (`[ ]` and `[[ ]]`).
//!
//! The rule here is that the emitted code has the same exit status as the
//! source test. Tests with no POSIX form are rejected earlier, by
//! `Purifier::purify_test_expr`; for those this module writes `[[ ]]` back.

use super::ast::{BashExpr, TestExpr};
use super::codegen::{generate_expr, generate_statement};

/// A test in condition position: after `if` or `while`, or inside a list.
pub(crate) fn condition(test: &TestExpr) -> String {
    if let Some(words) = test_words(test) {
        return format!("[ {words} ]");
    }
    match test {
        TestExpr::And(left, right) => format!("{} && {}", condition(left), grouped(right)),
        TestExpr::Or(left, right) => format!("{} || {}", condition(left), grouped(right)),
        TestExpr::Not(inner) => negation(inner),
        TestExpr::PatternEq(word, pattern) => pattern_match(word, pattern, "true", "false"),
        TestExpr::PatternNe(word, pattern) => pattern_match(word, pattern, "false", "true"),
        // How the parser holds a command used as an operand: `[ a ] && grep b c`
        TestExpr::StringNonEmpty(BashExpr::CommandCondition(command)) => {
            generate_statement(command)
        }
        TestExpr::StringLt(a, b) => format!("[[ {} < {} ]]", generate_expr(a), generate_expr(b)),
        TestExpr::StringGt(a, b) => format!("[[ {} > {} ]]", generate_expr(a), generate_expr(b)),
        TestExpr::RegexMatch(word, regex) => format!("[[ {} =~ {regex} ]]", generate_expr(word)),
        // Every other variant has test words, handled above
        _ => String::from("false"),
    }
}

/// A test on the left of `&&` or `||`, or on the right inside a condition.
/// Braces keep it one operand, because the shell reads lists left to right.
pub(crate) fn grouped(test: &TestExpr) -> String {
    match test {
        TestExpr::And(..) | TestExpr::Or(..) => format!("{{ {}; }}", condition(test)),
        _ => condition(test),
    }
}

/// A test that is a whole command.
///
/// `set -e` ignores a failure inside `a && b` and after `!`, but not a failing
/// `[[ a && b ]]`. Ending on a plain `false` keeps the script stopping there.
pub(crate) fn statement(test: &TestExpr) -> String {
    match test {
        TestExpr::Not(inner) => match test_words(inner) {
            Some(words) => format!("[ ! {words} ]"),
            None => with_final_status(test),
        },
        TestExpr::And(..) | TestExpr::Or(..) => with_final_status(test),
        _ => condition(test),
    }
}

/// The opposite of a condition, used to turn `until` into `while`.
pub(crate) fn negated(test: &TestExpr) -> String {
    match test_words(test) {
        Some(words) => format!("[ ! {words} ]"),
        None => negation(test),
    }
}

fn negation(inner: &TestExpr) -> String {
    match inner {
        TestExpr::Not(twice) => grouped(twice),
        TestExpr::PatternEq(word, pattern) => pattern_match(word, pattern, "false", "true"),
        TestExpr::PatternNe(word, pattern) => pattern_match(word, pattern, "true", "false"),
        _ => format!("! {}", grouped(inner)),
    }
}

fn with_final_status(test: &TestExpr) -> String {
    format!("if {}; then true; else false; fi", condition(test))
}

/// `case` is how POSIX sh compares a string with a glob pattern.
fn pattern_match(word: &BashExpr, pattern: &str, on_match: &str, otherwise: &str) -> String {
    let word = generate_expr(word);
    // `[^a]` is bash; POSIX writes `[!a]`
    let pattern = pattern.replace("[^", "[!");
    format!("case {word} in {pattern}) {on_match} ;; *) {otherwise} ;; esac")
}

/// One side of a test. `[[ ]]` takes the output of a command as one word, but
/// `[ ]` splits it and expands its wildcards unless it is quoted.
fn operand(expr: &BashExpr) -> String {
    match expr {
        BashExpr::CommandSubst(_) => format!("\"{}\"", generate_expr(expr)),
        BashExpr::Concat(parts) => parts.iter().map(operand).collect(),
        _ => generate_expr(expr),
    }
}

/// The words between `[` and `]`, for tests that POSIX `[` can do alone.
fn test_words(test: &TestExpr) -> Option<String> {
    let binary = |a, op, b| Some(format!("{} {op} {}", operand(a), operand(b)));
    let unary = |op, a| Some(format!("-{op} {}", operand(a)));
    match test {
        TestExpr::StringEq(a, b) => binary(a, "=", b),
        TestExpr::StringNe(a, b) => binary(a, "!=", b),
        TestExpr::IntEq(a, b) => binary(a, "-eq", b),
        TestExpr::IntNe(a, b) => binary(a, "-ne", b),
        TestExpr::IntLt(a, b) => binary(a, "-lt", b),
        TestExpr::IntLe(a, b) => binary(a, "-le", b),
        TestExpr::IntGt(a, b) => binary(a, "-gt", b),
        TestExpr::IntGe(a, b) => binary(a, "-ge", b),
        TestExpr::StringNonEmpty(BashExpr::CommandCondition(_)) => None,
        TestExpr::StringNonEmpty(a) => unary('n', a),
        TestExpr::StringEmpty(a) => unary('z', a),
        TestExpr::FileExists(a) => unary('e', a),
        TestExpr::FileReadable(a) => unary('r', a),
        TestExpr::FileWritable(a) => unary('w', a),
        TestExpr::FileExecutable(a) => unary('x', a),
        TestExpr::FileDirectory(a) => unary('d', a),
        // POSIX has no `-v`; `${NAME+x}` is non-empty exactly when NAME is set
        TestExpr::UnaryOp('v', BashExpr::Literal(name)) => Some(format!("-n \"${{{name}+x}}\"")),
        TestExpr::UnaryOp(op, a) => unary(*op, a),
        // Listed, not `_`, so a new kind of test does not compile until it is handled
        TestExpr::And(..)
        | TestExpr::Or(..)
        | TestExpr::Not(_)
        | TestExpr::PatternEq(..)
        | TestExpr::PatternNe(..)
        | TestExpr::StringLt(..)
        | TestExpr::StringGt(..)
        | TestExpr::RegexMatch(..) => None,
    }
}
