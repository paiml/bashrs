//! SC1079: This is actually an end quote, but it looks suspicious
//!
//! Detects closing double quote immediately followed by an alphanumeric
//! character, like `"foo"bar`, which is likely a quoting mistake.

use crate::linter::nesting;
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// Check for suspicious end quotes followed by alphanumeric characters
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;
        let trimmed = line.trim_start();

        if trimmed.starts_with('#') {
            continue;
        }

        check_line(line, line_num, &mut result);
    }

    result
}

fn check_line(line: &str, line_num: usize, result: &mut LintResult) {
    // The second look knows that `"$(cat "f")"` is one string (#1475).
    if suspicious_quotes(line, false).is_empty() {
        return;
    }
    for at in suspicious_quotes(line, true) {
        result.add(Diagnostic::new(
            "SC1079",
            Severity::Warning,
            "This is actually an end quote, but it looks suspicious. Did you mean to concatenate?",
            Span::new(line_num, at + 1, line_num, at + 3),
        ));
    }
}

/// The byte offset of each `"` that ends a string and has a letter or digit behind it. With
/// `nested`, the quotes inside `$( … )` and `${ … }` of a string are read on their own.
fn suspicious_quotes(line: &str, nested: bool) -> Vec<usize> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut parts = vec![(0, bytes.len())];
    while let Some((from, to)) = parts.pop() {
        let mut quote = None;
        let mut i = from;
        while i < to {
            let b = bytes[i];
            let next = bytes.get(i + 1).copied().unwrap_or(b' ');
            let opens = quote == Some(b'"') && b == b'$' && matches!(next, b'(' | b'{');
            if nested && opens {
                let end = nesting::skip(bytes, i).unwrap_or(to).min(to);
                parts.push((i + 2, end));
                i = end;
                continue;
            }
            match (quote, b) {
                (Some(b'"'), b'\\') => i += 1,
                (Some(q), _) if q == b => {
                    quote = None;
                    if b == b'"' && next.is_ascii_alphanumeric() {
                        out.push(i);
                    }
                }
                (None, b'"' | b'\'') => quote = Some(b),
                _ => {}
            }
            i += 1;
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc1079_end_quote_followed_by_alpha() {
        let script = r#"echo "hello"world"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC1079");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
    }

    #[test]
    fn test_sc1079_normal_quote() {
        let script = r#"echo "hello" world"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1079_end_quote_followed_by_digit() {
        let script = r#"echo "test"123"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc1079_comment_skipped() {
        let script = r#"# "hello"world"#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1079_end_quote_followed_by_space() {
        let script = r#"echo "hello" "world""#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }
}
