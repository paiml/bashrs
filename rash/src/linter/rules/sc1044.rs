//! SC1044: End token not found (unterminated heredoc)
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! cat <<EOF
//! hello world
//! # missing closing EOF
//! ```
//!
//! Good:
//! ```bash
//! cat <<EOF
//! hello world
//! EOF
//! ```
//!
//! # Rationale
//!
//! Every heredoc must be terminated by its delimiter on its own line.
//! If the closing delimiter is never found, the shell will consume the rest
//! of the script as heredoc content, causing confusing errors.
//!
//! # `<<<` is a herestring, not a heredoc
//!
//! ```bash
//! grep -c . <<<'hello'      # one line of input. No body, no terminator.
//! ```
//!
//! The delimiter regex is unanchored, so on `<<<'hello'` it matched the `<<`
//! at offset 1 — the *second and third* angle brackets — read `'hello'` as a
//! quoted terminator, and reported an unterminated heredoc for a construct
//! that has no body to terminate. A gating ERROR, on correct shell.
//!
//! Only the quoted spellings were affected, because `<<<$var` and `<<<word`
//! leave a non-word character (`$`) or make the third `<` part of a match that
//! still starts at offset 0. That is why this survived: the two forms a script
//! is most likely to contain are the two that behaved.
//!
//! SC1078's scanner already models this correctly — it classifies a `<<` into
//! `Heredoc` / `Herestring` / `Neither` — so the rule here is the outlier, and
//! the fix is the same distinction: a `<<` preceded by another `<` is the tail
//! of a herestring and starts nothing.

use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

/// Regex to match heredoc start and capture the delimiter (no backreferences)
#[allow(clippy::expect_used)]
static HEREDOC_START: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r#"<<-?\s*\\?(?:'(\w+)'|"(\w+)"|(\w+))"#).expect("valid heredoc start regex")
});

/// Extract the delimiter from captures (whichever alternative matched)
fn extract_delimiter<'a>(caps: &'a regex::Captures<'a>) -> Option<&'a str> {
    caps.get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))
        .map(|m| m.as_str())
}

/// Where a heredoc opens on a line, and the word that must close it.
struct HeredocOpen {
    /// Byte offset of the `<<` within the line.
    start: usize,
    /// Byte length of the whole `<<DELIM` match, for the span.
    len: usize,
    delimiter: String,
    /// `<<-` strips leading tabs from the terminator line too.
    strips_tabs: bool,
}

/// Byte index of the `)` that closes the `((` at `open`, or `None`. Arithmetic closes with an
/// ADJACENT `))`: a depth-0 `)` not preceded by another `)` (`((true); cat <<EOF)`) is a
/// subshell, not arithmetic. A line that never closes it is `None` too.
fn closing_paren(b: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, &c) in b.iter().enumerate().skip(open) {
        depth = match c {
            b'(' => depth + 1,
            b')' => depth.saturating_sub(1),
            _ => depth,
        };
        if depth == 0 {
            return (j > open + 1 && b[j - 1] == b')').then_some(j);
        }
    }
    None
}

/// Is the byte at `i` an unescaped `$`? (An even number of backslashes before it.)
fn is_live_dollar(b: &[u8], i: usize) -> bool {
    b.get(i) == Some(&b'$') && b[..i].iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 0
}

/// Does an arithmetic `((` open at `i`? Not inside single quotes; inside double quotes only as a
/// live `$((` (an escaped `\$((` is a literal dollar).
fn opens_arithmetic(b: &[u8], i: usize, quote: u8) -> bool {
    b[i..].starts_with(b"((")
        && quote != b'\''
        && (quote != b'"' || (i > 0 && is_live_dollar(b, i - 1)))
}

/// Byte spans `(open, close)` of the closed `((...))` arithmetic on this line. Quote- and
/// backslash-aware, and an unclosed `((` opens no span: it is not arithmetic, so it must not
/// hide a real heredoc after it.
fn arithmetic_spans(line: &str) -> Vec<(usize, usize)> {
    let b = line.as_bytes();
    let (mut spans, mut quote, mut i) = (Vec::new(), 0u8, 0usize);
    while i < b.len() {
        let c = b[i];
        if c == b'\\' && quote != b'\'' {
            i += 2;
        } else if opens_arithmetic(b, i, quote) {
            match closing_paren(b, i) {
                Some(j) => {
                    spans.push((i, j));
                    i = j + 1;
                }
                None => i += 2,
            }
        } else {
            if quote == 0 && (c == b'\'' || c == b'"') {
                quote = c;
            } else if c == quote {
                quote = 0;
            }
            i += 1;
        }
    }
    spans
}

