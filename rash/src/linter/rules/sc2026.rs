// SC2026: This word is outside of quotes
//
// `'ls -l 'foo' bar'` is not one quoted text: the second `'` closes the first string, and `foo`
// stands outside. This is what ShellCheck reports under the same number.
//
// A word with two `=` signs (`csv=p=0`) needs no quotes: the shell splits at blanks, and only
// the results of expansions (POSIX 2.6.5, #1458).
//
// Examples:
// Bad:
//   alias l='ls -l 'foo' bar'
//
// Good:
//   alias l='ls -l '"'"'foo'"'"' bar'
//   alias l="ls -l 'foo' bar"

use crate::linter::shell_words::{parts, PartKind, Script, ShellWord};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// The byte ranges of `w.raw` that stand right after `'…'` and are plain letters and digits.
fn trapped(w: &ShellWord) -> Vec<(usize, usize)> {
    let parts = parts(w);
    let pairs = parts.iter().zip(parts.iter().skip(1));
    pairs
        .filter(|(a, b)| a.kind == PartKind::Single && b.kind == PartKind::Literal)
        .map(|(_, b)| (b.from, b.to))
        .filter(|(from, to)| {
            let text = w.raw.get(*from..*to).unwrap_or("");
            text.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .collect()
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);

    let words = script.code().flat_map(|c| c.words());
    for w in words.chain(script.case_patterns()) {
        if !w.raw.contains('\'') {
            continue;
        }
        for (from, to) in trapped(w) {
            let (line, col) = script.position(w.col - 1 + from);
            result.add(Diagnostic::new(
                "SC2026",
                Severity::Warning,
                "This word is outside of quotes. Did you intend to 'nest '\"'single quotes'\"' instead'?"
                    .to_string(),
                Span::new(line, col, line, col + to - from),
            ));
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(code: &str) -> Vec<(usize, usize)> {
        let spans = check(code).diagnostics.into_iter().map(|d| d.span);
        spans.map(|s| (s.start_col, s.end_col)).collect()
    }

    #[test]
    fn test_sc2026_word_between_single_quotes() {
        let result = check("alias l='ls -l 'foo' bar'");
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2026");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
        assert!(result.diagnostics[0].message.contains("outside of quotes"));
        assert_eq!(columns("alias l='ls -l 'foo' bar'"), [(17, 20)]);
    }

    #[test]
    fn test_sc2026_in_command() {
        assert_eq!(columns("grep 'a'b file.txt"), [(9, 10)]);
        assert_eq!(columns("echo 'a'b'c'd"), [(9, 10), (13, 14)]);
        assert_eq!(columns("echo $(echo 'a'b)"), [(16, 17)]);
        assert_eq!(
            columns("case x in 'a'b | c' '45*) d ;; esac"),
            [(14, 15), (22, 24)]
        );
    }

    #[test]
    fn test_sc2026_multiple_issues() {
        let result = check("\necho 'a'b\necho 'c'd\n");
        let lines: Vec<_> = result
            .diagnostics
            .iter()
            .map(|d| d.span.start_line)
            .collect();
        assert_eq!(lines, [2, 3]);
    }

    /// #1458. The shell splits a line at blanks, not at `=`.
    #[test]
    fn test_1458_sc2026_equals_signs_split_nothing() {
        for code in [
            "echo name=John=Doe",
            "echo PATH=/usr/bin=/usr/local/bin",
            "param=key=value=extra",
            "echo foo=bar=baz\necho key=val=extra",
            "grep pattern=match=value file.txt",
        ] {
            assert!(columns(code).is_empty(), "{code}");
        }
    }

    #[test]
    fn test_sc2026_other_text_after_a_string() {
        for code in [
            "echo 'a'",
            "echo 'a' b",
            "echo 'a'/b",
            "echo 'a'\"b\"",
            "echo 'a'$b",
            "echo 'a'b*",
            "echo \"it's\"b\"it's\"",
            "echo $'a'b",
            "echo ${x:-'a'b}",
            "echo \"name=John=Doe\"",
            "PATH=$PATH:/new/path",
        ] {
            let found = columns(code);
            let expected: &[(usize, usize)] = if code == "echo 'a'b*" {
                &[(9, 10)]
            } else {
                &[]
            };
            assert_eq!(found, expected, "{code}");
        }
    }
}
