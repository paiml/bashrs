//! The text inside `${...}`.
//!
//! Where bash and sh read it differently, the parser follows the shell that the
//! script is for. What it cannot follow is noted, so that `purify` can refuse it.

#[cfg(test)]
#[path = "operand_tests.rs"]
mod tests;

use super::*;

/// What kind of text `read_dq` reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Text {
    /// Between double quotes.
    Quoted,
    /// Between double quotes that stand in a quoted `${...}`. bash drops these
    /// quotes before it reads the text.
    QuotedInside,
    HereDocument,
}

/// The text after `${name`, up to the `}`.
struct Operand {
    first_line: usize,
    /// Whether quotes work in it. They do in an unquoted `${...}`, and always
    /// in a `#` or `%` pattern.
    quotes_count: bool,
    /// Where the `'` is that ends the pair being read. Quotes that do not count
    /// still hide a `}` from bash.
    pair_end: Option<usize>,
    inner: Vec<Part>,
}

const PAIR: &str = "a `'` in a quoted `${...}`, which sh reads differently";
const LONGER_NAME: &str = "a name next to a quote in a quoted `${...}`, which sh reads differently";
const BACKSLASH: &str =
    "a backslash in backquotes, in quotes in a quoted `${...}`, which bash drops";
pub(super) const OLD_ARITHMETIC: &str = "the old arithmetic `$[...]`";
const PROCESS: &str = "a process substitution in `${...}`";
const HERE_DOCUMENT_PATTERN: &str =
    "a `$'...'` pattern in a here-document, which bash versions read differently";

impl Parser {
    /// A backquote between double quotes.
    pub(super) fn backtick_in_quotes(&mut self, text: Text) -> R<Part> {
        let start = self.i;
        let part = self.parse_backtick(self.sh || text == Text::Quoted)?;
        if text == Text::QuotedInside && !self.sh && has_plain_backslash(&self.slice(start)) {
            self.note(BACKSLASH);
        }
        Ok(part)
    }

    pub(super) fn note(&mut self, what: &'static str) {
        self.bash_only.push(BashOnly {
            line: self.line,
            what,
        });
    }

    /// After `${`: reads to the matching `}` and returns nested expansions.
    pub(super) fn scan_param_body(&mut self, in_dq: bool) -> R<Vec<Part>> {
        self.nested(|parser| parser.param_body(in_dq))
    }

    fn param_body(&mut self, in_dq: bool) -> R<Vec<Part>> {
        let mut operand = Operand {
            first_line: self.line,
            quotes_count: !in_dq || self.at_pattern_operator(),
            pair_end: None,
            inner: Vec::new(),
        };
        while self.param_step(&mut operand)? {}
        Ok(operand.inner)
    }

    /// `false` after the closing `}`.
    fn param_step(&mut self, operand: &mut Operand) -> R<bool> {
        match self.peek() {
            None => return self.unterminated(operand.first_line, "`${`"),
            Some('}') => {
                self.break_pair(operand);
                self.bump();
                return Ok(false);
            }
            Some('\\') if self.at(1) == Some('\n') => {
                self.note(split_token::SPLIT);
                self.adv(2);
            }
            // It does not escape the `'` that ends a pair
            Some('\\') if operand.pair_end == Some(self.i + 1) => self.adv(1),
            Some('\\') => self.adv(2),
            Some('\'') => self.single_in_param(operand)?,
            Some('"') => self.double_in_param(operand, 1)?,
            Some('$' | '`') => self.expansion_in_param(operand)?,
            Some(_) => self.text_in_param(operand),
        }
        Ok(true)
    }

    fn text_in_param(&mut self, operand: &Operand) {
        let process = matches!(self.peek(), Some('<' | '>')) && self.at(1) == Some('(');
        if process && operand.quotes_count && !self.sh {
            self.note(PROCESS);
        }
        self.bump();
    }

    /// At a `'`. When it has no partner this is an error in bash and plain text
    /// in sh, so it is noted and not an error here.
    fn single_in_param(&mut self, operand: &mut Operand) -> R<()> {
        if operand.quotes_count {
            return self.skip_single_in_param();
        }
        let at = self.i;
        self.bump();
        if operand.pair_end == Some(at) {
            operand.pair_end = None;
        } else if !self.sh {
            match self.s[self.i..].iter().position(|c| *c == '\'') {
                Some(length) => operand.pair_end = Some(self.i + length),
                None => self.note(PAIR),
            }
        }
        Ok(())
    }