/// True when byte offset `pos` lies inside a `((...))` arithmetic span on this line
/// (`$(( 1 << 3 ))`, `(( x <<= 1 ))`): there `<<` is the left shift, never a heredoc.
fn in_arithmetic(line: &str, pos: usize) -> bool {
    arithmetic_spans(line)
        .iter()
        .any(|&(open, close)| pos > open && pos < close)
}

/// The first `<<` on the line that actually opens a heredoc.
///
/// The regex has no lookbehind, so a match that begins immediately after
/// another `<` is the tail of a `<<<` herestring and is skipped. Scanning ON
/// rather than returning `None` at the first herestring keeps a real heredoc
/// later on the same line visible: `grep . <<<"$x" && cat <<EOF` opens one.
fn first_heredoc_start(line: &str) -> Option<HeredocOpen> {
    HEREDOC_START.captures_iter(line).find_map(|caps| {
        let m = caps.get(0)?;
        if in_arithmetic(line, m.start()) {
            return None;
        }
        // Group 0 begins at the `<<`; a `<` right before it means `<<<`.
        if m.start()
            .checked_sub(1)
            .is_some_and(|prev| line.as_bytes()[prev] == b'<')
        {
            return None;
        }
        Some(HeredocOpen {
            start: m.start(),
            len: m.len(),
            delimiter: extract_delimiter(&caps)?.to_string(),
            strips_tabs: line[m.start()..].starts_with("<<-"),
        })
    })
}

/// Index of the line that closes `open`, searching from `from` onwards.
fn terminator_line(lines: &[&str], from: usize, open: &HeredocOpen) -> Option<usize> {
    lines.iter().enumerate().skip(from).find_map(|(j, line)| {
        let candidate = if open.strips_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        (candidate.trim() == open.delimiter).then_some(j)
    })
}

/// Check for unterminated heredocs
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if line.trim_start().starts_with('#') {
            i += 1;
            continue;
        }

        let Some(open) = first_heredoc_start(line) else {
            i += 1;
            continue;
        };

        match terminator_line(&lines, i + 1, &open) {
            Some(j) => i = j + 1,
            None => {
                let line_num = i + 1;
                let col = open.start + 1;
                result.add(Diagnostic::new(
                    "SC1044",
                    Severity::Error,
                    format!(
                        "Couldn't find end token '{}' for this heredoc",
                        open.delimiter
                    ),
                    Span::new(line_num, col, line_num, col + open.len),
                ));
                i += 1;
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc1044_detects_unterminated_heredoc() {
        let script = "cat <<EOF\nhello world\n# no closing delimiter";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC1044");
        assert_eq!(result.diagnostics[0].severity, Severity::Error);
        assert!(result.diagnostics[0].message.contains("EOF"));
    }

    #[test]
    fn test_sc1044_no_flag_terminated_heredoc() {
        let script = "cat <<EOF\nhello world\nEOF";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1044_no_flag_strip_heredoc_with_tabs() {
        let script = "cat <<-EOF\n\thello\n\tEOF";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc1044_detects_wrong_delimiter() {
        // Opening says EOF but closing says END
        let script = "cat <<EOF\nhello\nEND";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc1044_multiple_heredocs_one_unterminated() {
        let script = "cat <<EOF\nhello\nEOF\ncat <<MARKER\nworld";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("MARKER"));
    }

    #[test]
    fn test_sc1044_no_false_positive_comment() {
        let script = "# cat <<EOF\nhello\n# not a heredoc";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// A herestring has no body and no terminator. Every spelling of one, and
    /// one row per QUOTING FORM rather than one for the form as a whole —
    /// `<<<$var` and `<<<word` were always fine and would have signed off on
    /// the bug, which is exactly how it shipped.
    #[test]
    fn test_sc1044_herestring_is_not_a_heredoc() {
        for script in [
            "grep -c . <<<'hello'",
            "grep -c . <<<\"hello\"",
            "grep -c . <<<\"$x\"",
            "grep -c . <<<word",
            "grep -qxF -- \"$j\" <<<'literal with spaces'",
            "read -r a b <<<\"$line\"",
        ] {
            let result = check(script);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "herestring reported as an unterminated heredoc: {script}"
            );
        }
    }

    /// Skipping the herestring must SCAN ON, not give up on the line: a real
    /// heredoc opened after one is still unterminated and must still be caught.
    #[test]
    fn test_sc1044_real_heredoc_after_a_herestring_still_flagged() {
        let script = "grep . <<<'x' && cat <<EOF\nbody\n# no terminator";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("EOF"));
    }

    /// ...and a terminated one after a herestring is still clean.
    #[test]
    fn test_sc1044_terminated_heredoc_after_a_herestring_is_clean() {
        let script = "grep . <<<'x' && cat <<EOF\nbody\nEOF";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    /// BASHRS-111: `<<` inside `$(( ))` / `(( ))` is the arithmetic left shift, not a heredoc.
    #[test]
    fn test_sc1044_arithmetic_left_shift_is_not_a_heredoc() {
        for script in [
            "x=$(( 1 << 3 ))",
            "y=$((x<<n))",
            "(( flags |= 1 << bit ))",
            "echo $(( (1 << 4) - 1 )) done",
            "z=$(( x<<2 ))",
            "echo \"$(( 1 << 3 ))\"",
        ] {
            let result = check(script);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "arithmetic shift reported as a heredoc: {script}"
            );
        }
    }

    /// A real heredoc on a line that also has arithmetic is still caught.
    #[test]
    fn test_sc1044_heredoc_after_arithmetic_still_flagged() {
        let script = "n=$(( 1 << 3 )); cat <<EOF\nbody\n# no terminator";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].message.contains("EOF"));
    }

    /// bashrs#474 r3. Every script below leads with a genuine `$(( 1 << 3 ))`, so each one fails if
    /// `in_arithmetic` is reverted to "never": the `<< 3` is read as the heredoc and the message
    /// names `3`, not `EOF`. The trap after it must NOT hide the real `<<EOF` that follows.
    fn assert_only_eof_is_flagged(trap: &str) {
        let script = format!("n=$(( 1 << 3 )); {trap}\nbody\n# no terminator");
        let result = check(&script);
        assert_eq!(result.diagnostics.len(), 1, "wrong count for: {script}");
        assert!(
            result.diagnostics[0].message.contains("EOF"),
            "the heredoc was not the one flagged: {script}"
        );
    }

    /// An UNCLOSED `((` is not arithmetic; it must not swallow the heredoc after it.
    #[test]
    fn test_sc1044_unclosed_double_paren_keeps_later_heredoc() {
        assert_only_eof_is_flagged("(( x ; cat <<EOF");
    }

    /// A quoted or escaped `((` opens nothing, even with a `))` later on the line to close it.
    #[test]
    fn test_sc1044_quoted_double_paren_keeps_later_heredoc() {
        assert_only_eof_is_flagged("printf '((' ; cat <<EOF ; echo '))'");
        assert_only_eof_is_flagged("echo \"((\" ; cat <<EOF ; echo \"))\"");
        assert_only_eof_is_flagged("echo \\(( ; cat <<EOF ; echo \\))");
    }

    /// `((` closes only at an adjacent `))`. Here the last `)` is not preceded by one, so this is
    /// a subshell holding a real heredoc, not arithmetic.
    #[test]
    fn test_sc1044_double_paren_needs_an_adjacent_close() {
        assert_only_eof_is_flagged("((true); cat <<EOF)");
        assert_only_eof_is_flagged("((true); cat <<EOF ; echo x)");
    }

    /// `\$((` inside double quotes is a literal dollar followed by `((`, not arithmetic.
    #[test]
    fn test_sc1044_escaped_dollar_does_not_open_arithmetic() {
        assert_only_eof_is_flagged("echo \"\\$((\" ; cat <<EOF ; echo \"))\"");
    }
}

