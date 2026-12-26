//! Shell and non-shell recipe quoting/comment state helpers for Makefile line comparison.
//! Scope: lightweight lexical scanner (`#`/`'`/`"`/triple-quoted). Out of scope: multi-backslash/backtick
//! unescaping (`\$`, `\\'`, `\\"`, `\\\"`, `` \` `` in comments), unparenthesized `case` in `$(...)`,
//! `<(...)`/`>(...)`, unbalanced Make `$(...)` quotes, non-shell regexes/f-strings; `one_word`
//! conservatively joins `)2>` and `a)word` to avoid POSIX syntax errors.

/// Where a shell command is cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Command,
    /// In `$(…)`, `((…))`, `$((…))`, or backquotes (not in quotes there).
    Nested,
    /// In `'…'`, `"…"`, `$'…'` (`Quoted('$')`), or `${…}` (`Quoted('{')`).
    Quoted(char),
    Comment,
}
/// `foo\` and `bar` are the word `foobar`, and split multi-char operators (`&&`, `||`, `>&`, …) stay joined.
pub(super) fn one_word(text: &str, rest: &str) -> bool {
    let (Some(a), Some(b)) = (text.chars().next_back(), rest.chars().next()) else {
        return false;
    };
    (!ends_a_word(a) && !ends_a_word(b))
        || (a == ')' && !ends_a_word(b))
        || (ends_a_word(a) && (!ends_a_word(b) || matches!(a, ' ' | '\t')) && ends_escaped(text, a))
        || (text.ends_with("<<") && !text.ends_with("<<<") && b == '-')
        || (matches!(b, '<' | '>') && ends_with_io_number(text))
        || matches!(
            (a, b),
            ('&', '&' | '>')
                | ('|', '|' | '&')
                | (';', ';' | '&')
                | ('(' | '$' | '=', '(')
                | (')', ')')
                | ('>', '&' | '|' | '>' | '(')
                | ('<', '&' | '<' | '>' | '(')
        )
}

fn ends_escaped(text: &str, a: char) -> bool {
    let p = &text[..text.len() - a.len_utf8()];
    (p.len() - p.trim_end_matches('\\').len()) % 2 == 1
}
fn ends_with_io_number(text: &str) -> bool {
    let t = text.trim_start_matches(['\t', ' ', '@', '-', '+']);
    let tail = t.rsplit(ends_a_word).next().unwrap_or("");
    !tail.is_empty() && tail.bytes().all(|x| x.is_ascii_digit())
}
pub(super) fn ends_a_word(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n') || ";&|()<>".contains(c)
}
/// Does a non-sh recipe line end inside a `#` comment outside `'…'`, `"…"`, `'''…'''`, or `"""…"""`?
pub(super) fn ends_in_non_shell_comment(text: &str) -> bool {
    let bytes = text.as_bytes();
    let (mut i, mut quote, mut escaped, mut comment) = (0, None::<(u8, bool)>, false, false);
    while i < bytes.len() {
        let b = bytes[i];
        let mut step = 1;
        if comment {
            comment = b != b'\n';
        } else if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if let Some((q, triple)) = quote {
            step = advance_in_quote(bytes, i, q, triple, &mut quote);
        } else if b == b'\'' || b == b'"' {
            let triple = bytes[i..].starts_with(&[b, b, b]);
            quote = Some((b, triple));
            step = if triple { 3 } else { 1 };
        } else {
            comment = b == b'#';
        }
        i += step;
    }
    comment
}
fn advance_in_quote(
    bytes: &[u8],
    i: usize,
    q: u8,
    triple: bool,
    quote: &mut Option<(u8, bool)>,
) -> usize {
    if triple && bytes[i..].starts_with(&[q, q, q]) {
        *quote = None;
        return 3;
    }
    if !triple && bytes[i] == q {
        *quote = None;
    }
    1
}
pub(super) fn scanner_state(text: &str) -> (Vec<char>, bool, bool, char) {
    let (mut open, mut comment, mut escaped, mut before) = (Vec::new(), false, false, ' ');
    for c in text.trim_start_matches(['\t', ' ', '@', '-', '+']).chars() {
        if comment {
            handle_comment(&mut open, &mut comment, &mut before, c);
        } else if escaped {
            escaped = false;
            handle_escaped(&mut open, &mut before, c);
        } else {
            before = step_plain(&mut open, before, c, &mut escaped, &mut comment);
        }
    }
    (open, comment, escaped, before)
}
pub(super) fn state_at_the_end(text: &str) -> State {
    let (open, comment, _, _) = scanner_state(text);
    match open.last() {
        _ if comment => State::Comment,
        Some(quote) if is_quote(Some(quote)) => State::Quoted(*quote),
        Some(_) => State::Nested,
        None => State::Command,
    }
}
pub(super) fn step_plain(
    open: &mut Vec<char>,
    before: char,
    c: char,
    escaped: &mut bool,
    comment: &mut bool,
) -> char {
    *escaped = c == '\\' && open.last() != Some(&'\'');
    *comment = c == '#' && ends_a_word(before) && !is_quote(open.last());
    let (closed_subst, prev_len) = (c == ')' && open.last() == Some(&'('), open.len());
    open_or_close(open, before, c);
    match (*escaped, closed_subst, c == '`' && open.len() > prev_len) {
        (true, _, _) => before,
        (_, true, _) => 'a',
        (_, _, true) => ' ',
        _ => c,
    }
}

