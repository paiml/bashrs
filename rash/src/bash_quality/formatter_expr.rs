//! Formatter expression methods — extracted for file health.

use super::formatter::Formatter;
use crate::bash_parser::ast::{ArithExpr, BashExpr, TestExpr};
use crate::bash_parser::codegen::{bracket_test, generate_expr};

impl Formatter {
    /// The words after `for x in` or `select x in`, which take no parentheses
    pub(crate) fn format_word_list(&self, items: &BashExpr) -> String {
        match items {
            BashExpr::Array(words) => {
                let words: Vec<String> = words.iter().map(|word| self.format_expr(word)).collect();
                words.join(" ")
            }
            _ => self.format_expr(items),
        }
    }

    /// Format an expression
    pub(crate) fn format_expr(&self, expr: &BashExpr) -> String {
        match expr {
            BashExpr::Literal(s) => {
                if ends_in_lone_backslash(s) && !s.contains('\'') {
                    return format!("'{s}'");
                }
                // Quote literals if they contain special characters
                if s.contains([' ', '$', '*', '"']) {
                    in_double_quotes(s)
                } else {
                    s.clone()
                }
            }

            BashExpr::Variable(name) => {
                if self.config.quote_variables {
                    format!("\"${}\"", name)
                } else {
                    format!("${}", name)
                }
            }

            BashExpr::CommandSubst(cmd) => {
                format!("$({})", self.format_stmt(cmd, 0).trim())
            }

            BashExpr::Arithmetic(arith) => {
                format!("$(({}))", self.format_arith(arith))
            }

            BashExpr::Array(items) => {
                let formatted_items: Vec<String> =
                    items.iter().map(|item| self.format_expr(item)).collect();
                format!("({})", formatted_items.join(" "))
            }

            BashExpr::Concat(exprs) => exprs
                .iter()
                .map(|e| self.format_expr(e))
                .collect::<String>(),

            BashExpr::Test(test) => self.format_condition(test),

            BashExpr::Glob(pattern) => pattern.clone(),

            BashExpr::DefaultValue { variable, default } => {
                format!("${{{}:-{}}}", variable, self.format_expr(default))
            }

            BashExpr::AssignDefault { variable, default } => {
                format!("${{{}:={}}}", variable, self.format_expr(default))
            }

            BashExpr::ErrorIfUnset { variable, message } => {
                format!("${{{}:?{}}}", variable, self.format_expr(message))
            }

            BashExpr::AlternativeValue {
                variable,
                alternative,
            } => {
                format!("${{{}:+{}}}", variable, self.format_expr(alternative))
            }

            BashExpr::StringLength { variable } => {
                format!("${{#{}}}", variable)
            }

            BashExpr::RemoveSuffix { variable, pattern } => {
                format!("${{{}%{}}}", variable, self.format_expr(pattern))
            }

            BashExpr::RemovePrefix { variable, pattern } => {
                format!("${{{}#{}}}", variable, self.format_expr(pattern))
            }

            BashExpr::RemoveLongestPrefix { variable, pattern } => {
                format!("${{{}##{}}}", variable, self.format_expr(pattern))
            }

            BashExpr::RemoveLongestSuffix { variable, pattern } => {
                format!("${{{}%%{}}}", variable, self.format_expr(pattern))
            }

            BashExpr::CommandCondition(cmd) => {
                // Issue #93: Format command condition (command used as condition in if/while)
                self.format_stmt(cmd, 0).trim().to_string()
            }
        }
    }

    /// Format arithmetic expression
    pub(crate) fn format_arith(&self, arith: &ArithExpr) -> String {
        match arith {
            ArithExpr::Number(n) => n.to_string(),
            ArithExpr::Variable(v) => v.clone(),
            ArithExpr::Add(left, right) => {
                format!("{} + {}", self.format_arith(left), self.format_arith(right))
            }
            ArithExpr::Sub(left, right) => {
                format!("{} - {}", self.format_arith(left), self.format_arith(right))
            }
            ArithExpr::Mul(left, right) => {
                format!("{} * {}", self.format_arith(left), self.format_arith(right))
            }
            ArithExpr::Div(left, right) => {
                format!("{} / {}", self.format_arith(left), self.format_arith(right))
            }
            ArithExpr::Mod(left, right) => {
                format!("{} % {}", self.format_arith(left), self.format_arith(right))
            }
        }
    }