#[cfg(test)]
mod first_heredoc_start_tests {
    use super::*;

    /// A herestring is skipped and the real heredoc after it is returned: the match starts at
    /// the `<<EOF`, not at the `<<<`, and the delimiter is EOF without tab stripping.
    #[test]
    fn test_first_heredoc_start_skips_herestring_before_heredoc() {
        let line = "grep . <<<'x' && cat <<EOF";
        let open = first_heredoc_start(line).expect("the heredoc must be found");
        assert_eq!(open.start, line.rfind("<<EOF").unwrap());
        assert_eq!(open.delimiter, "EOF");
        assert!(!open.strips_tabs);
    }

    /// A line whose only `<<` is a herestring opens no heredoc. A quoted word or a bare word
    /// after `<<<` would match the heredoc pattern at its second `<` without the skip, so these
    /// are the forms that need it.
    #[test]
    fn test_first_heredoc_start_herestring_only_opens_nothing() {
        assert!(first_heredoc_start("grep . <<<'hello'").is_none());
        assert!(first_heredoc_start("grep . <<<word").is_none());
    }

    /// `<<-` is a heredoc that strips leading tabs from its terminator.
    #[test]
    fn test_first_heredoc_start_dash_form_strips_tabs() {
        let open = first_heredoc_start("cat <<-EOF").expect("the heredoc must be found");
        assert_eq!(open.start, 4);
        assert_eq!(open.delimiter, "EOF");
        assert!(open.strips_tabs);
    }

    /// Inside `$(( ... ))` the `<<` is a left shift, so no heredoc opens.
    #[test]
    fn test_first_heredoc_start_arithmetic_shift_opens_nothing() {
        assert!(first_heredoc_start("echo $(( 1 << 3 ))").is_none());
    }
}