pub(super) fn handle_comment(open: &mut Vec<char>, comment: &mut bool, before: &mut char, c: char) {
    if c == '`' && open.last() == Some(&'`') {
        open.pop();
        *comment = false;
        *before = 'a';
    } else {
        *comment = c != '\n';
        *before = c;
    }
}
pub(super) fn handle_escaped(open: &mut Vec<char>, before: &mut char, c: char) {
    if c == '"' && backtick_in_double_quotes(open) {
        open_or_close(open, *before, '"');
        *before = '"';
    } else if c != '\n' {
        *before = 'a';
    }
}

fn backtick_in_double_quotes(open: &[char]) -> bool {
    let Some(bt) = open.iter().rposition(|&ch| ch == '`') else {
        return false;
    };
    !open[bt + 1..].iter().any(|&ch| matches!(ch, '\'' | '$')) && in_double_quotes(&open[..bt])
}
pub(super) fn is_quote(open: Option<&char>) -> bool {
    matches!(open, Some('"' | '\'' | '$' | '{'))
}

pub(super) fn open_or_close(open: &mut Vec<char>, before: char, c: char) {
    match (open.last(), c) {
        (Some('\'' | '$'), '\'')
        | (Some('"'), '"')
        | (Some('`'), '`')
        | (Some('(' | 'S' | 'A'), ')')
        | (Some('{'), '}') => {
            open.pop();
        }
        (Some('\'' | '$'), _) | (Some('"'), '\'') => {}
        (Some('{'), '\'') if in_double_quotes(open) => {}
        (_, '\'') if before == '$' => open.push('$'),
        (_, '"' | '\'' | '`') => open.push(c),
        (_, '(' | '{') if before == '$' => open.push(c),
        (Some('A'), '(') => open.push('A'),
        (_, '(') if before == '(' && !is_quote(open.last()) => {
            if !matches!(open.last(), Some('(' | 'S')) {
                open.push('A');
            }
            open.push('A');
        }
        (Some('(' | 'S'), '(') => open.push('S'),
        _ => {}
    }
}

fn in_double_quotes(open: &[char]) -> bool {
    open.iter()
        .rev()
        .find(|&&ch| matches!(ch, '"' | '(' | 'S' | '`' | 'A'))
        == Some(&'"')
}
pub(super) fn is_whole(text: &str) -> bool {
    state_at_the_end(text) == State::Command
}
#[cfg(test)]
#[path = "lost_lines_shell_tests.rs"]
mod tests;
