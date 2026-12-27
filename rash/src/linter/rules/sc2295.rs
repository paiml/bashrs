// SC2295: Expansions inside ${..} need to be quoted separately, otherwise they match as patterns
//
// `${path#$prefix}` reads `$prefix` as a pattern: a `*` or `[` in it matches other text. The
// quotes around the whole word do not help; `${path#"$prefix"}` does.
//
// The word of `${var:-$default}` is no pattern (#1450).
use crate::linter::quoting::mask_inert;
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// The index just past `${name#`, `${name##`, `${name%` or `${name%%` at `open`.
fn pattern_start(bytes: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 2;
    while bytes
        .get(i)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        i += 1;
    }
    if i == open + 2 {
        return None;
    }
    if bytes.get(i) == Some(&b'[') {
        i += bytes.get(i..)?.iter().position(|b| *b == b']')? + 1;
    }
    let op = *bytes.get(i).filter(|b| matches!(b, b'#' | b'%'))?;
    i += 1;
    Some(i + usize::from(bytes.get(i) == Some(&op)))
}

/// The first expansion outside quotes in the pattern that starts at `from`.
fn unquoted_expansion(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    let mut quoted = false;
    while let Some(&b) = bytes.get(i) {
        let next = bytes.get(i + 1).copied().unwrap_or(b' ');
        let expands =
            next.is_ascii_alphanumeric() || matches!(next, b'_' | b'{' | b'(' | b'@' | b'*');
        match b {
            b'\\' => i += 1,
            b'"' => quoted = !quoted,
            b'}' if !quoted => return None,
            b'$' if !quoted && expands => return Some(i),
            b'`' if !quoted => return Some(i),
            // Expansions in quotes are fine; step over their braces.
            b'$' if next == b'{' => {
                i += bytes.get(i..)?.iter().position(|b| *b == b'}')?;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let masked = mask_inert(source);
    for (line_num, line) in masked.lines().enumerate() {
        let bytes = line.as_bytes();
        for (open, _) in line.match_indices("${") {
            let start = pattern_start(bytes, open);
            let Some(at) = start.and_then(|from| unquoted_expansion(bytes, from)) else {
                continue;
            };
            result.add(Diagnostic::new(
                "SC2295",
                Severity::Warning,
                r#"Expansions inside ${..} need to be quoted separately, otherwise they match as patterns: ${var#"$prefix"}"#.to_string(),
                Span::new(line_num + 1, at + 1, line_num + 1, line.len() + 1),
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(code: &str) -> Vec<usize> {
        let found = check(code).diagnostics;
        found.iter().map(|d| d.span.start_col).collect()
    }

    #[test]
    fn test_sc2295_unquoted_pattern() {
        assert_eq!(columns("echo ${VAR#$PREFIX}"), [12]);
        assert_eq!(columns("echo ${VAR##$PREFIX}"), [13]);
        assert_eq!(columns("echo ${VAR%$SUFFIX}"), [12]);
        assert_eq!(columns("echo ${VAR%%$SUFFIX}"), [13]);
        assert_eq!(columns("echo ${VAR%.${EXT}}"), [13]);
        assert_eq!(columns("echo ${VAR%$(ext)}"), [12]);
        assert_eq!(columns("echo ${VAR%`ext`}"), [12]);
        assert_eq!(columns("echo ${VAR[1]#$PREFIX}"), [15]);
        assert_eq!(columns("echo ${1#$PREFIX}"), [10]);
    }

    /// The outer quotes do not reach into the pattern.
    #[test]
    fn test_sc2295_in_double_quotes() {
        assert_eq!(columns(r#"echo "${VAR#$PREFIX}""#), [13]);
    }

    #[test]
    fn test_sc2295_quoted_ok() {
        for code in [
            r#"echo ${VAR#"$PREFIX"}"#,
            r#"echo "${VAR#"$PREFIX"}""#,
            r#"echo "${VAR%"${EXT}"}""#,
            r#"echo ${VAR#\$PREFIX}"#,
            r#"echo ${VAR#*/}"#,
            r#"echo '${VAR#$PREFIX}'"#,
            r#"# ${VAR#$PREFIX}"#,
            r#"echo ${#VAR}"#,
            r#"echo $VAR"#,
            "",
        ] {
            assert!(columns(code).is_empty(), "{code}");
        }
    }

    /// #1450. The word of these operators is a value, not a pattern.
    #[test]
    fn test_1450_sc2295_a_default_is_no_pattern() {
        for code in [
            "${VAR:-$DEFAULT}",
            "echo ${PATH:-$HOME}",
            "${VAR:=$DEFAULT}",
            "${VAR:+$OTHER}",
            "${VAR:?$MESSAGE}",
            "${VAR-$DEFAULT}",
            "${CONFIG:-${HOME}/default}",
            "${VAR:-default}",
        ] {
            assert!(columns(code).is_empty(), "{code}");
        }
    }

    /// Where the pattern starts, and what in it is outside quotes.
    #[test]
    fn test_1450_sc2295_columns() {
        let span = check("ls\nx ${a#$b}").diagnostics.remove(0).span;
        assert_eq!((span.start_line, span.end_line, span.end_col), (2, 2, 10));
        let columns = |code: &str| {
            let spans = check(code).diagnostics.into_iter().map(|d| d.span);
            spans.map(|s| s.start_col).collect::<Vec<_>>()
        };
        for (code, expected) in [
            ("${a#$b}", 5),
            ("${a##$b}", 6),
            ("${a%$b}", 5),
            ("${a%%$b}", 6),
            ("${a_1#$b}", 7),
            ("${a[1]#$b}", 8),
            ("${1#$b}", 5),
            ("${a#x$b}", 6),
            ("${a#${b}}", 5),
            ("${a#$(b)}", 5),
            ("${a#`b`}", 5),
            ("${a#$@}", 5),
            ("${a#\"$b\"$c}", 9),
            ("${a#\"${b}\"$c}", 11),
            ("${a#\"}\"$b}", 8),
            ("${a#\\$b$c}", 8),
            ("${a#\"\\\"$b\"$c}", 11),
            ("x ${a#$b}", 7),
        ] {
            assert_eq!(columns(code), [expected], "{code}");
        }
        for code in [
            "${a#b}$c",
            "${a#\"$b\"}$c",
            "${a#\"${b}\"}$c",
            "${a#\"`b`\"}",
            "${a#\"${b:-\"$c\"}\"}",
            "${a#b$}",
            "${a#\\$b}",
            "${#a}$b",
            "${#}$b",
            "${%$b}",
            "${a[1]}#$b",
            "${a[1#$b",
            "${a:-$b}",
            "${a/$b/c}",
            "${a#b",
        ] {
            assert!(columns(code).is_empty(), "{code}");
        }
    }
}
