/// Options of `read` that take an argument. The argument is the rest of the
/// word the letter sits in, or else the next word.
const READ_ARG_LETTERS: &str = "adinNptu";

/// SC2162: read without -r flag. Each simple command of the line ends at an
/// unquoted `;`, `|` or `&`. A `read` command is judged when it starts the
/// line or directly follows a `|`.
fn is_read_without_r(trimmed: &str) -> bool {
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

/// True when the options of a `read` command (its first word) carry the `r`
/// flag. The options end at the first operand or at `--`.
fn read_has_r_flag(words: &[&str]) -> bool {
    let mut words = words.iter().skip(1);
    while let Some(word) = words.next() {
        let Some((r, takes_next)) = read_word(word) else {
            return false;
        };
        if r {
            return true;
        }
        if takes_next {
            words.next();
        }
    }
    false
}

/// One word after `read`: None ends the options; otherwise the word sets the
/// r flag, and the next word is its operand.
fn read_word(word: &str) -> Option<(bool, bool)> {
    if is_redirection(word) {
        Some((false, redirect_takes_next(word)))
    } else if word == "--" || word.len() < 2 || !word.starts_with('-') {
        None
    } else {
        Some(scan_option_word(word))
    }
}

/// A redirection word: an optional fd number, then `<` or `>`.
fn is_redirection(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with(['<', '>'])
}

/// The operator stands alone (`>`, `<&`, ...), so its target is the next word.
fn redirect_takes_next(word: &str) -> bool {
    word.trim_start_matches(|c: char| c.is_ascii_digit())
        .chars()
        .all(|c| matches!(c, '<' | '>' | '&'))
}

/// Walks the letters of one single-dash word. Returns (has r, the next word
/// is this letter's argument). Other words return (false, false).
fn scan_option_word(word: &str) -> (bool, bool) {
    let Some(letters) = word.strip_prefix('-').filter(|l| !l.starts_with('-')) else {
        return (false, false);
    };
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

/// Quote and escape state of a line: the open quote, and whether the last
/// character was a backslash.
type Lex = (Option<char>, bool);

/// True outside quotes and not right after a backslash.
fn is_plain((quote, escaped): Lex) -> bool {
    quote.is_none() && !escaped
}

/// The state after reading `c`. A backslash escapes the next character,
/// except inside single quotes.
fn step((quote, escaped): Lex, c: char) -> Lex {
    if escaped {
        return (quote, false);
    }
    let next = match quote {
        Some(q) if c == q => None,
        Some(q) => Some(q),
        None if c == '\'' || c == '"' => Some(c),
        None => None,
    };
    (next, c == '\\' && quote != Some('\''))
}

/// Splits a simple command into words. Quoted or escaped whitespace does not
/// split.
fn quoted_words(s: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut lex: Lex = (None, false);
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if is_plain(lex) && c.is_whitespace() {
            words.extend(start.take().map(|b| &s[b..i]));
        } else {
            start.get_or_insert(i);
        }
        lex = step(lex, c);
    }
    words.extend(start.map(|b| &s[b..]));
    words
}

/// Byte index where the simple command at the start of `s` ends: the first
/// unquoted, unescaped `;`, `|` or `&`, or a `#` that starts a word. `s.len()`
/// when none is found.
fn command_end(s: &str) -> usize {
    let mut lex: Lex = (None, false);
    let mut word_start = true;
    for (i, c) in s.char_indices() {
        if is_plain(lex) && (matches!(c, ';' | '|' | '&') || (c == '#' && word_start)) {
            return i;
        }
        word_start = is_plain(lex) && c.is_whitespace();
        lex = step(lex, c);
    }
    s.len()
}
