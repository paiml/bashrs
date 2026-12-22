//! Shell words, read from the source text (bashrs#1357).
//!
//! Tokens carry decoded text: they do not say how it was quoted or whether it
//! touched the token before it. This module reads a word straight from the
//! source, so every part keeps its quoting and its place.

/// One part of a word. Adjacent parts form a single argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WordPart {
    /// Unquoted text without escapes
    Bare(String),
    /// Unquoted text holding a backslash escape, as written
    Escaped(String),
    /// Text between single quotes
    Single(String),
    /// Text between double quotes, as written (escapes are not decoded)
    Double(String),
    /// `$'...'`, as written between the quotes
    AnsiC(String),
    /// An unquoted `$name`, `${...}`, `$(...)`, `$((...))` or `` `...` ``
    Expansion(String),
}

/// Does `ch` end an unquoted word?
fn ends_word(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '<' | '>' | '(' | ')')
}

/// Read the word at `start`. Returns its parts and the index after it, or
/// `None` when no word starts there or a quote or bracket is never closed.
pub(crate) fn read_word(source: &[char], start: usize) -> Option<(Vec<WordPart>, usize)> {
    let mut parts = Vec::new();
    let mut at = start;
    while let Some(&ch) = source.get(at).filter(|c| !ends_word(**c)) {
        let (part, end) = read_part(source, at, ch)?;
        parts.push(part);
        at = end;
    }
    (at > start).then_some((parts, at))
}

fn read_part(source: &[char], at: usize, ch: char) -> Option<(WordPart, usize)> {
    match ch {
        '\'' => {
            let end = find(source, at + 1, '\'')?;
            Some((WordPart::Single(text(source, at + 1, end)), end + 1))
        }
        '"' => {
            let end = end_of_double(source, at + 1)?;
            Some((WordPart::Double(text(source, at + 1, end)), end + 1))
        }
        '`' => {
            let end = end_of_escaped(source, at + 1, '`')?;
            Some((WordPart::Expansion(text(source, at, end + 1)), end + 1))
        }
        '$' if source.get(at + 1) == Some(&'\'') => {
            let end = end_of_escaped(source, at + 2, '\'')?;
            Some((WordPart::AnsiC(text(source, at + 2, end)), end + 1))
        }
        '$' => {
            let end = end_of_expansion(source, at)?;
            let raw = text(source, at, end);
            let part = if raw == "$" {
                WordPart::Escaped("\\$".to_string())
            } else {
                WordPart::Expansion(raw)
            };
            Some((part, end))
        }
        _ => read_bare(source, at),
    }
}

fn read_bare(source: &[char], start: usize) -> Option<(WordPart, usize)> {
    let mut at = start;
    let mut escaped = false;
    while let Some(&ch) = source.get(at) {
        if ch == '\\' {
            source.get(at + 1)?;
            escaped = true;
            at += 2;
        } else if ends_word(ch) || matches!(ch, '\'' | '"' | '`' | '$') {
            break;
        } else {
            at += 1;
        }
    }
    let raw = text(source, start, at);
    let part = if escaped {
        WordPart::Escaped(raw)
    } else {
        WordPart::Bare(raw)
    };
    Some((part, at))
}

fn text(source: &[char], from: usize, to: usize) -> String {
    source[from..to].iter().collect()
}

fn find(source: &[char], from: usize, wanted: char) -> Option<usize> {
    (from..source.len()).find(|&i| source[i] == wanted)
}