    fn skip_single_in_param(&mut self) -> R<()> {
        let first_line = self.line;
        self.bump();
        loop {
            match self.bump() {
                None => return self.unterminated(first_line, "single quote in `${`"),
                Some('\'') => return Ok(()),
                Some(_) => {}
            }
        }
    }

    /// At a `"` (`opening` is 1) or a `$"` (2).
    fn double_in_param(&mut self, operand: &mut Operand, opening: usize) -> R<()> {
        let start = self.i;
        let text = if operand.quotes_count {
            Text::Quoted
        } else {
            self.check_name_at_quote(start, start + opening);
            Text::QuotedInside
        };
        self.adv(opening);
        let parts = self.read_dq(text)?;
        operand.inner.push(Part::Double {
            parts,
            span: self.span(start),
        });
        self.leave_passed_pair(operand);
        Ok(())
    }

    /// At a `$` or a backquote. bash reads `$'...'` in `"${x:-$'\t'}"` as a
    /// string, though it is between double quotes. In a here-document it does
    /// not, except in a pattern since bash 5.2.
    fn expansion_in_param(&mut self, operand: &mut Operand) -> R<()> {
        if self.peek() == Some('`') {
            let part = self.parse_backtick(self.sh && !operand.quotes_count)?;
            operand.inner.push(part);
            self.leave_passed_pair(operand);
            return Ok(());
        }
        let part = match self.at(1) {
            Some('\'') if operand.pair_end == Some(self.i + 1) => {
                self.bump();
                None
            }
            Some('"') if self.heredoc => {
                return self.limit("`$\"...\"` inside `${...}` in a here-document")
            }
            Some('"') => return self.double_in_param(operand, 2),
            Some('\'') if !self.heredoc => self.parse_dollar(false)?,
            Some('\'') if operand.quotes_count => {
                self.note(HERE_DOCUMENT_PATTERN);
                self.parse_dollar(false)?
            }
            _ => self.parse_dollar(!operand.quotes_count)?,
        };
        operand.inner.extend(part);
        self.leave_passed_pair(operand);
        Ok(())
    }

    /// An expansion or a string that began inside a pair ran past its end.
    fn leave_passed_pair(&mut self, operand: &mut Operand) {
        if operand.pair_end.is_some_and(|end| end < self.i) {
            self.break_pair(operand);
        }
    }

    fn break_pair(&mut self, operand: &mut Operand) {
        if operand.pair_end.take().is_some() {
            self.note(PAIR);
        }
    }

    /// The quote goes from `from` to `to`. bash drops it before it looks for
    /// names, so `$x"b"` is the variable `xb` there.
    pub(super) fn check_name_at_quote(&mut self, from: usize, to: usize) {
        if !self.sh && self.name_runs_on(from, to) {
            self.note(LONGER_NAME);
        }
    }

    fn name_runs_on(&self, from: usize, to: usize) -> bool {
        let before = &self.s[..from];
        let name = count_back(before, is_name_char);
        let (before, name) = before.split_at(from - name);
        let dollars = count_back(before, |c| c == '$');
        let escapes = count_back(&before[..before.len() - dollars], |c| c == '\\');
        if dollars.saturating_sub(escapes % 2).is_multiple_of(2) {
            return false;
        }
        let next = self.after_quotes(to);
        match name.first() {
            None => is_name_char(next) || "{(@*#?-$!".contains(next),
            Some(first) => !first.is_ascii_digit() && is_name_char(next),
        }
    }

    /// The first character from `at` on that is not part of a `"` or a `$"`.
    fn after_quotes(&self, mut at: usize) -> char {
        loop {
            match (self.s.get(at), self.s.get(at + 1)) {
                (Some('"'), _) => at += 1,
                (Some('$'), Some('"')) => at += 2,
                (next, _) => return next.copied().unwrap_or(' '),
            }
        }
    }

    /// Whether `${name` goes on with a pattern. Quotes work in it even when the
    /// whole expansion is between double quotes.
    fn at_pattern_operator(&self) -> bool {
        let rest = &self.s[self.i..];
        let name = rest.iter().take_while(|c| is_name_char(**c)).count();
        name > 0 && matches!(self.at(name), Some('#' | '%' | '/' | '^' | ','))
    }
}

pub(super) fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn count_back(text: &[char], wanted: fn(char) -> bool) -> usize {
    text.iter().rev().take_while(|c| wanted(**c)).count()
}

/// Whether a backslash stands before a character that it does not escape in
/// double quotes.
fn has_plain_backslash(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && !matches!(chars.next(), Some('`' | '\\' | '$' | '"')) {
            return true;
        }
    }
    false
}
