// SC2231 (reported as BRS0019): Quote expansions in case patterns
//
// `case $x in $y)` reads `$y` as a pattern: a `*` in it matches everything. `"$y")` matches the
// text. The word after `case` needs no quotes: the shell neither splits it nor expands file
// names in it (POSIX 2.9.4.3, #1453).
use crate::linter::shell_words::{unquoted, Script};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    for word in script.case_patterns() {
        let Some(e) = unquoted(word).next() else {
            continue;
        };
        let (line, col) = script.position(e.col - 1);
        result.add(Diagnostic::new(
            "SC2231",
            Severity::Warning,
            "Quote expansions in case patterns to match them literally, not as a glob".to_string(),
            Span::new(line, col, line, col + e.text.len()),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(code: &str) -> Vec<(usize, usize, usize)> {
        let spans = check(code).diagnostics.into_iter().map(|d| d.span);
        spans
            .map(|s| (s.start_line, s.start_col, s.end_col))
            .collect()
    }

    #[test]
    fn test_sc2231_unquoted_var_in_pattern() {
        assert_eq!(found("case x in\n  $a) :;;\nesac"), [(2, 3, 5)]);
        assert_eq!(found("case x in ${a}) :;; esac"), [(1, 11, 15)]);
        assert_eq!(found("case x in b | $a) :;; esac"), [(1, 15, 17)]);
        assert_eq!(found("case x in pre$a*) :;; esac"), [(1, 14, 16)]);
    }

    #[test]
    fn test_sc2231_multiple_cases() {
        let code = "case $a in\n  $x) :;;\nesac\ncase $b in\n  $y) :;;\nesac";
        assert_eq!(found(code), [(2, 3, 5), (5, 3, 5)]);
    }

    /// #1453. The word after `case` is neither split nor expanded to file names.
    #[test]
    fn test_1453_sc2231_the_case_word_needs_no_quotes() {
        for code in [
            "case $var in",
            "case ${var} in",
            "case \"$var\" in",
            "case value in",
            "case $(cmd) in",
            "case $val in\n  pattern) echo test;;\nesac",
            "case $val in\n  a) echo $val;;\nesac",
        ] {
            assert!(found(code).is_empty(), "{code}");
        }
    }

    #[test]
    fn test_sc2231_quoted_or_no_pattern() {
        for code in [
            "",
            "echo test",
            "# case x in $a) ;; esac",
            "case x in \"$a\") :;; esac",
            "case x in \"$a\"*) :;; esac",
            "case x in '$a') :;; esac",
        ] {
            assert!(found(code).is_empty(), "{code}");
        }
    }
}
