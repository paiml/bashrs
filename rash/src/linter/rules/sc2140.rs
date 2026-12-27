// SC2140: Word is of the form "A"B"C" (B indicated). This is not concatenation.
//
// In shell, adjacent strings don't concatenate like "foo""bar" → "foobar".
// Quotes must be properly closed and reopened.
//
// Examples:
// Bad:
//   echo "Hello "World""           // Not concatenation, syntax error
//   var="foo"bar"baz"              // Malformed string
//   path="/usr""/local"            // Incorrect
//
// Good:
//   echo "Hello World"             // Single quoted string
//   echo "Hello ""World"           // Two separate arguments
//   echo "Hello World"             // Or proper quoting
//   var="foo""bar""baz"            // Or: var="foobarbaz"
//
// Impact: Syntax error or unexpected word splitting

use crate::linter::arrays::is_name;
use crate::linter::shell_words::{parts, PartKind, Script, ShellWord};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// The byte ranges of `w.raw` of the form `"a"b"c"`: a name between two strings. An empty first
/// string (`""b"c"`) is a common way to split a word on purpose.
///
/// The parts come from one shell word (#1449). Pairs of `"` on a line can be the end of one
/// string and the start of the next.
fn split_words(w: &ShellWord) -> Vec<(usize, usize)> {
    let parts = parts(w);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some([a, b, c]) = parts.get(at..at + 3) {
        let name = w.raw.get(b.from..b.to).unwrap_or("");
        let is_split = a.kind == PartKind::Double
            && b.kind == PartKind::Literal
            && c.kind == PartKind::Double
            && a.to - a.from > 2
            && is_name(name);
        if is_split {
            out.push((a.from, c.to));
        }
        at += if is_split { 3 } else { 1 };
    }
    out
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);

    for w in script.code().flat_map(|c| c.words()) {
        for (from, to) in split_words(w) {
            let (line, col) = script.position(w.col - 1 + from);
            let (end_line, end_col) = script.position(w.col - 1 + to);
            result.add(Diagnostic::new(
                "SC2140",
                Severity::Warning,
                "Word is split between quotes. Use proper quoting or concatenation".to_string(),
                Span::new(line, col, end_line, end_col),
            ));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2140_malformed_quotes() {
        let code = r#"echo "Hello "World"""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0]
            .message
            .contains("split between quotes"));
    }

    #[test]
    fn test_sc2140_single_string_ok() {
        let code = r#"echo "Hello World""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2140_separate_args_ok() {
        let code = r#"echo "Hello" "World""#;
        let result = check(code);
        // Space between quotes = separate arguments (OK)
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2140_comment_ok() {
        let code = r#"# echo "Hello "World"""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2140_variable_assignment() {
        let code = r#"var="foo"bar"baz""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2140_path() {
        let code = r#"path="/usr"local"/bin""#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2140_proper_concat_ok() {
        let code = r#"var="foo""bar""baz""#;
        let result = check(code);
        // Adjacent quoted strings without unquoted word in between
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2140_single_quotes_ok() {
        let code = "echo 'Hello World'";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2140_multiple() {
        let code = r#"
echo "Hello "World""
var="foo"bar"baz"
"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2140_escaped_ok() {
        let code = r#"echo "Hello \"World\"""#;
        let result = check(code);
        // Escaped quotes inside string are OK
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// Only `"…"name"…"` is a split word, and the finding covers it exactly.
    #[test]
    fn test_1449_sc2140_the_three_parts() {
        let found = |code: &str| {
            let spans = check(code).diagnostics.into_iter().map(|d| d.span);
            spans.collect::<Vec<_>>()
        };
        for code in [
            r#"x 'a'b"c""#,
            r#"x "a"$b"c""#,
            r#"x "a"b'c'"#,
            r#"x "a"b$c"#,
            r#"x "a"/b"c""#,
            r#"x "a""b""c""#,
            r#"x ""b"c""#,
            r#"x y""b"c""#,
            r#"x "a"b"#,
        ] {
            assert_eq!(found(code), [], "{code}");
        }
        assert_eq!(found("x\ny z\"a\"b\"c\""), [Span::new(2, 4, 2, 11)]);
        assert_eq!(found("x \"a\"b\"\""), [Span::new(1, 3, 1, 9)]);
        let two = found(r#"x "a"b"c"d"e"f"g""#);
        assert_eq!(two, [Span::new(1, 3, 1, 10), Span::new(1, 11, 1, 18)]);
    }
}
