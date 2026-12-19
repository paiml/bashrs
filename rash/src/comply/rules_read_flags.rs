/// Options of `read` that take an argument. The argument is the rest of the
/// word the letter sits in, or else the next word.
const READ_ARG_LETTERS: &str = "adinNptu";

/// SC2162: read without -r flag. Only the words of the `read` command itself
/// are judged: the command ends at the first `;`, `|` or `&` outside quotes.
fn is_read_without_r(trimmed: &str) -> bool {
    let start = if trimmed.starts_with("read ") {
        0
    } else if let Some(pos) = trimmed.find("| read ") {
        pos + 2
    } else {
        return false;
    };
    let rest = &trimmed[start..];
    !read_has_r_flag(&quoted_words(&rest[..command_end(rest)]))
}

/// True when an option word of `read` carries the `r` flag. Letters are walked
/// left to right; an argument-taking letter ends the walk, and when nothing
/// follows it in its word, the next word is its argument and is skipped.
fn read_has_r_flag(words: &[&str]) -> bool {
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let (has_r, arg_in_next) = scan_option_word(word);
        if has_r {
            return true;
        }
        if arg_in_next {
            words.next();
        }
    }
    false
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

/// Splits a simple command into words. Whitespace inside quotes does not split.
fn quoted_words(s: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut quote: Option<char> = None;
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if quote.is_none() && c.is_whitespace() {
            words.extend(start.take().map(|b| &s[b..i]));
            continue;
        }
        start.get_or_insert(i);
        quote = toggle_quote(quote, c);
    }
    words.extend(start.map(|b| &s[b..]));
    words
}

/// Byte index where the simple command at the start of `s` ends: the first
/// `;`, `|` or `&` outside single or double quotes, or a `#` that starts a
/// word. `s.len()` when none is found.
fn command_end(s: &str) -> usize {
    let mut quote: Option<char> = None;
    let mut word_start = true;
    for (i, c) in s.char_indices() {
        if quote.is_none() && (matches!(c, ';' | '|' | '&') || (c == '#' && word_start)) {
            return i;
        }
        quote = toggle_quote(quote, c);
        word_start = c.is_whitespace();
    }
    s.len()
}

/// The quote still open after reading `c`, given the quote open before it.
fn toggle_quote(quote: Option<char>, c: char) -> Option<char> {
    match quote {
        Some(q) if c == q => None,
        Some(q) => Some(q),
        None if c == '\'' || c == '"' => Some(c),
        None => None,
    }
}
