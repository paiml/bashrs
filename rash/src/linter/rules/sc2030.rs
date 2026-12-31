// SC2030: Variable modified in subshell. Use var=$(cmd) or avoid subshell.
//
// Variables assigned inside subshells (parentheses) don't affect the parent shell.
// The assignment is local to the subshell and lost when it exits.
//
// Examples:
// Bad:
//   (foo=bar)
//   echo "$foo"  # Empty, modification was in subshell
//
//   result=$(x=5; echo "$x")  # x assignment lost
//
// Good:
//   foo=bar      # Direct assignment in current shell
//   echo "$foo"
//
//   x=5; echo "$x"  # No subshell
//
// Note: This rule detects variable assignments inside ( ) subshells.

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static SUBSHELL_ASSIGNMENT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: ( ... var=value ... )
    // Look for variable assignments inside parentheses
    Regex::new(r"\(\s*([a-zA-Z_][a-zA-Z0-9_]*)=").unwrap()
});

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let masked = crate::linter::quoting::mask_literals(source);

    for (line_num, line) in masked.lines().enumerate() {
        if !line.trim_start().starts_with('#') {
            check_line(line, line_num + 1, &mut result);
        }
    }

    result
}

fn check_line(line: &str, line_num: usize, result: &mut LintResult) {
    for cap in SUBSHELL_ASSIGNMENT.captures_iter(line) {
        let (Some(m), Some(var_match)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        let pos = m.start();

        // Skip command substitution $( ... ) - not a subshell
        if pos > 0 && line.as_bytes()[pos - 1] == b'$' {
            continue;
        }

        let start_col = pos + 1;
        let end_col = start_col + m.as_str().len();

        result.add(Diagnostic::new(
            "SC2030",
            Severity::Warning,
            format!(
                "Variable '{}' modified in subshell. Use var=$(cmd) to capture output or remove subshell",
                var_match.as_str()
            ),
            Span::new(line_num, start_col, line_num, end_col),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2030_simple_subshell_assignment() {
        let code = r#"(foo=bar)"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2030");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
        assert!(result.diagnostics[0].message.contains("foo"));
    }

    #[test]
    fn test_sc2030_subshell_with_command() {
        let code = r#"(x=5; echo "$x")"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("x"));
    }

    #[test]
    fn test_sc2030_direct_assignment_ok() {
        let code = r#"foo=bar"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2030_command_subst_ok() {
        let code = r#"result=$(x=5; echo "$x")"#;
        let result = check(code);
        // Command substitution is OK (output captured)
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2030_nested_parens() {
        let code = r#"((foo=bar))"#;
        let result = check(code);
        // Arithmetic (( )) or nested subshell
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2030_in_quotes_ok() {
        let code = r#"echo "(foo=bar)""#;
        let result = check(code);
        // Inside quotes, not actual subshell
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2030_multiple_assignments() {
        let code = r#"
(a=1)
(b=2)
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2030_with_spaces() {
        let code = r#"( foo=bar )"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2030_comment_ok() {
        let code = r#"# (foo=bar)"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2030_export_in_subshell() {
        let code = r#"(export PATH=/usr/bin)"#;
        let result = check(code);
        // export is not caught by simple assignment pattern (would need separate check)
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2030_1511_nested_quotes_repro() {
        let code =
            "show() { printf '%s\\n' \"$1\"; }\nshow \"python -c 'f(effort=\\\"none\\\")'\"\n";
        assert_eq!(check(code).diagnostics.len(), 0);

        let full = crate::linter::lint_shell(code);
        let sc2030_count = full
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2030")
            .count();
        assert_eq!(sc2030_count, 0, "got: {:?}", full.diagnostics);
    }

    #[test]
    fn test_sc2030_1511_literal_contexts_ignored() {
        let cases = [
            "echo '(foo=bar)'\n",
            "echo $'(foo=bar)'\n",
            "echo \"escaped \\\"(foo=bar)\\\"\"\n",
            "echo \"line1\n(effort=none)\nline3\"\n",
            "cat <<EOF\n(foo=bar)\nEOF\n",
            "cat <<'EOF'\n(foo=bar)\nEOF\n",
            "echo ok # (foo=bar)\n",
        ];
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "unexpected SC2030 on literal case:\n{code}\ngot: {:?}",
                result.diagnostics
            );
        }
    }

    #[test]
    fn test_sc2030_1511_real_subshell_after_quoted_string() {
        let cases = [
            (r#"show "a='(x=1)'"; (y=2)"#, 19, 22),
            (r#"echo "it's"; (y=2)"#, 14, 17),
            (r#"echo "a\"b"; (y=2)"#, 14, 17),
        ];
        for (code, start_col, end_col) in cases {
            let result = check(code);
            assert_eq!(result.diagnostics.len(), 1, "code: {code}");
            let d = &result.diagnostics[0];
            assert!(d.message.contains("'y'"), "code: {code}");
            assert_eq!(d.span.start_col, start_col, "code: {code}");
            assert_eq!(d.span.end_col, end_col, "code: {code}");
            assert_eq!(&code[d.span.start_col - 1..d.span.end_col - 1], "(y=");
        }
    }

    #[test]
    fn test_sc2030_1511_duplicate_subshells_distinct_columns() {
        let code = "(a=1); (a=1)";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
        assert_eq!(result.diagnostics[0].span.start_col, 1);
        assert_eq!(result.diagnostics[0].span.end_col, 4);
        assert_eq!(result.diagnostics[1].span.start_col, 8);
        assert_eq!(result.diagnostics[1].span.end_col, 11);
    }

    #[test]
    fn test_sc2030_1511_non_ascii_prefix() {
        let quoted = "echo \"héllo\"; (foo=bar)";
        let res_quoted = check(quoted);
        assert_eq!(res_quoted.diagnostics.len(), 1);
        let dq = &res_quoted.diagnostics[0];
        assert!(dq.message.contains("'foo'"));
        assert_eq!(dq.span.start_col, 16);
        assert_eq!(dq.span.end_col, 21);
        assert_eq!(&quoted[dq.span.start_col - 1..dq.span.end_col - 1], "(foo=");

        let unquoted = "echo héllo; (foo=bar)";
        let res_unquoted = check(unquoted);
        assert_eq!(res_unquoted.diagnostics.len(), 1);
        let du = &res_unquoted.diagnostics[0];
        assert!(du.message.contains("'foo'"));
        assert_eq!(du.span.start_col, 14);
        assert_eq!(du.span.end_col, 19);
        assert_eq!(
            &unquoted[du.span.start_col - 1..du.span.end_col - 1],
            "(foo="
        );

        let full_cases = [
            "echo \"日本語日本語日\"; (x=1); echo \"hello world\"",
            "echo éééééééééé; echo \"aaaaaaaaaa\"; (x=1)",
        ];
        for line in full_cases {
            let full = crate::linter::lint_shell(line);
            let sc2030: Vec<_> = full
                .diagnostics
                .iter()
                .filter(|d| d.code == "SC2030")
                .collect();
            assert_eq!(sc2030.len(), 1, "line: {line}, got: {:?}", full.diagnostics);
            let d = sc2030[0];
            assert_eq!(&line[d.span.start_col - 1..d.span.end_col - 1], "(x=");
        }
    }

    #[test]
    fn test_sc2030_1511_subshell_inside_double_quoted_cmdsub() {
        let code = r#"echo "$( (foo=bar) )""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'foo'"));

        let full = crate::linter::lint_shell(code);
        let sc2030_count = full
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2030")
            .count();
        assert_eq!(sc2030_count, 1, "got: {:?}", full.diagnostics);
    }
}