    /// Format a `[ ]` or `[[ ]]` command, keeping the brackets it was written with
    pub(crate) fn format_bracket_command(&self, name: &str, args: &[BashExpr]) -> String {
        match bracket_test(name, args) {
            Some(test) if name == "[[" => format!("[[ {} ]]", self.format_test(test)),
            Some(test) => format!("[ {} ]", self.format_test_joined(test, "-a", "-o")),
            None => name.to_string(),
        }
    }

    /// Format a condition, which may join tests and commands with `&&` and `||`
    fn format_condition(&self, test: &TestExpr) -> String {
        if self.config.use_double_brackets && fits_double_brackets(test) {
            return format!("[[ {} ]]", self.format_test(test));
        }
        match test {
            TestExpr::And(left, right) => {
                let left = self.format_condition(left);
                format!("{} && {}", left, self.format_condition_operand(right))
            }
            TestExpr::Or(left, right) => {
                let left = self.format_condition(left);
                format!("{} || {}", left, self.format_condition_operand(right))
            }
            TestExpr::Not(inner) => format!("! {}", self.format_condition_operand(inner)),
            TestExpr::StringNonEmpty(BashExpr::CommandCondition(command)) => {
                self.format_stmt(command, 0).trim().to_string()
            }
            _ if needs_double_brackets(test) => format!("[[ {} ]]", self.format_test(test)),
            _ => format!("[ {} ]", self.format_test(test)),
        }
    }

    fn format_condition_operand(&self, test: &TestExpr) -> String {
        match test {
            TestExpr::And(..) | TestExpr::Or(..) => {
                format!("{{ {}; }}", self.format_condition(test))
            }
            _ => self.format_condition(test),
        }
    }

    /// Format test expression, as written inside `[[ ]]`
    pub(crate) fn format_test(&self, test: &TestExpr) -> String {
        self.format_test_joined(test, "&&", "||")
    }

    fn format_test_joined(&self, test: &TestExpr, and: &str, or: &str) -> String {
        let inside = |t: &TestExpr| self.format_test_joined(t, and, or);
        let parens = |t: &TestExpr| format!("( {} )", inside(t));
        let binary = |a: &BashExpr, op: &str, b: &BashExpr| {
            format!("{} {op} {}", self.format_operand(a), self.format_operand(b))
        };
        let unary = |op: char, a: &BashExpr| format!("-{op} {}", self.format_operand(a));
        match test {
            TestExpr::StringEq(a, b) => binary(a, "=", b),
            TestExpr::StringNe(a, b) => binary(a, "!=", b),
            TestExpr::StringLt(a, b) => binary(a, "<", b),
            TestExpr::StringGt(a, b) => binary(a, ">", b),
            TestExpr::IntEq(a, b) => binary(a, "-eq", b),
            TestExpr::IntNe(a, b) => binary(a, "-ne", b),
            TestExpr::IntLt(a, b) => binary(a, "-lt", b),
            TestExpr::IntLe(a, b) => binary(a, "-le", b),
            TestExpr::IntGt(a, b) => binary(a, "-gt", b),
            TestExpr::IntGe(a, b) => binary(a, "-ge", b),
            TestExpr::PatternEq(a, pattern) => format!("{} == {pattern}", self.format_operand(a)),
            TestExpr::PatternNe(a, pattern) => format!("{} != {pattern}", self.format_operand(a)),
            TestExpr::RegexMatch(a, regex) => format!("{} =~ {regex}", self.format_operand(a)),
            TestExpr::FileExists(a) => unary('e', a),
            TestExpr::FileReadable(a) => unary('r', a),
            TestExpr::FileWritable(a) => unary('w', a),
            TestExpr::FileExecutable(a) => unary('x', a),
            TestExpr::FileDirectory(a) => unary('d', a),
            TestExpr::StringEmpty(a) => unary('z', a),
            TestExpr::StringNonEmpty(a) => unary('n', a),
            TestExpr::UnaryOp(op, a) => unary(*op, a),
            TestExpr::And(a, b) => {
                let left = match **a {
                    TestExpr::Or(..) => parens(a),
                    _ => inside(a),
                };
                let right = match **b {
                    TestExpr::And(..) | TestExpr::Or(..) => parens(b),
                    _ => inside(b),
                };
                format!("{left} {and} {right}")
            }
            TestExpr::Or(a, b) => {
                let right = match **b {
                    TestExpr::Or(..) => parens(b),
                    _ => inside(b),
                };
                format!("{} {or} {right}", inside(a))
            }
            TestExpr::Not(inner) => match **inner {
                TestExpr::And(..) | TestExpr::Or(..) => format!("! {}", parens(inner)),
                _ => format!("! {}", inside(inner)),
            },
        }
    }

