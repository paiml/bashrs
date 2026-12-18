// SC2204: (..) is subshell, not test
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static IF_SUBSHELL: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\bif\s+\(").unwrap());

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;
        if line.trim_start().starts_with('#') {
            continue;
        }

        if IF_SUBSHELL.is_match(line) && !line.contains("$(") && !line.contains("((") {
            let diagnostic = Diagnostic::new(
                "SC2204",
                Severity::Warning,
                "(..) is a subshell. Use [ ] or [[ ]] for test".to_string(),
                Span::new(line_num, 1, line_num, line.len() + 1),
            );
            result.add(diagnostic);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_sc2204_if_subshell() {
        let code = "if ( test ); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2204_if_test_ok() {
        let code = "if [ test ]; then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2204_comment_line_is_skipped() {
        let code = "# if ( test ); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2204_command_substitution_line_is_skipped() {
        let code = "if ( $(date) ); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2204_arithmetic_double_paren_line_is_skipped() {
        let code = "if (( 1 > 0 )); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2204_reports_second_line_with_full_span() {
        let code = "echo ok\nif ( test ); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        let span = &result.diagnostics[0].span;
        assert_eq!(span.start_line, 2);
        assert_eq!(span.start_col, 1);
        assert_eq!(span.end_line, 2);
        assert_eq!(span.end_col, 18);
    }
    #[test]
    fn test_sc2204_each_offending_line_is_reported() {
        let code = "if ( a ); then\nif ( b ); then";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }
}
