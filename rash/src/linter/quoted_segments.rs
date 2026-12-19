//! Single-quoted segments of one shell line, found per WORD (bashrs#335).
//!
//! SC2081 and SC2016 matched `'[^']*\$…[^']*'` against the raw line. A regex has
//! no quoting state, so on `f 'a' $x 'b'` it paired the CLOSING quote of `'a'`
//! with the OPENING quote of `'b'` and reported ` $x ` as single-quoted text --
//! and SC2081's autofix then rewrote that span, merging four arguments into one
//! (7.3.0 and published 7.4.0).
//!
//! Words from [`simple_commands`] are delimited by UNQUOTED blanks, by a lexer
//! that does track quoting, so pairing quotes inside one word's `raw` cannot cross
//! a string boundary. That is the fix; the rest of this module makes sure a caller
//! is never handed a span that does not name the bytes it claims.

use super::shell_words::{head_word, simple_commands, ShellWord};

/// One closed single-quoted segment, exactly as written in the physical line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SingleQuoted {
    /// 1-indexed byte column of the opening `'`.
    pub start_col: usize,
    /// 1-indexed byte column one past the closing `'` -- the exclusive end that
    /// `Span` and the autofix splicer use.
    pub end_col: usize,
    /// The text between the quotes.
    pub content: String,
    /// Literal basename of the first word of the command this segment is an
    /// argument of (`ssh` for `/usr/bin/ssh h '...'`); `None` when that word
    /// is not literal. Not resolved through wrappers: `nohup ssh` is `nohup`.
    pub head: Option<String>,
}

/// Every closed single-quoted segment on `line`, in column order, each once.
///
/// A segment is returned only when the bytes of `line` at its columns really are
/// `'content'`. A word re-lexed from a `sh -c "…"` operand has columns derived
/// from that operand's LITERAL text, which escape bytes can shift away from the
/// physical line; checking the line itself means no caller receives a span that
/// would splice the wrong bytes.
///
/// A word inside `$( … )` is visible twice -- in the enclosing word, and in the
/// inner command [`simple_commands`] recurses into -- so segments are deduplicated
/// by span.
pub fn single_quoted_segments(line: &str) -> Vec<SingleQuoted> {
    let mut out: Vec<SingleQuoted> = Vec::new();
    let mut seen_cols: Vec<usize> = Vec::new();
    for cmd in simple_commands(line) {
        let head = head_word(&cmd);
        for word in &cmd.words {
            // The synthetic `sh -c` operand command re-presents a word its
            // shell command already owns; the first owner is the real one.
            if seen_cols.contains(&word.col) {
                continue;
            }
            seen_cols.push(word.col);
            for seg in word_segments(line, word, &head) {
                // A segment inside `$( ... )` is seen in the enclosing word and
                // in the inner command, which comes later and owns it.
                match out
                    .iter()
                    .position(|s| (s.start_col, s.end_col) == (seg.start_col, seg.end_col))
                {
                    Some(i) => out[i] = seg,
                    None => out.push(seg),
                }
            }
        }
    }
    out.sort_by_key(|s| s.start_col);
    out
}

/// The verified single-quoted segments of one word.
fn word_segments(line: &str, word: &ShellWord, head: &Option<String>) -> Vec<SingleQuoted> {
    pair_single_quotes(&word.raw)
        .into_iter()
        .filter_map(|(open, close)| {
            segment_at(line, word.col + open, word.col + close + 1, head.clone())
        })
        .collect()
}

/// The segment at these columns, if the bytes of `line` there really are
/// `'content'`.
fn segment_at(
    line: &str,
    start_col: usize,
    end_col: usize,
    head: Option<String>,
) -> Option<SingleQuoted> {
    let text = line.get(start_col.saturating_sub(1)..end_col.saturating_sub(1))?;
    let content = text.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(SingleQuoted {
        start_col,
        end_col,
        content: content.to_string(),
        head,
    })
}

/// Byte offsets `(open, close)` of the plain single-quoted segments in one word.
///
/// Outside quotes and inside double quotes a backslash consumes the next byte
/// (inside double quotes that can over-consume a literal, never a quote that
/// matters here). Inside single quotes nothing is special until the next `'`.
/// `$'…'` is ANSI-C quoting, where `\'` IS an escape: it is walked with escapes
/// and not reported, because it is not the string these rules mean. An
/// unterminated `'` ends the scan -- it is not a segment.
fn pair_single_quotes(raw: &str) -> Vec<(usize, usize)> {
    let b = raw.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut in_double, mut dollar) = (0usize, false, false);
    while let Some(&c) = b.get(i) {
        match c {
            b'\\' => {
                dollar = false;
                i += 2;
            }
            b'"' => {
                in_double = !in_double;
                dollar = false;
                i += 1;
            }
            b'\'' if !in_double => {
                let Some(close) = closing_quote(b, i + 1, dollar) else {
                    break;
                };
                if !dollar {
                    out.push((i, close));
                }
                dollar = false;
                i = close + 1;
            }
            _ => {
                dollar = c == b'$';
                i += 1;
            }
        }
    }
    out
}

