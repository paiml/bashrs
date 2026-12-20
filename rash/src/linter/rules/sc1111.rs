//! SC1111: Unicode (smart/curly) single quotes detected
//!
//! Detects Unicode left/right single quotation marks (\u{2018}, \u{2019})
//! which are not valid shell syntax. Use ASCII single quotes instead.

use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// Check for Unicode smart/curly single quotes
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        // Check for left single quotation mark \u{2018} (bytes: e2 80 98)
        // and right single quotation mark \u{2019} (bytes: e2 80 99)
        for (byte_idx, ch) in line.char_indices() {
            if ch == '\u{2018}' || ch == '\u{2019}' {
                let col = byte_idx + 1;
                let description = if ch == '\u{2018}' {
                    "Unicode left single quotation mark detected. Use ASCII single quote (') instead"
                } else {
                    "Unicode right single quotation mark detected. Use ASCII single quote (') instead"
                };
                let diagnostic = Diagnostic::new(
                    "SC1111",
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
    fn test_sc1111_left_curly_single_quote() {
        let script = "echo \u{2018}hello\u{2019}";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 2);
        assert_eq!(result.diagnostics[0].code, "SC1111");
        assert_eq!(result.diagnostics[0].severity, Severity::Error);
    }

    #[test]
    fn test_sc1111_no_smart_quotes() {
        let script = "echo 'hello world'";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1111_mixed_with_normal() {
        let script = "echo \u{2018}hello'";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("left"));
    }

    #[test]
    fn test_sc1111_right_only() {
        let script = "echo hello\u{2019}";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("right"));
    }

    #[test]
    fn test_sc1111_apostrophe_not_flagged() {
        // ASCII apostrophe should not be flagged
        let script = "echo 'it is fine'";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1111_span_start_column_after_ascii_prefix() {
        // "echo " is 5 bytes, so the quote starts at byte 5 and column 6.
        let result = check("echo \u{2018}hi");
        assert_eq!(result.diagnostics.len(), 1);
        let span = result.diagnostics[0].span;
        assert_eq!(span.start_line, 1);
        assert_eq!(span.start_col, 6);
    }

    #[test]
    fn test_sc1111_span_end_column_spans_three_bytes() {
        // U+2018 is 3 bytes in UTF-8, so the span ends 3 columns after it starts.
        let result = check("echo \u{2018}hi");
        let span = result.diagnostics[0].span;
        assert_eq!(span.end_line, 1);
        assert_eq!(span.end_col, 9);
    }

    #[test]
    fn test_sc1111_span_second_line_right_quote() {
        // "bc " is 3 bytes: U+2019 starts at column 4 and ends at column 7.
        let result = check("ls\nbc \u{2019}");
        assert_eq!(result.diagnostics.len(), 1);
        let span = result.diagnostics[0].span;
        assert_eq!(span.start_line, 2);
        assert_eq!(span.start_col, 4);
        assert_eq!(span.end_line, 2);
        assert_eq!(span.end_col, 7);
    }

    #[test]
    fn test_sc1111_span_boundary_quote_at_column_one() {
        // No prefix: the quote is at byte 0, column 1, and ends at column 4.
        let span = check("\u{2018}").diagnostics[0].span;
        assert_eq!(span.start_col, 1);
        assert_eq!(span.end_col, 4);
    }

    #[test]
    fn test_sc1111_span_boundary_one_byte_prefix_is_column_two() {
        // One ASCII byte before the quote: column 2, ending at column 5.
        let span = check("x\u{2019}").diagnostics[0].span;
        assert_eq!(span.start_col, 2);
        assert_eq!(span.end_col, 5);
    }
}
