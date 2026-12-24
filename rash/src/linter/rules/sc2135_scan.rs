//! Reads one line for SC2135: is every keyword on it in its place?
//!
//! Words that are not keywords are skipped. Whatever the scanner does not know
//! makes it answer "no", and the caller then reports the line as it always did.

use super::quoted;

/// What the line has opened and not closed yet. `Loop` waits for its `do`, and
/// `If` (or `elif`) for its `then`.
#[derive(Clone, Copy)]
enum Open {
    Loop,
    Do,
    If,
    Then,
    Else,
}

/// What stands before the next word.
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// An opener or an operator: a command must follow.
    Need,
    /// `;` after a command: a command or a closing keyword may follow.
    Sep,
    Word,
    Closed,
}

struct Scan {
    open: Vec<Open>,
    at: At,
}

/// True when `line` holds only whole statements, so that each `then` on it
/// follows its own `if` or `elif`. False when unsure.
pub(super) fn balanced(line: &str) -> bool {
    let (open, at, mut rest) = (Vec::new(), At::Need, line);
    let mut scan = Scan { open, at };
    // After a line that ends in `|`, bash refuses a `!`.
    if line.trim_start().starts_with('!') {
        return false;
    }
    while !rest.is_empty() {
        match scan.step(rest) {
            Some(len) => rest = &rest[len..],
            None => return false,
        }
    }
    scan.open.is_empty() && scan.at != At::Need
}

impl Scan {
    fn step(&mut self, rest: &str) -> Option<usize> {
        if rest.starts_with([' ', '\t']) {
            return Some(1);
        }
        if !rest.starts_with([';', '|', '&']) {
            let (len, plain) = word(rest)?;
            self.word(if plain { &rest[..len] } else { "" })?;
            return Some(len);
        }
        if matches!(self.at, At::Need | At::Sep) {
            return None;
        }
        self.at = At::Need;
        if rest.starts_with(';') {
            self.at = At::Sep;
            return Some(1);
        }
        if ["&&", "||"].iter().any(|op| rest.starts_with(op)) {
            return Some(2);
        }
        // Bash refuses `a | ! b`, unlike `a && ! b`.
        let next = rest.strip_prefix('|')?.trim_start_matches([' ', '\t']);
        (!next.starts_with('!')).then_some(1)
    }

    fn word(&mut self, word: &str) -> Option<()> {
        let before = std::mem::replace(&mut self.at, At::Word);
        match (before, word) {
            (At::Closed, _) | (At::Word, "then") => return None,
            (At::Word, _) => {}
            (_, "if") => self.opens(Open::If),
            (_, "while" | "until") => self.opens(Open::Loop),
            (_, "!") => self.at = At::Need,
            (At::Sep, "then" | "do" | "elif" | "else" | "fi" | "done") => self.closes(word)?,
            (_, w) if super::RESERVED.contains(&w) => return None,
            _ => {}
        }
        Some(())
    }

    fn opens(&mut self, what: Open) {
        self.open.push(what);
        self.at = At::Need;
    }

    fn closes(&mut self, word: &str) -> Option<()> {
        self.at = At::Closed;
        match (self.open.pop()?, word) {
            (Open::Loop, "do") => self.opens(Open::Do),
            (Open::If, "then") => self.opens(Open::Then),
            (Open::Then, "elif") => self.opens(Open::If),
            (Open::Then, "else") => self.opens(Open::Else),
            (Open::Then | Open::Else, "fi") | (Open::Do, "done") => {}
            _ => return None,
        }
        Some(())
    }
}

/// Length of the word that `text` starts with, and whether it is plain text,
/// the only kind that can be a keyword.
fn word(text: &str) -> Option<(usize, bool)> {
    let (mut len, mut plain) = (0, true);
    while let Some(c) = text[len..].chars().next() {
        match c {
            ' ' | '\t' | ';' | '&' | '|' => break,
            '(' | ')' | '<' | '>' | '`' | '\\' => return None,
            '#' if len == 0 => return None,
            '[' if len > 0 => return None, // `a[` opens a subscript
            '\'' | '"' | '$' => {
                len += opaque(&text[len..])?;
                plain = false;
            }
            c if c.is_ascii_control() => return None,
            c => len += c.len_utf8(),
        }
    }
    Some((len, plain))
}

/// Length of the quoted string or the `$` that `text` starts with. A string that
/// holds a keyword of this rule is not read.
fn opaque(text: &str) -> Option<usize> {
    if let Some(rest) = text.strip_prefix('$') {
        let known = !rest.starts_with(['(', '[', '{', '\'', '"']);
        return known.then_some(1);
    }
    let end = quoted(text, 0)?;
    let mut words = text[..end].split(|c: char| !(c.is_alphanumeric() || c == '_'));
    (!words.any(|w| matches!(w, "then" | "while" | "for"))).then_some(end)
}
