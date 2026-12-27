//! A bound on how deep a Rust program is nested, checked before it is parsed.
//!
//! `syn` goes one call deeper for each level and has no limit, so a program such as `((((…))))`
//! would fill the stack and end the process.

use crate::models::{Error, Result};
use proc_macro2::{TokenStream, TokenTree};

/// `rustc` stops at 128 levels. A level can take 50 KiB of an 8 MiB stack here.
const MAX_LEVELS: usize = 64;

/// The levels that are open in one group of tokens.
#[derive(Default)]
struct Level {
    /// `<` without its `>` since the last `;`. A comparison counts too.
    angles: usize,
    /// How often the last token stands there in a row, as in `&&&&x`.
    repeated: usize,
    last: Option<char>,
}

impl Level {
    fn see(&mut self, token: &TokenTree) {
        let TokenTree::Punct(punct) = token else {
            // `return return x` and `move || move || x` are levels as well.
            let is_word = matches!(token, TokenTree::Ident(_));
            self.count(is_word.then_some('a'));
            return;
        };
        let sign = punct.as_char();
        match sign {
            '<' => self.angles += 1,
            '>' => self.angles = self.angles.saturating_sub(1),
            ';' => self.angles = 0,
            _ => {}
        }
        self.count(Some(sign));
    }

    fn count(&mut self, sign: Option<char>) {
        let again = sign.is_some() && self.last == sign;
        self.repeated = if again { self.repeated + 1 } else { 0 };
        self.last = sign;
    }

    fn levels(&self) -> usize {
        self.angles + self.repeated
    }
}

/// Refuse a program that is nested deeper than [`MAX_LEVELS`].
pub(crate) fn check(program: &str) -> Result<()> {
    // The parser reports what is not a token, with its place.
    let Ok(tokens) = program.parse::<TokenStream>() else {
        return Ok(());
    };
    let mut open = vec![(tokens.into_iter(), Level::default())];
    while let Some((tokens, level)) = open.last_mut() {
        let Some(token) = tokens.next() else {
            open.pop();
            continue;
        };
        level.see(&token);
        if let TokenTree::Group(group) = &token {
            open.push((group.stream().into_iter(), Level::default()));
        }
        let levels: usize = open.iter().map(|(_, level)| level.levels() + 1).sum();
        if levels > MAX_LEVELS + 1 {
            let line = token.span().start().line;
            let problem = format!("line {line}: nested more than {MAX_LEVELS} levels deep");
            return Err(Error::Validation(problem));
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn nested(open: &str, close: &str, levels: usize) -> String {
        // The function and its block are the first level.
        let inside = levels - 1;
        let (open, close) = (open.repeat(inside), close.repeat(inside));
        format!("fn main() {{\n    let x = {open}1{close};\n}}")
    }

    #[test]
    fn test_1418_the_bound_is_exact_and_names_the_line() {
        assert!(check(&nested("(", ")", MAX_LEVELS)).is_ok());
        let refusal = check(&nested("(", ")", MAX_LEVELS + 1)).unwrap_err();
        let expected = "Validation error: line 2: nested more than 64 levels deep";
        assert_eq!(refusal.to_string(), expected);
    }

    #[test]
    fn test_1418_every_way_to_nest_is_counted() {
        let ways = [
            ("[", "]"),
            ("{", "}"),
            ("f(", ")"),
            ("!", ""),
            ("&", ""),
            ("||", ""),
            ("return ", ""),
            ("A<", ">"),
            ("A<", ""),
            ("&(", ")"),
        ];
        for (open, close) in ways {
            assert!(check(&nested(open, close, 20)).is_ok(), "{open}");
            assert!(check(&nested(open, close, 100)).is_err(), "{open}");
            // The point: refused before the parser is asked.
            assert!(crate::services::parse(&nested(open, close, 20_000)).is_err());
        }
    }

    #[test]
    fn test_1418_a_long_program_is_not_a_deep_one() {
        let line =
            "    if a < b { echo(\"x\", &&c, vec![1, 2]); }\n    let v: Vec<Vec<u8>> = f();\n";
        let program = format!("fn main() {{\n{}}}\n", line.repeat(500));
        assert!(check(&program).is_ok());
        let wide = format!("fn f({}) {{}}", "a: Vec<u8>, ".repeat(100));
        assert!(check(&wide).is_ok(), "each `<` has its `>`");
        assert!(check("fn main() { \"").is_ok(), "the parser reports it");
    }
}