    /// Format one side of a test. Text that would read as a pattern or as shell
    /// syntax without its quotes keeps them.
    fn format_operand(&self, expr: &BashExpr) -> String {
        match expr {
            BashExpr::Literal(text)
                if text.is_empty()
                    || text.contains(|c: char| "?[](){}<>|&;'\"\\`#!\t\n".contains(c)) =>
            {
                generate_expr(expr)
            }
            // Bare, `-f` is an operator; `-5` is not
            BashExpr::Literal(text)
                if text.starts_with('-')
                    && !text[1..].starts_with(|c: char| c.is_ascii_digit()) =>
            {
                format!("'{text}'")
            }
            _ => self.format_expr(expr),
        }
    }

    /// Make indentation string
    pub(crate) fn make_indent(&self, indent: usize) -> String {
        if self.config.use_tabs {
            "\t".repeat(indent)
        } else {
            " ".repeat(indent * self.config.indent_width)
        }
    }
}

/// Can the whole condition sit in one `[[ ]]`? Not if it runs a command, and
/// not if it has an unquoted glob, which `[ ]` expands and `[[ ]]` matches.
fn fits_double_brackets(test: &TestExpr) -> bool {
    let plain =
        |side: &BashExpr| !matches!(side, BashExpr::CommandCondition(_) | BashExpr::Glob(_));
    match test {
        TestExpr::And(a, b) | TestExpr::Or(a, b) => {
            fits_double_brackets(a) && fits_double_brackets(b)
        }
        TestExpr::Not(inner) => fits_double_brackets(inner),
        TestExpr::StringEq(a, b)
        | TestExpr::StringNe(a, b)
        | TestExpr::StringLt(a, b)
        | TestExpr::StringGt(a, b)
        | TestExpr::IntEq(a, b)
        | TestExpr::IntNe(a, b)
        | TestExpr::IntLt(a, b)
        | TestExpr::IntLe(a, b)
        | TestExpr::IntGt(a, b)
        | TestExpr::IntGe(a, b) => plain(a) && plain(b),
        TestExpr::StringNonEmpty(a)
        | TestExpr::StringEmpty(a)
        | TestExpr::FileExists(a)
        | TestExpr::FileReadable(a)
        | TestExpr::FileWritable(a)
        | TestExpr::FileExecutable(a)
        | TestExpr::FileDirectory(a)
        | TestExpr::UnaryOp(_, a) => plain(a),
        // Only `[[ ]]` has these
        TestExpr::PatternEq(..) | TestExpr::PatternNe(..) | TestExpr::RegexMatch(..) => true,
    }
}

/// Tests that `[ ]` cannot express
fn needs_double_brackets(test: &TestExpr) -> bool {
    matches!(
        test,
        TestExpr::PatternEq(..)
            | TestExpr::PatternNe(..)
            | TestExpr::RegexMatch(..)
            | TestExpr::StringLt(..)
            | TestExpr::StringGt(..)
    )
}

/// Text that has no expansion in it can still have a `"`, which would end the
/// quotes. With an expansion, a `"` may belong to a command inside `$( )`.
fn in_double_quotes(text: &str) -> String {
    let mut quoted = String::from('"');
    let mut escaped = false;
    for c in text.chars() {
        if !escaped {
            match c {
                '$' | '`' => return format!("\"{text}\""),
                '"' => quoted.push('\\'),
                _ => {}
            }
        }
        escaped = c == '\\' && !escaped;
        quoted.push(c);
    }
    quoted + "\""
}

