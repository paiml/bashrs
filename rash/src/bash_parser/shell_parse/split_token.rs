//! A `\` at the end of a line, inside a token such as `$(` or `[[`.
//!
//! The shells join the two lines before they look for tokens. The parser does not,
//! as it keeps every place in the source. So it notes each token that it reads as
//! something else, and `purify` can refuse it.

use super::operand::is_name_char;
use super::*;

pub(super) const SPLIT: &str =
    "a `\\` at the end of a line, inside a token such as `$(`, `${...}` or `[[`";

pub(super) const DROPPED: &str = "a `\\` at the end of a line in backquotes, after a `'`, a `#` \
     or `<<`, where the shells drop it";

/// More words that mean something else at the start of a command.
const OTHER_KEYWORDS: [&str; 2] = ["time", "coproc"];

/// The text of a word on one line.
pub(super) struct Joined {
    text: String,
    /// Where the part begins that is not in `text` yet
    rest: usize,
}

impl Joined {
    pub(super) fn from(start: usize) -> Self {
        Joined {
            text: String::new(),
            rest: start,
        }
    }
}

impl Parser {
    /// At a line continuation in a word that goes on on the next line.
    pub(super) fn join_next_line(&mut self, word: &mut Joined) {
        word.text.push_str(&self.slice(word.rest));
        self.adv(2);
        word.rest = self.i;
    }

    /// At the end of a word that began at `start`: its text on one line.
    pub(super) fn joined_text(&mut self, word: Joined, start: usize, line: usize) -> String {
        if word.rest > start {
            self.note_split_assignment(&self.slice(start), line);
        }
        word.text + &self.slice(word.rest)
    }

    /// How far from here the blanks and line continuations end that begin `n`
    /// characters from here.
    pub(super) fn blanks_end(&self, n: usize) -> usize {
        let mut end = n;
        loop {
            match self.at(end) {
                Some(' ' | '\t') => end += 1,
                Some('\\') if self.at(end + 1) == Some('\n') => end += 2,
                _ => return end,
            }
        }
    }

    /// The character after the line continuations that begin `n` characters from
    /// here. `None` if none begins there.
    pub(super) fn after_continuation(&self, n: usize) -> Option<char> {
        let mut end = n;
        while self.at(end) == Some('\\') && self.at(end + 1) == Some('\n') {
            end += 2;
        }
        self.at(end).filter(|_| end > n)
    }

    /// Whether a line continuation begins `n` characters from here, and the word
    /// before it does not go on after it.
    pub(super) fn continuation_ends_word(&self, n: usize) -> bool {
        let begins = self.at(n) == Some('\\') && self.at(n + 1) == Some('\n');
        let goes_on = |c: char| !c.is_whitespace() && !"|&;()<>".contains(c);
        begins && !self.after_continuation(n).is_some_and(goes_on)
    }

    /// `n` characters from here, a line continuation comes before one of these.
    pub(super) fn note_split(&mut self, n: usize, before: impl Fn(char) -> bool) {
        if self.after_continuation(n).is_some_and(before) {
            self.note(SPLIT);
        }
    }

    /// At a `$` with a line continuation after it.
    pub(super) fn note_split_dollar(&mut self, in_dq: bool) {
        self.note_split(1, |c| match c {
            '\'' | '"' => !in_dq,
            '(' | '{' | '[' | '@' | '*' | '#' | '?' | '-' | '$' | '!' => true,
            c => is_name_char(c),
        });
    }

    /// The first word of a command, if it is a keyword.
    pub(super) fn note_split_keyword(&mut self, first: &Word) {
        let split = first.span.end - first.span.start > first.text.chars().count();
        let word = first.text.as_str();
        let lists: [&[&str]; 3] = [&COMPOUND_WORDS, &CLOSERS, &OTHER_KEYWORDS];
        if split && lists.iter().any(|list| list.contains(&word)) {
            self.note_split_at(first.line);
        }
    }

    /// A word that is an assignment, such as `x+=1`, but was not read as one.
    fn note_split_assignment(&mut self, word: &str, line: usize) {
        let Some((target, _)) = word.split_once('=') else {
            return;
        };
        let Some(joined) = joined(target) else {
            return;
        };
        let name = joined.strip_suffix('+').unwrap_or(&joined);
        if is_name(name) || name.ends_with(']') {
            self.note_split_at(line);
        }
    }

    pub(super) fn note_split_at(&mut self, line: usize) {
        self.bash_only.push(BashOnly { line, what: SPLIT });
    }
}

/// Whether a line continuation in backquotes may be in `'...'`, a comment or a
/// here-document. The shells drop it there too, and in `$(...)` they would not.
pub(super) fn drops_text(command: &str) -> bool {
    let (mut quoted, mut comment, mut here_document) = (false, false, false);
    let mut before = '\n';
    for c in command.chars() {
        match c {
            '\'' => quoted = !quoted,
            '#' => comment |= before.is_whitespace() || ";&|()".contains(before),
            '<' => here_document |= before == '<',
            '\n' if before == '\\' && (quoted || comment || here_document) => return true,
            '\n' => comment = false,
            _ => {}
        }
        before = c;
    }
    false
}

/// The text on one line, if it has line continuations.
fn joined(text: &str) -> Option<String> {
    let joined = text.replace("\\\n", "");
    (joined.len() < text.len()).then_some(joined)
}
