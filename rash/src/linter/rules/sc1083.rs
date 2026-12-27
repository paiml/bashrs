// SC1083: This `{` or `}` is literal. Check expression (missing `;`?) or quote it
//
// Detects `{` or `}` used as literal arguments to commands like echo, printf,
// cat, etc. These braces are not performing brace expansion and may indicate
// a missing `;` in a command group or an unquoted literal.
//
// Examples:
// Bad:
//   echo {
//   echo }
//   echo hello }
//   printf "%s" {
//
// Good:
//   echo "{"
//   echo "{a,b}"          # brace expansion
//   { echo hello; }       # command group
//   echo ${var}           # parameter expansion
//
// Impact: Warning - likely a typo or missing syntax

use crate::linter::shell_words::{Script, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

const OUTPUT_COMMANDS: &[&str] = &["echo", "printf", "cat", "print"];

/// Report a lone `{` or `}` that is an argument. The `{` in `printf x || { exit 1; }` opens a
/// group: it stands where a command name stands (#1468).
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);

    for c in script.code() {
        let Some(name) = c
            .command
            .name
            .as_deref()
            .filter(|n| OUTPUT_COMMANDS.contains(n))
        else {
            continue;
        };
        for w in c.words() {
            if w.role != WordRole::Argument || !matches!(w.raw.as_str(), "{" | "}") {
                continue;
            }
            let (line, _) = script.position(w.col - 1);
            result.add(Diagnostic::new(
                "SC1083",
                Severity::Warning,
                format!(
                    "SC1083: This {} is literal in {}. Check expression (missing `;`?) or quote it",
                    w.raw, name
                ),
                Span::new(line, 1, line, script.line(line).len() + 1),
            ));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc1083_echo_open_brace() {
        let code = "echo {";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC1083");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
        assert!(result.diagnostics[0].message.contains("{"));
    }

    #[test]
    fn test_sc1083_echo_close_brace() {
        let code = "echo }";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("}"));
    }

    #[test]
    fn test_sc1083_printf_brace() {
        let code = "printf \"%s\" {";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc1083_brace_expansion_no_match() {
        // This is valid brace expansion
        let code = "echo {a,b,c}";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_sequence_expansion_no_match() {
        let code = "echo {1..5}";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_parameter_expansion_no_match() {
        let code = "echo ${var}";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_quoted_brace_no_match() {
        let code = r#"echo "{""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_command_group_no_match() {
        // Command group syntax, not an argument to echo
        let code = "{ echo hello; }";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_comment_no_match() {
        let code = "# echo {";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_empty_no_match() {
        let code = "";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1083_echo_with_brace_in_middle() {
        let code = "echo hello }";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc1083_cat_with_brace() {
        let code = "cat {";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc1083_non_output_command_no_match() {
        // grep is not in our output commands list
        let code = "grep {";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// The finding covers the line of the brace, also when the brace starts or ends it.
    #[test]
    fn test_1468_sc1083_span() {
        let result = check("ls\necho \\\n{\nls");
        let spans: Vec<Span> = result.diagnostics.iter().map(|d| d.span).collect();
        assert_eq!(spans, [Span::new(3, 1, 3, 2)]);
        let result = check("ls\necho ab }\nls");
        let spans: Vec<Span> = result.diagnostics.iter().map(|d| d.span).collect();
        assert_eq!(spans, [Span::new(2, 1, 2, 10)]);
    }
}
