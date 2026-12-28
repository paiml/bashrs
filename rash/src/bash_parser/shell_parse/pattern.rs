//! Extended patterns such as `@(a|b)`, for `bashrs format`.
//!
//! Bash reads them after `shopt -s extglob`, and `sh` never does. The syntax
//! tree has no place for their parts, so only `format` asks for them: it needs
//! to know where the word ends, and keeps its text.

#[cfg(not(target_arch = "wasm32"))]
use super::Node;
use super::{is_glob_char, Parser, R};

/// Parse a script for `format`, which keeps extended patterns as they are.
#[cfg(not(target_arch = "wasm32"))] // `format` is not in the browser build
pub(crate) fn parse_for_format(src: &str) -> R<Vec<Node>> {
    let mut parser = Parser::new(src, 1);
    parser.patterns = true;
    parser.parse_whole(src)
}

impl Parser {
    /// Add the unquoted character `c` to `lit`, or a whole extended pattern. True if
    /// it makes the word a pattern.
    pub(super) fn read_plain(
        &mut self,
        c: char,
        word_start: bool,
        open_brace: &mut bool,
        lit: &mut String,
    ) -> R<bool> {
        if self.at_pattern() {
            lit.push_str(&self.read_pattern()?);
            return Ok(true);
        }
        self.bump();
        let glob = is_glob_char(c, word_start, *open_brace, lit);
        *open_brace |= c == '{';
        lit.push(c);
        Ok(glob)
    }

    /// At `?(`, `*(`, `+(`, `@(` or `!(`. `f+()` is a function.
    fn at_pattern(&self) -> bool {
        self.patterns
            && !self.in_test
            && matches!(self.peek(), Some('?' | '*' | '+' | '@' | '!'))
            && self.at(1) == Some('(')
            && self.s[self.i + 2..]
                .iter()
                .find(|c| !matches!(c, ' ' | '\t'))
                != Some(&')')
    }

    /// The text of an extended pattern, up to its closing parenthesis.
    fn read_pattern(&mut self) -> R<String> {
        let (start, line) = (self.i, self.line);
        self.adv(2);
        let mut open = 1usize;
        while open > 0 {
            match self.peek() {
                None => return self.unterminated(line, "extended pattern"),
                Some('\\') => self.adv(2),
                Some(c @ ('\'' | '"' | '$' | '`')) => {
                    self.word_expansion(c)?;
                }
                Some(c) => {
                    open += usize::from(c == '(');
                    open -= usize::from(c == ')');
                    self.bump();
                }
            }
        }
        if self.line != line {
            return self.limit("an extended pattern over several lines");
        }
        Ok(self.slice(start))
    }
}
