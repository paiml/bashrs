// SC2210: Don't use arithmetic shortcuts like x=++y
//
// GH-370: assignments are found by word POSITION (`shell_assignments::assignments`),
// not by the line regex `\w+\s*=\s*(\+\+|--)\w+`, which let `=` and the
// operator sit in different words and so read `ps -o pid= --ppid` as
// `pid=--ppid`.
use crate::linter::shell_assignments::assignments;
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// How sure is it that `value` is meant as `++y` / `--y`, a C-style prefix operator?
///
/// `--all` is most often an option (#1481). It is an operator for certain only if the script has
/// a variable of that name. `--allow-edit` is no name at all.
fn severity(source: &str, value: &str) -> Option<Severity> {
    let is_name = |t: &str| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let starts_word = |t: &str| t.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    if let Some(operand) = value.strip_prefix("++") {
        return starts_word(operand).then_some(Severity::Error);
    }
    let operand = value
        .strip_prefix("--")
        .filter(|t| starts_word(t) && is_name(t))?;
    let is_number = operand.starts_with(|c: char| c.is_ascii_digit());
    let is_operator = is_number || is_variable(source, operand);
    Some(if is_operator {
        Severity::Error
    } else {
        Severity::Warning
    })
}

/// Does the script use `name` as a variable: `$name`, `${name…}`, `name=…` or in `(( … ))`?
fn is_variable(source: &str, name: &str) -> bool {
    let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let lines = source.lines().filter(|l| !l.trim_start().starts_with('#'));
    lines.into_iter().any(|line| {
        line.match_indices(name).any(|(at, _)| {
            let before = line.get(..at).unwrap_or("");
            let after = line.get(at + name.len()..).unwrap_or("");
            let is_word = !before.ends_with(in_name) && !after.starts_with(in_name);
            let is_assigned = after.starts_with(['=', '+']) && !before.ends_with('-');
            is_word && (before.ends_with(['$', '{']) || is_assigned || line.contains("(("))
        })
    })
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;
        if line.trim_start().starts_with('#') {
            continue;
        }

        // Skip if in arithmetic context
        if line.contains("$((") || line.contains("((") {
            continue;
        }

        let found = assignments(line);
        let mut severities: Vec<Severity> = found
            .iter()
            .filter_map(|a| severity(source, &a.value))
            .collect();
        severities.sort();
        if let Some(severity) = severities.pop() {
            result.add(Diagnostic::new(
                "SC2210",
                severity,
                "Prefix operators (++/--) only work in arithmetic context. Use x=$((y + 1))",
                Span::new(line_num, 1, line_num, line.len() + 1),
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_sc2210_prefix_increment() {
        let code = r#"x=++y"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2210_prefix_decrement() {
        let code = r#"count=--total"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2210_arithmetic_context_ok() {
        let code = r#"x=$((++y))"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_double_paren_ok() {
        let code = r#"((x=++y))"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_normal_assignment_ok() {
        let code = r#"x=$y"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_addition_ok() {
        let code = r#"x=$((y + 1))"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_spaces() {
        let code = r#"val = ++count"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2210_comment_skipped() {
        let code = r#"# x=++y"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_string_literal_ok() {
        let code = r#"text="++value""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0); // String, not arithmetic
    }
    #[test]
    fn test_sc2210_underscore_var() {
        let code = r#"_new=++_old"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2210_operator_without_operand_ok() {
        // Boundary: the operator alone has no operand byte after it.
        assert_eq!(check("x=++").diagnostics.len(), 0);
        assert_eq!(check("y=--").diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2210_digit_operand_flagged() {
        // Digits are identifier bytes, so `++5` is a prefix operator.
        assert_eq!(check("x=++5").diagnostics.len(), 1);
        assert_eq!(check("total=--10").diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2210_non_identifier_operand_ok() {
        // `-` and `.` after the operator are not identifier bytes.
        assert_eq!(check("x=++-y").diagnostics.len(), 0);
        assert_eq!(check("y=--.z").diagnostics.len(), 0);
    }
}

/// GH-370: an assignment is a property of a word's POSITION in a simple
/// command. The old line regex `\w+\s*=\s*(\+\+|--)\w+` let `=` and the
/// operator sit in different shell words, so the empty `ps` format `pid=`
/// followed by the long option `--ppid` read as `pid=--ppid`.
#[cfg(test)]
mod gh370_tests {
    use super::*;

    fn count(code: &str) -> usize {
        check(code).diagnostics.len()
    }

    #[test]
    fn test_gh370_ps_ppid_in_command_substitution_is_not_an_assignment() {
        assert_eq!(count(r#"c="$(ps -o pid= --ppid "$p")""#), 0);
    }

    #[test]
    fn test_gh370_ps_ppid_bare_is_not_an_assignment() {
        assert_eq!(count("ps -o pid= --ppid 1"), 0);
    }

    #[test]
    fn test_gh370_long_option_value_is_not_an_assignment() {
        // `--format=--x` begins with `-`: it cannot be a NAME=value word.
        assert_eq!(count("git log --format=--x"), 0);
    }

    #[test]
    fn test_gh370_quoted_argument_is_not_an_assignment() {
        assert_eq!(count(r#"echo "x=--y""#), 0);
    }

    #[test]
    fn test_gh370_let_is_already_arithmetic() {
        assert_eq!(count("let x=++y"), 0);
    }

    // Negative controls: the shapes the rule exists for still fire.
    #[test]
    fn test_gh370_control_prefix_decrement_still_fires() {
        assert_eq!(count("x=--y"), 1);
    }

    #[test]
    fn test_gh370_control_prefix_before_command_still_fires() {
        assert_eq!(count("x=++y cmd"), 1);
    }

    #[test]
    fn test_gh370_control_local_still_fires() {
        assert_eq!(count("local n=--total"), 1);
    }

    #[test]
    fn test_gh370_control_after_if_still_fires() {
        assert_eq!(count("if true; then x=++y; fi"), 1);
    }

    #[test]
    fn test_gh370_control_inside_command_substitution_still_fires() {
        assert_eq!(count(r#"out="$(x=--y; echo "$x")""#), 1);
    }

    #[test]
    fn test_gh370_control_empty_prefix_then_operator_command_still_fires() {
        // `x= --y` assigns '' and then RUNS `--y`: still the defect.
        assert_eq!(count("x= --y"), 1);
    }
}
