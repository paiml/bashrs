// SC2186: Useless echo in pipeline
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static ECHO_PIPE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\becho\s+[^|]+\s*\|\s*cat\b").unwrap());

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;
        if line.trim_start().starts_with('#') {
            continue;
        }

        if ECHO_PIPE.is_match(line) {
            let diagnostic = Diagnostic::new(
                "SC2186",
                Severity::Info,
                "Useless echo | cat. Just use echo directly".to_string(),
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
    fn test_sc2186_echo_cat() {
        let code = "echo test | cat";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }
    #[test]
    fn test_sc2186_normal_ok() {
        let code = "echo test";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }
    #[test]
    fn test_sc2186_reports_span_of_offending_line() {
        let code = "echo a\necho test | cat";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span.to_string(), "2:1-16");
    }
    #[test]
    fn test_sc2186_comment_line_is_skipped() {
        let result = check("# echo test | cat");
        assert!(result.diagnostics.is_empty());
    }
    #[test]
    fn test_sc2186_indented_comment_is_skipped() {
        let result = check("    # echo test | cat");
        assert!(result.diagnostics.is_empty());
    }
    #[test]
    fn test_sc2186_each_offending_line_is_reported() {
        let result = check("echo a | cat\necho b | cat");
        assert_eq!(result.diagnostics.len(), 2);
        assert_eq!(result.diagnostics[0].span.to_string(), "1:1-13");
        assert_eq!(result.diagnostics[1].span.to_string(), "2:1-13");
    }
    #[test]
    fn test_sc2186_pipe_without_echo_is_ok() {
        let result = check("ls | cat");
        assert!(result.diagnostics.is_empty());
    }
    #[test]
    fn test_sc2186_echo_piped_to_grep_is_ok() {
        let result = check("echo test | grep t");
        assert!(result.diagnostics.is_empty());
    }
}
