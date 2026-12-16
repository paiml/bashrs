// SC2135: Unexpected 'then' after condition
//
// The 'then' keyword should appear after an 'if' condition, not in other contexts.
// This usually indicates a syntax error or misplaced keyword.
//
// Examples:
// Bad:
//   if [ -f file ] then echo "exists"; fi     // Missing semicolon before then
//   while true then echo "loop"; done         // 'then' with while (should be 'do')
//
// Good:
//   if [ -f file ]; then echo "exists"; fi    // Semicolon before then
//   if [ -f file ]                             // Or on separate line
//   then echo "exists"; fi
//   while true; do echo "loop"; done          // 'do' for while loops
//
// Impact: Syntax error, script will fail

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static MISSING_SEMICOLON_THEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    // Match: ] then (missing semicolon)
    Regex::new(r"\]\s+then\b").unwrap()
});

static WHILE_KW: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\bwhile\b").unwrap());

static FOR_KW: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\bfor\b").unwrap());

static IF_OR_THEN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\b(?:if|elif|then)\b").unwrap());

/// Span (from the loop keyword to the end of the `then`) of the first `then`
/// after `keyword` that no `if`/`elif` on the same line owns. Each `if`/`elif`
/// owns exactly one following `then`, so a `then` nested inside a loop body
/// (`while r; do if t; then x; fi; done`) is never the loop's.
fn loop_then_span(line: &str, keyword: &Regex) -> Option<(usize, usize)> {
    let head = keyword.find(line)?;
    let base = head.end();
    let mut open_ifs = 0usize;
    for m in IF_OR_THEN.find_iter(&line[base..]) {
        match m.as_str() {
            "then" if open_ifs > 0 => open_ifs -= 1,
            "then" => return Some((head.start(), base + m.end())),
            _ => open_ifs += 1,
        }
    }
    None
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        if line.trim_start().starts_with('#') {
            continue;
        }

        // Check for ] then (missing semicolon)
        for mat in MISSING_SEMICOLON_THEN.find_iter(line) {
            let start_col = mat.start() + 1;
            let end_col = mat.end() + 1;

            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "Missing semicolon before 'then'. Use ]; then or put 'then' on next line"
                    .to_string(),
                Span::new(line_num, start_col, line_num, end_col),
            );

            result.add(diagnostic);
        }

        // Check for while ... then (a then owned by a nested if/elif is fine)
        if let Some((start, end)) = loop_then_span(line, &WHILE_KW) {
            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "'while' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                Span::new(line_num, start + 1, line_num, end + 1),
            );

            result.add(diagnostic);
        }

        // Check for for ... then (a then owned by a nested if/elif is fine)
        if let Some((start, end)) = loop_then_span(line, &FOR_KW) {
            let diagnostic = Diagnostic::new(
                "SC2135",
                Severity::Error,
                "'for' loops use 'do', not 'then'. Change 'then' to 'do'".to_string(),
                Span::new(line_num, start + 1, line_num, end + 1),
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
    fn test_sc2135_missing_semicolon() {
        let code = "if [ -f file ] then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("semicolon"));
    }

    #[test]
    fn test_sc2135_with_semicolon_ok() {
        let code = "if [ -f file ]; then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_while_then() {
        let code = "while true then echo \"loop\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_while_do_ok() {
        let code = "while true; do echo \"loop\"; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_for_then() {
        let code = "for i in 1 2 3 then echo $i; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_for_do_ok() {
        let code = "for i in 1 2 3; do echo $i; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_comment_ok() {
        let code = "# if [ -f file ] then echo \"test\"";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_multiline_if_ok() {
        let code = r#"
if [ -f file ]
then
    echo "exists"
fi
"#;
        let result = check(code);
        // Separate lines is OK
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_double_bracket_ok() {
        let code = "if [[ -f file ]]; then echo \"exists\"; fi";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_multiple_errors() {
        let code = r#"
if [ -f file ] then echo "1"; fi
while true then echo "2"; done
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2135_oneline_while_nested_if_ok() {
        let code = r#"while read -r cop; do if true; then echo "$cop"; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_subst_while_nested_if_ok() {
        let code = r#"out=$(printf '%s\n' "$rows" | while read -r cop; do if true; then echo "$cop"; fi; done)"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_oneline_while_nested_elif_ok() {
        let code = r#"while read l; do if [ "$l" ]; then echo a; elif true; then echo b; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_while_then_with_nested_if_still_flagged() {
        let code = "while true then echo a; if x; then echo b; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }

    #[test]
    fn test_sc2135_oneline_for_nested_if_ok() {
        let code = r#"for f in a b; do if true; then echo "$f"; fi; done"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2135_for_then_with_nested_if_still_flagged() {
        let code = "for f in a b then if true; then echo \"$f\"; fi; done";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("'do'"));
    }
}