/// Index of the closing `quote`, where a backslash protects the next character
fn end_of_escaped(source: &[char], from: usize, quote: char) -> Option<usize> {
    let mut at = from;
    while let Some(&ch) = source.get(at) {
        match ch {
            '\\' => at += 2,
            c if c == quote => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// Index of the `"` that closes a double-quoted string
fn end_of_double(source: &[char], from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(&ch) = source.get(at) {
        at = match ch {
            '"' => return Some(at),
            '\\' => at + 2,
            '`' => end_of_escaped(source, at + 1, '`')? + 1,
            '$' => end_of_expansion(source, at)?,
            _ => at + 1,
        };
    }
    None
}

/// Index after the expansion whose `$` is at `at`. A lone `$` is one character.
fn end_of_expansion(source: &[char], at: usize) -> Option<usize> {
    match source.get(at + 1) {
        Some('(') => end_of_bracket(source, at + 2, '(', ')'),
        Some('{') => end_of_bracket(source, at + 2, '{', '}'),
        Some(c) if c.is_ascii_alphabetic() || *c == '_' => {
            let name = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
            Some(at + 1 + source[at + 1..].iter().take_while(|c| name(c)).count())
        }
        Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(*c) => Some(at + 2),
        _ => Some(at + 1),
    }
}

/// Index after the `close` that matches an `open` already read
fn end_of_bracket(source: &[char], from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 1;
    let mut at = from;
    while let Some(&ch) = source.get(at) {
        at = match ch {
            '\\' => at + 2,
            '\'' => find(source, at + 1, '\'')? + 1,
            '"' => end_of_double(source, at + 1)? + 1,
            '`' => end_of_escaped(source, at + 1, '`')? + 1,
            _ => at + 1,
        };
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
        }
        if depth == 0 {
            return Some(at);
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{read_word, WordPart::*};

    fn word(source: &str) -> Option<(Vec<super::WordPart>, String)> {
        let chars: Vec<char> = source.chars().collect();
        read_word(&chars, 0).map(|(parts, end)| (parts, chars[end..].iter().collect()))
    }

    fn s(text: &str) -> String {
        text.to_string()
    }

    #[test]
    fn test_1357_word_adjacent_parts_stay_together() {
        let (parts, rest) = word(r#"a"$x b"'$y'\ z$v rest"#).unwrap();
        assert_eq!(
            parts,
            [
                Bare(s("a")),
                Double(s("$x b")),
                Single(s("$y")),
                Escaped(s(r"\ z")),
                Expansion(s("$v")),
            ]
        );
        assert_eq!(rest, " rest");
    }

    #[test]
    fn test_1357_word_nested_quotes_do_not_end_it() {
        for source in [
            r#""$(printf '%s' "a )" ")")""#,
            r#""${x:-"a}"}""#,
            r#""`echo "a b"`""#,
            r"$(echo ')')",
            r#""a\"b""#,
        ] {
            let (parts, rest) = word(source).unwrap();
            assert_eq!((parts.len(), rest.as_str()), (1, ""), "{source}");
        }
    }

    #[test]
    fn test_1357_word_ends_at_operators_and_blanks() {
        for (source, rest) in [("a;b", ";b"), ("a>b", ">b"), ("a)b", ")b"), ("a\tb", "\tb")] {
            assert_eq!(word(source).unwrap(), (vec![Bare(s("a"))], s(rest)));
        }
        assert_eq!(word("a#b=c").unwrap().0, [Bare(s("a#b=c"))]);
        assert_eq!(word(" a"), None);
        assert_eq!(word(""), None);
    }

    #[test]
    fn test_1357_word_special_forms() {
        assert_eq!(word(r"$'a\'b'").unwrap().0, [AnsiC(s(r"a\'b"))]);
        assert_eq!(word("$1a").unwrap().0, [Expansion(s("$1")), Bare(s("a"))]);
        assert_eq!(word("$").unwrap().0, [Escaped(s(r"\$"))]);
        assert_eq!(word("''").unwrap().0, [Single(s(""))]);
    }

    #[test]
    fn test_1357_word_unclosed_is_not_a_word() {
        for source in ["'a", "\"a", "`a", "$(a", "${a", "a\\", "\"$(a\"", "$'a\\"] {
            assert_eq!(word(source), None, "{source}");
        }
    }
}