/// Offset of the `'` that closes a segment whose content starts at `from`.
fn closing_quote(b: &[u8], from: usize, ansi_c: bool) -> Option<usize> {
    let mut k = from;
    while let Some(&c) = b.get(k) {
        match c {
            b'\\' if ansi_c => k += 2,
            b'\'' => return Some(k),
            _ => k += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(line: &str) -> Vec<String> {
        single_quoted_segments(line)
            .into_iter()
            .map(|s| s.content)
            .collect()
    }

    #[test]
    fn test_QS_335_pairs_quotes_inside_words_not_across_the_line() {
        let line = r#"assert_row 'append one entry' PASS "$TD/append.yaml" 'added=1'"#;
        assert_eq!(contents(line), vec!["append one entry", "added=1"]);
    }

    #[test]
    fn test_QS_335_span_names_the_bytes_it_claims() {
        let line = r#"trap 'rm -rf -- "${TD:?}"' EXIT"#;
        let segs = single_quoted_segments(line);
        assert_eq!(segs.len(), 1);
        assert_eq!(
            &line[segs[0].start_col - 1..segs[0].end_col - 1],
            r#"'rm -rf -- "${TD:?}"'"#
        );
    }

    #[test]
    fn test_QS_335_single_quote_inside_double_quotes_is_literal() {
        assert!(contents(r#"echo "it's $x""#).is_empty());
    }

    #[test]
    fn test_QS_335_ansi_c_quoting_is_not_a_plain_segment() {
        assert!(contents(r#"printf $'it\'s $x'"#).is_empty());
    }

    #[test]
    fn test_QS_335_command_substitution_is_reported_once() {
        assert_eq!(contents(r#"v=$(echo 'a $b')"#), vec!["a $b"]);
    }

    #[test]
    fn test_QS_335_unterminated_quote_yields_nothing() {
        assert!(contents("echo 'never closed $x").is_empty());
    }

    fn heads(line: &str) -> Vec<Option<String>> {
        single_quoted_segments(line)
            .into_iter()
            .map(|s| s.head)
            .collect()
    }

    #[test]
    fn test_QS_526_segment_carries_its_commands_head() {
        assert_eq!(heads("ssh h 'a $X'"), vec![Some("ssh".to_string())]);
        assert_eq!(heads("\techo\t'a'"), vec![Some("echo".to_string())]);
    }

    #[test]
    fn test_QS_526_nested_command_owns_the_segment() {
        assert_eq!(
            heads("ssh h $(echo 'a $X')"),
            vec![Some("echo".to_string())]
        );
        assert_eq!(heads("echo $(ssh h 'a $X')"), vec![Some("ssh".to_string())]);
    }

    #[test]
    fn test_QS_526_script_operand_keeps_the_shell_as_owner() {
        // `sh -c 'echo $X'$Y` also yields a synthetic `echo` command that
        // re-presents the same word; the shell stays the owner.
        assert_eq!(heads("sh -c 'echo $X'$Y"), vec![Some("sh".to_string())]);
    }

    #[test]
    fn test_QS_526_non_literal_head_is_none() {
        assert_eq!(heads("$cmd 'a $X'"), vec![None]);
    }

    #[test]
    fn test_QS_526_closing_quote_returns_the_first_quote_from_the_offset() {
        assert_eq!(closing_quote(b"abc'def'", 0, false), Some(3));
        assert_eq!(closing_quote(b"abc'def'", 4, false), Some(7));
    }

    #[test]
    fn test_QS_526_backslash_does_not_escape_outside_ansi_c() {
        // Bytes: a, backslash, quote. Without ansi-C quoting the quote at 2 closes.
        assert_eq!(closing_quote(b"a\\'", 0, false), Some(2));
    }

    #[test]
    fn test_QS_526_backslash_escapes_the_quote_in_ansi_c() {
        // Bytes: i, t, backslash, quote, s, quote. The escaped quote at 3 is skipped.
        assert_eq!(closing_quote(b"it\\'s'", 0, true), Some(5));
    }

    #[test]
    fn test_QS_526_closing_quote_is_none_without_a_closing_quote() {
        assert_eq!(closing_quote(b"abc", 0, false), None);
        // A trailing backslash in ANSI-C mode skips past the end of the input.
        assert_eq!(closing_quote(b"a\\", 0, true), None);
    }
}
