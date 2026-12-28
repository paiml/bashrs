// SC2104: Missing space before ]
//
// Detects test expressions missing required whitespace before closing bracket.
// In POSIX shell, [ is a command and ] is its final argument, so spaces are required.
//
// Examples:
// Bad:
//   if [ "$var" = "value"]; then
//
// Good:
//   if [ "$var" = "value" ]; then

use crate::linter::rules::posix_bracket;
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};

/// Quoted text is NOT handled here: SC2104 is in `linter::quoting`'s allowlist, so it receives a
/// source in which literal text is already inert filler (issue #244).
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();

    for (i, line) in source.lines().enumerate() {
        // Comments are prose; `[[...]]` is bash's own construct, not SC2104.
        if line.trim_start().starts_with('#') || line.contains("[[") {
            continue;
        }
        for close in posix_bracket::glued_closers(line) {
            result.add(diagnostic(line, i + 1, close));
        }
    }

    result
}

/// The span is the character before the bracket and the bracket; the fix puts a blank between.
fn diagnostic(line: &str, line_num: usize, close: usize) -> Diagnostic {
    let before = line.get(..close).and_then(|text| text.chars().next_back());
    let before = before.map(String::from).unwrap_or_default();
    let start = close - before.len();
    Diagnostic::new(
        "SC2104",
        Severity::Error,
        "Missing space before ]",
        Span::new(line_num, start + 1, line_num, close + 2),
    )
    .with_fix(Fix::new(format!("{before} ]")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2104_missing_space_basic() {
        let code = r#"if [ "$var" = "value"]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2104");
        assert_eq!(result.diagnostics[0].severity, Severity::Error);
        assert!(result.diagnostics[0].fix.is_some());
    }

    #[test]
    fn test_sc2104_autofix() {
        let code = r#"if [ "$var" = "value"]; then"#;
        let result = check(code);
        let fix = result.diagnostics[0].fix.as_ref().unwrap();
        assert!(fix.replacement.contains(" ]"));
        assert!(!fix.replacement.contains("\"]\"")); // Should not have "]" without space
        assert!(fix.replacement.contains("\" ]")); // Should have " ]" with space
    }

    #[test]
    fn test_sc2104_correct_spacing_ok() {
        let code = r#"if [ "$var" = "value" ]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2104_double_bracket_ok() {
        let code = r#"if [[ "$var" = "value"]]; then"#;
        let result = check(code);
        // Should not trigger on [[...]] (bash extended test)
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2104_numeric_comparison() {
        let code = r#"if [ "$count" -eq 10]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2104_string_comparison() {
        let code = r#"if [ "$str" != "test"]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2104_file_test() {
        let code = r#"if [ -f "$file"]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2104_multiple_conditions() {
        let code = r#"if [ "$a" = "1"] && [ "$b" = "2" ]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2104_no_test_command() {
        let code = r#"echo "array[0]""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2104_array_subscript_ok() {
        let code = r#"echo "${array[0]}""#;
        let result = check(code);
        // Should not trigger on array subscripts
        assert_eq!(result.diagnostics.len(), 0);
    }

    // Issue #88: SC2104 should NOT flag ] in array length/subscript syntax
    #[test]
    fn test_sc2104_issue_88_array_length_in_test() {
        // From issue #88 reproduction case
        let code = r#"if [ ${#PASSED_FILES[@]} -gt 0 ]; then"#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "SC2104 must NOT flag ] inside ${{#array[@]}} - it's array subscript, not test bracket"
        );
    }

    #[test]
    fn test_sc2104_issue_88_associative_array_in_test() {
        // Another pattern from issue #88
        let code = r#"if [ -z "${SAMPLES[$errcode]:-}" ]; then"#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "SC2104 must NOT flag ] inside ${{array[$key]:-}} - it's array subscript, not test bracket"
        );
    }

    #[test]
    fn test_sc2104_issue_88_array_expansion_in_test() {
        let code = r#"if [ "${#array[@]}" -ne 0 ]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2104_issue_88_still_detects_real_issues() {
        // Should still detect actual missing space before test ]
        let code = r#"if [ "${#array[@]}" -gt 0]; then"#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "SC2104 should still detect missing space before test ]"
        );
    }

    #[test]
    fn test_sc2104_nested_param_expansion() {
        let code = r#"if [ "${var[${idx}]}" = "test" ]; then"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// Issue #244: a `[` inside a quoted string is documentation, not test syntax.
    #[test]
    fn test_bracket_inside_single_quoted_string_is_not_a_test() {
        // The real line from machines/lambda-labs/rag. Through `lint_shell`,
        // where the quoting allowlist applies (see the double-quoted twin).
        let code = r#"[ $# -gt 0 ] || { echo 'usage: prog [--source|--videos]' >&2; exit 2; }"#;
        let found: Vec<_> = crate::linter::lint_shell(code)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == "SC2104")
            .collect();
        assert!(
            found.is_empty(),
            "SC2104 fired inside a single-quoted usage string: {found:?}"
        );
    }

    /// The same, double-quoted.
    #[test]
    fn test_bracket_inside_double_quoted_string_is_not_a_test() {
        // Through `lint_shell`, not `check`: SC2104 is in
        // `linter::quoting::QUOTE_SENSITIVE_RULES`, so literal text is made
        // inert BEFORE the rule runs. Calling `check` directly bypasses that
        // and would be testing a path no caller uses.
        let code = r#"[ -n "$x" ] && echo "opts: [--a|--b]""#;
        let found: Vec<_> = crate::linter::lint_shell(code)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == "SC2104")
            .collect();
        assert!(
            found.is_empty(),
            "SC2104 fired inside a double-quoted string: {found:?}"
        );
    }

    /// Guard the guard: a REAL missing space must still be reported, so the
    /// quote-skip cannot be widened into "never fire".
    #[test]
    fn test_real_missing_space_still_detected_alongside_quotes() {
        let code = r#"if [ "$var" = "value"]; then"#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "the genuine SC2104 must still fire: {:?}",
            result.diagnostics
        );
    }
}
