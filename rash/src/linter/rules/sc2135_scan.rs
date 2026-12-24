//! Reads one line for SC2135: is every keyword on it in its place?
//!
//! Words that are not keywords are skipped. Whatever the scanner does not know
//! makes it answer "no", and the caller then reports the line as it always did.

use super::{is_name, quoted};

/// What the line has opened and not closed yet. `Loop` and `For` wait for their
/// `do`, `If` (or `elif`) for its `then`, and `Command` (`$(`) for its `)`.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Loop,
    For,
    Command,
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
    /// The name after `for`, then its `in`.
    Name,
    In,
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
        match rest.as_bytes()[0] {
            b';' | b'|' | b'&' => self.separator(rest),
            b'<' | b'>' => self.redirect(rest),
            b')' if self.at != At::Need && self.open.pop() == Some(Open::Command) => {
                self.at = At::Word;
                Some(1)
            }
            b'$' if rest.starts_with("$(") && !rest.starts_with("$((") => {
                self.word("")?;
                self.opens(Open::Command);
                Some(2)
            }
            _ => {
                // The digits in `2>x` belong to the redirect.
                let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                if tail.len() < rest.len() && tail.starts_with(['<', '>']) {
                    return self.redirect(tail).map(|len| rest.len() - tail.len() + len);
                }
                let (len, plain) = word(rest)?;
                self.word(if plain { &rest[..len] } else { "" })?;
                (len > 0).then_some(len)
            }
        }
    }

    /// Reads a redirect and its file. After `fi` or `done` nothing else may follow.
    fn redirect(&mut self, rest: &str) -> Option<usize> {
        if rest.starts_with("<<") || self.open.last() == Some(&Open::For) {
            return None;
        }
        let ops = [">>", ">&", ">|", "<&", ">", "<"];
        let file = ops.iter().find_map(|op| rest.strip_prefix(op))?;
        let file = file.trim_start_matches([' ', '\t']);
        let (len, _) = word(file)?;
        // In `> 2>x` the 2 belongs to the second redirect.
        if file[len..].starts_with(['<', '>']) {
            return None;
        }
        if self.at != At::Closed {
            self.at = At::Word;
        }
        (len > 0).then_some(rest.len() - file.len() + len)
    }

    fn separator(&mut self, rest: &str) -> Option<usize> {
        let list = self.open.last() == Some(&Open::For) && !rest.starts_with(';');
        if list || !matches!(self.at, At::Word | At::Closed) {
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
        if before == At::Sep && self.open.last() == Some(&Open::For) && word != "do" {
            return None;
        }
        match (before, word) {
            (At::Closed, _) | (At::Word, "then") => return None,
            (At::Word, _) => {}
            (At::Name, w) if is_name(w) => self.at = At::In,
            (At::Name, _) => return None,
            (At::In, w) => return (w == "in").then_some(()),
            (_, "for") => {
                self.open.push(Open::For);
                self.at = At::Name;
            }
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
            (Open::Loop | Open::For, "do") => self.opens(Open::Do),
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
/// the only kind that can be a keyword. A `$(` ends it.
fn word(text: &str) -> Option<(usize, bool)> {
    if text.starts_with('#') {
        return None;
    }
    let (mut len, mut plain) = (0, true);
    while let Some(c) = text[len..].chars().next() {
        match c {
            ' ' | '\t' | ';' | '&' | '|' | '<' | '>' | ')' => break,
            '$' if text[len..].starts_with("$(") => return Some((len, false)),
            '[' if len > 0 => return None, // `a[` opens a subscript
            '\'' | '"' | '$' => {
                len += opaque(&text[len..])?;
                plain = false;
            }
            '(' | '`' | '\\' | '\0'..='\x1f' | '\x7f' => return None,
            c => len += c.len_utf8(),
        }
    }
    Some((len, plain))
}

/// Length of the quoted string or the `$` that `text` starts with. A string that
/// holds a keyword of this rule is not read.
fn opaque(text: &str) -> Option<usize> {
    if let Some(text) = text.strip_prefix("$'") {
        // In `$'..'` a `\` keeps the next character out of the search.
        let mut escaped = false;
        let end = text.bytes().position(|b| {
            let ends = b == b'\'' && !escaped;
            escaped = b == b'\\' && !escaped;
            ends
        })?;
        return (!has_keyword(&text[..end])).then_some(end + 3);
    }
    if text.starts_with("$$") {
        return Some(2);
    }
    if let Some(rest) = text.strip_prefix('$') {
        let known = !rest.starts_with(['(', '[', '{', '\'', '"']);
        return known.then_some(1);
    }
    let end = quoted(text, 0)?;
    (!has_keyword(&text[..end])).then_some(end)
}

fn has_keyword(text: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| matches!(w, "then" | "while" | "for"))
}
