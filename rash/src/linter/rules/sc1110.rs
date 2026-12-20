//! SC1110: Unicode (smart/curly) double quotes detected
//!
//! Detects Unicode left/right double quotation marks (\u{201c}, \u{201d})
//! which are not valid shell syntax. Use ASCII double quotes instead.

use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// Check for Unicode smart/curly double quotes
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        // Check for left double quotation mark \u{201c} (bytes: e2 80 9c)
        // and right double quotation mark \u{201d} (bytes: e2 80 9d)
        for (byte_idx, ch) in line.char_indices() {
            if ch == '\u{201c}' || ch == '\u{201d}' {
                let col = byte_idx + 1;
                let description = if ch == '\u{201c}' {
                    "Unicode left double quotation mark detected. Use ASCII double quote (\") instead"
                } else {
                    "Unicode right double quotation mark detected. Use ASCII double quote (\") instead"
                };
                let diagnostic = Diagnostic::new(
                    "SC1110",
                    Severity::Error,
                    description,
                    Span::new(line_num, col, line_num, col + ch.len_utf8()),
                );
                result.add(diagnostic);
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc1110_left_curly_double_quote() {
        let script = "echo \u{201c}hello\u{201d}";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 2);
        assert_eq!(result.diagnostics[0].code, "SC1110");
        assert_eq!(result.diagnostics[0].severity, Severity::Error);
    }

    #[test]
    fn test_sc1110_no_smart_quotes() {
        let script = r#"echo "hello world""#;
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1110_mixed_with_normal() {
        let script = "echo \u{201c}hello\"";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("left"));
    }

    #[test]
    fn test_sc1110_right_only() {
        let script = "echo hello\u{201d}";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("right"));
    }

    #[test]
    fn test_sc1110_span_tracks_line_and_byte_column_of_each_quote() {
        // ARRANGE: left quote at byte 5 of line 1 (3 bytes wide); right quote at byte 3 of line 2
        let script = "echo \u{201c}x\nab \u{201d}";
        // ACT
        let result = check(script);
        // ASSERT: 1-based columns, end column = start column + UTF-8 width of the quote
        assert_eq!(result.diagnostics.len(), 2);
        let first = &result.diagnostics[0].span;
        assert_eq!(
            (
                first.start_line,
                first.start_col,
                first.end_line,
                first.end_col
            ),
            (1, 6, 1, 9)
        );
        let second = &result.diagnostics[1].span;
        assert_eq!(
            (
                second.start_line,
                second.start_col,
                second.end_line,
                second.end_col
            ),
            (2, 4, 2, 7)
        );
    }

    #[test]
    fn test_sc1110_quote_at_line_start_is_column_one() {
        // ARRANGE: right quote as the first byte of a later line, so byte offset 0
        let script = "echo ok\n\u{201d}\u{201d}";
        // ACT
        let result = check(script);
        // ASSERT: both quotes start at column 1, on line 2; the second sits one 3-byte quote later
        assert_eq!(result.diagnostics.len(), 2);
        let first = &result.diagnostics[0].span;
        assert_eq!(
            (first.start_line, first.start_col, first.end_col),
            (2, 1, 4)
        );
        let second = &result.diagnostics[1].span;
        assert_eq!(
            (second.start_line, second.start_col, second.end_col),
            (2, 4, 7)
        );
    }
}
