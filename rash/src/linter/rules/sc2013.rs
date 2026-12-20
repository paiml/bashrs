//! SC2013: To read lines rather than words, pipe/redirect to 'while read' loop
//!
//! Using `for line in $(cat file)` splits on whitespace (words), not lines.
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! for line in $(cat file); do echo $line; done
//! ```
//!
//! Good:
//! ```bash
//! while IFS= read -r line; do echo "$line"; done < file
//! ```
//!
//! # Compatibility
//!
//! Universal

use crate::linter::diagnostic::FixSafetyLevel;
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};
use regex::Regex;

static PATTERN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"for\s+\w+\s+in\s+\$\(\s*cat").unwrap());

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let pattern = &*PATTERN;

    for (line_num, line) in source.lines().enumerate() {
        if line.trim().starts_with('#') {
            continue;
        }

        if let Some(mat) = pattern.find(line) {
            result.diagnostics.push(Diagnostic {
                code: "SC2013".to_string(),
                severity: Severity::Warning,
                message: "To read lines rather than words, pipe/redirect to a 'while read' loop."
                    .to_string(),
                span: Span {
                    start_line: line_num + 1,
                    end_line: line_num + 1,
                    start_col: mat.start() + 1,
                    end_col: mat.end() + 1,
                },
                fix: Some(Fix {
                    replacement: "while IFS= read -r line; do ... done < file".to_string(),
                    safety_level: FixSafetyLevel::Safe,
                    assumptions: vec![],
                    suggested_alternatives: vec![
                        "cat file | while IFS= read -r line; do ... done".to_string()
                    ],
                }),
            });
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2013_basic() {
        let source = "for line in $(cat file); do echo $line; done";
        let result = check(source);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2013");
    }

    #[test]
    fn test_sc2013_while_read() {
        let source = "while IFS= read -r line; do echo $line; done < file";
        let result = check(source);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2013_span_columns_follow_match_position() {
        // Line 1: "  for line in $(cat" starts at byte 2, match length 17 -> end 19.
        let result = check("  for line in $(cat f)");
        assert_eq!(result.diagnostics.len(), 1);
        let span = &result.diagnostics[0].span;
        assert_eq!(span.start_line, 1);
        assert_eq!(span.end_line, 1);
        assert_eq!(span.start_col, 3);
        assert_eq!(span.end_col, 20);
    }

    #[test]
    fn test_sc2013_span_tracks_line_and_indent_changes() {
        // Line 2 with 6 spaces of indent: "for y in $(cat" starts at byte 6, length 14 -> end 20.
        let result = check("echo ok\n      for y in $(cat g)");
        assert_eq!(result.diagnostics.len(), 1);
        let span = &result.diagnostics[0].span;
        assert_eq!(span.start_line, 2);
        assert_eq!(span.end_line, 2);
        assert_eq!(span.start_col, 7);
        assert_eq!(span.end_col, 21);
    }

    #[test]
    fn test_sc2013_span_start_col_boundary_at_indent_zero_and_one() {
        // Match at byte 0 ("for z in $(cat" is 14 bytes) -> columns 1..15.
        let at_zero = check("for z in $(cat h)");
        assert_eq!(at_zero.diagnostics[0].span.start_col, 1);
        assert_eq!(at_zero.diagnostics[0].span.end_col, 15);
        // One byte of indent -> columns 2..16.
        let at_one = check(" for z in $(cat h)");
        assert_eq!(at_one.diagnostics[0].span.start_col, 2);
        assert_eq!(at_one.diagnostics[0].span.end_col, 16);
    }

    #[test]
    fn test_sc2013_skips_commented_out_loops() {
        let result = check("# for line in $(cat f); do echo $line; done\n    # for x in $(cat g)");
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2013_hash_inside_line_is_not_a_comment() {
        // Only a leading '#' (after trimming) marks a comment; a '#' later on the line does not.
        let result = check("echo '# note'; for line in $(cat f); do echo $line; done");
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].span.start_line, 1);
    }
}
