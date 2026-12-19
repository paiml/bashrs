/// Options of `read` that take an argument. The argument is the rest of the
/// word the letter sits in, or else the next word.
const READ_ARG_LETTERS: &str = "adinNptu";

/// SC2162 entry point. A line with a backtick, backslash, `<`, `>`, `$'` or
/// `$(`, or with a quote still open at its end, gets the whole-line check
/// (`is_read_without_r`). Every other line gets the per-command check.
fn read_lacks_r(trimmed: &str) -> bool {
    let whole_line = trimmed.contains(['`', '\\', '<', '>'])
        || trimmed.contains("$'")
        || trimmed.contains("$(")
        || quote_open_at_end(trimmed);
    if whole_line {
        is_read_without_r(trimmed)
    } else {
        read_command_lacks_r(trimmed)
    }
}

/// Judges each simple command of a line. A command ends at an unquoted `;`,
/// `|` or `&`. A `read` command is judged when it starts the line or directly
/// follows a `|`.
fn read_command_lacks_r(trimmed: &str) -> bool {
    let mut rest = trimmed;
    let mut judged = true;
    loop {
        let end = command_end(rest);
        let command = rest[..end].trim_start();
        if judged && command.starts_with("read ") && !read_has_r_flag(&quoted_words(command)) {
            return true;
        }
        let sep = rest[end..].chars().next();
        if !matches!(sep, Some(';' | '|' | '&')) {
            return false;
        }
        judged = sep == Some('|');
        rest = &rest[end + 1..];
        if judged {
            rest = rest.strip_prefix('&').unwrap_or(rest);
        }
    }
}

/// True when the options of a `read` command carry the `r` flag. The options
/// end at the first operand or at `--`.
fn read_has_r_flag(words: &[&str]) -> bool {
    let mut words = words.iter().skip(1);
    while let Some(word) = words.next() {
        let Some(letters) = word
            .strip_prefix('-')
            .filter(|l| !l.is_empty() && !l.starts_with('-'))
        else {
            return false;
        };
        let (r, takes_next) = scan_letters(letters);
        if r {
            return true;
        }
        if takes_next {
            words.next();
        }
    }
    false
}

/// Walks the letters of one option word. Returns (has r, the next word is the
/// operand of the letter that ends this word). A letter that takes an argument
/// ends this word's letters; the walk goes on with the next word.
fn scan_letters(letters: &str) -> (bool, bool) {
    for (i, c) in letters.char_indices() {
        if c == 'r' {
            return (true, false);
        }
        if READ_ARG_LETTERS.contains(c) {
            return (false, i + c.len_utf8() == letters.len());
        }
    }
    (false, false)
}

/// The quote still open after reading `c`, given the open quote before it.
fn step(quote: Option<char>, c: char) -> Option<char> {
    match quote {
        None if c == '\'' || c == '"' => Some(c),
        Some(q) if q != c => Some(q),
        _ => None,
    }
}

/// True when a quote is still open at the end of the line.
fn quote_open_at_end(s: &str) -> bool {
    s.chars().fold(None, step).is_some()
}

/// Splits a simple command into words. Whitespace inside quotes does not split.
fn quoted_words(s: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut quote = None;
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if quote.is_none() && c.is_whitespace() {
            words.extend(start.take().map(|b| &s[b..i]));
        } else {
            start.get_or_insert(i);
        }
        quote = step(quote, c);
    }
    words.extend(start.map(|b| &s[b..]));
    words
}

/// Byte index where the simple command at the start of `s` ends: the first
/// unquoted `;`, `|` or `&`, or a `#` that starts a word. `s.len()` when none
/// is found.
fn command_end(s: &str) -> usize {
    let mut quote = None;
    let mut word_start = true;
    for (i, c) in s.char_indices() {
        if quote.is_none() && (matches!(c, ';' | '|' | '&') || (c == '#' && word_start)) {
            return i;
        }
        word_start = quote.is_none() && c.is_whitespace();
        quote = step(quote, c);
    }
    s.len()
}