/// `c\` is written `'c\'`: bare or in double quotes, its last backslash would
/// take the next character with it.
fn ends_in_lone_backslash(text: &str) -> bool {
    let backslashes = text.chars().rev().take_while(|c| *c == '\\').count();
    backslashes % 2 == 1
}

#[cfg(test)]
mod make_indent_tests {
    use super::*;
    use crate::bash_quality::formatter_config::FormatterConfig;

    fn formatter_with(use_tabs: bool, indent_width: usize) -> Formatter {
        Formatter::with_config(FormatterConfig {
            use_tabs,
            indent_width,
            ..Default::default()
        })
    }

    #[test]
    fn test_make_indent_spaces_scale_with_width_and_level() {
        // Two different (width, level) pairs, so a hardcoded result fails one.
        assert_eq!(formatter_with(false, 4).make_indent(1), "    ");
        assert_eq!(formatter_with(false, 2).make_indent(3), "      ");
    }

    #[test]
    fn test_make_indent_tabs_ignore_width() {
        assert_eq!(formatter_with(true, 4).make_indent(3), "\t\t\t");
        assert_eq!(formatter_with(true, 8).make_indent(2), "\t\t");
        // Same level across three widths gives the same output.
        assert_eq!(formatter_with(true, 2).make_indent(2), "\t\t");
        assert_eq!(formatter_with(true, 16).make_indent(2), "\t\t");
    }

    #[test]
    fn test_make_indent_level_zero_is_empty_in_both_modes() {
        assert_eq!(formatter_with(false, 4).make_indent(0), "");
        assert_eq!(formatter_with(true, 4).make_indent(0), "");
    }

    #[test]
    fn test_make_indent_level_one_boundary_differs_by_mode() {
        // One step above level 0: exactly one tab, or exactly indent_width spaces.
        assert_eq!(formatter_with(true, 3).make_indent(1), "\t");
        assert_eq!(formatter_with(false, 3).make_indent(1), "   ");
    }
}

#[cfg(test)]
mod format_arith_tests {
    use super::*;
    use crate::bash_quality::formatter_config::FormatterConfig;

    fn formatter() -> Formatter {
        Formatter::with_config(FormatterConfig::default())
    }

    fn num(n: i64) -> Box<ArithExpr> {
        Box::new(ArithExpr::Number(n))
    }

    fn var(name: &str) -> Box<ArithExpr> {
        Box::new(ArithExpr::Variable(name.to_string()))
    }

    #[test]
    fn test_format_arith_number_and_variable_leaves() {
        let f = formatter();
        assert_eq!(f.format_arith(&ArithExpr::Number(42)), "42");
        assert_eq!(f.format_arith(&ArithExpr::Number(-7)), "-7");
        assert_eq!(
            f.format_arith(&ArithExpr::Variable("idx".to_string())),
            "idx"
        );
        assert_eq!(
            f.format_arith(&ArithExpr::Variable("n_2".to_string())),
            "n_2"
        );
    }

    #[test]
    fn test_format_arith_binary_operators_keep_operand_order_and_spacing() {
        let f = formatter();
        assert_eq!(f.format_arith(&ArithExpr::Add(num(2), var("x"))), "2 + x");
        assert_eq!(f.format_arith(&ArithExpr::Add(var("y"), num(11))), "y + 11");
        assert_eq!(f.format_arith(&ArithExpr::Sub(num(9), num(4))), "9 - 4");
        assert_eq!(f.format_arith(&ArithExpr::Sub(num(3), var("k"))), "3 - k");
        assert_eq!(f.format_arith(&ArithExpr::Mul(var("a"), num(3))), "a * 3");
        assert_eq!(f.format_arith(&ArithExpr::Mul(num(6), var("b"))), "6 * b");
        assert_eq!(f.format_arith(&ArithExpr::Div(num(10), num(2))), "10 / 2");
        assert_eq!(f.format_arith(&ArithExpr::Div(var("c"), num(5))), "c / 5");
        assert_eq!(f.format_arith(&ArithExpr::Mod(num(17), num(5))), "17 % 5");
        assert_eq!(f.format_arith(&ArithExpr::Mod(num(8), var("m"))), "8 % m");
    }
}
