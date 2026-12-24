//! Arithmetic: `$(( ))`, `(( ))`, and the operators only bash has.

use super::params::Quoting;
use super::redirects::joins_name;
use super::variables::{is_set_by_bash, is_terminal_size};
use super::{Editor, Res};
use crate::bash_parser::shell_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token {
    Name(String),
    Number(String),
    Operator(String),
    Blank(String),
    /// An expansion, already translated
    Expansion(String),
}

impl Token {
    /// `=`, `+=` and the like, not a comparison
    pub(super) fn assigns(&self) -> bool {
        let compares = ["==", "!=", "<=", ">="];
        matches!(self, Token::Operator(op) if op.ends_with('=') && !compares.contains(&op.as_str()))
    }

    fn text(&self) -> &str {
        match self {
            Token::Name(t)
            | Token::Number(t)
            | Token::Operator(t)
            | Token::Blank(t)
            | Token::Expansion(t) => t,
        }
    }

    pub(super) fn is(&self, operator: &str) -> bool {
        matches!(self, Token::Operator(o) if o == operator)
    }
}

/// Longest first, so `<<=` is not read as `<` `<=`.
const OPERATORS: [&str; 21] = [
    "<<=", ">>=", "**", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=",
    "*=", "/=", "%=", "&=", "^=", "|=",
];

pub(super) fn without_blanks(tokens: &[Token]) -> Vec<Token> {
    let blank = |t: &&Token| !matches!(t, Token::Blank(_));
    tokens.iter().filter(blank).cloned().collect()
}

impl Editor {
    /// `$((...))`
    pub(super) fn arith_expansion(&mut self, span: Span, inner: &[Part]) -> Res<()> {
        let content = Span {
            start: span.start + 3,
            end: span.end - 2,
        };
        let text = self.expression(content, inner)?;
        if text.trim().is_empty() && !self.facts.is_sh {
            self.replace(
                span,
                "$((0))",
                "an empty `$(( ))` is an error in some shells",
            );
        } else if text != self.source(content) {
            self.replace(
                span,
                format!("$(({text}))"),
                "this arithmetic is not the same in every sh",
            );
        }
        Ok(())
    }

    /// `((...))` succeeds when the value is not 0.
    pub(super) fn arith_command(&mut self, span: Span, inner: &[Part]) -> Res<()> {
        let content = Span {
            start: span.start + 2,
            end: span.end - 2,
        };
        let text = self.expression(content, inner)?;
        self.warn_of_bash_syntax(span, "`(( ))`");
        self.replace(span, is_not_zero(text.trim()), "sh has no `(( ))`");
        Ok(())
    }

    pub(super) fn expression(&mut self, content: Span, inner: &[Part]) -> Res<String> {
        let tokens = self.arith_tokens(content, inner)?;
        self.posix_arith(&tokens, content)
    }

    pub(super) fn arith_tokens(&mut self, content: Span, inner: &[Part]) -> Res<Vec<Token>> {
        let mut tokens = Vec::new();
        let mut at = content.start;
        while at < content.end {
            let c = self.src[at];
            // Names and numbers in plain text are read below, one by one
            let expands = |p: &&Part| p.span().start == at && !matches!(p, Part::Lit { .. });
            if let Some(part) = inner.iter().find(expands) {
                self.part_in_quotes(part)?;
                tokens.push(Token::Expansion(self.render(part.span())));
                at = part.span().end;
            } else if c == '"' {
                at += 1;
            } else if let Some(end) = self.end_of_continuations(at, content)? {
                at = end;
            } else {
                let token = self.plain_token(at, content.end);
                at += token.text().chars().count();
                if let Some(Token::Expansion(before)) = tokens.last_mut() {
                    // `"$n"1` has no quotes here to end the name
                    if token.text().starts_with(joins_name(before)) {
                        before.insert(1, '{');
                        before.push('}');
                    }
                }
                tokens.push(token);
            }
        }
        Ok(tokens)
    }

    /// Where the line continuations that begin here end. sh joins the lines too, so
    /// they can go, unless they are in the middle of a name or an operator.
    fn end_of_continuations(&self, at: usize, content: Span) -> Res<Option<usize>> {
        let begins = |at: usize| self.src[at..content.end].starts_with(&['\\', '\n']);
        let mut end = at;
        while begins(end) {
            end += 2;
        }
        if end == at {
            return Ok(None);
        }
        let kind = |c: char| match c {
            c if c.is_alphanumeric() || c == '_' => Some(true),
            c if c.is_whitespace() || "()}\"`$".contains(c) => None,
            _ => Some(false),
        };
        let before = (at > content.start)
            .then(|| kind(self.src[at - 1]))
            .flatten();
        let after = (end < content.end).then(|| kind(self.src[end])).flatten();
        if before.is_some() && before == after {
            let what = "a `\\` at the end of a line, inside a name or an operator in arithmetic";
            return self.refuse_at(content, what);
        }
        Ok(Some(end))
    }

    fn plain_token(&self, at: usize, end: usize) -> Token {
        let rest = &self.src[at..end];
        let run = |wanted: fn(char) -> bool| -> String {
            rest.iter().copied().take_while(|c| wanted(*c)).collect()
        };
        match rest[0] {
            c if c.is_whitespace() => Token::Blank(run(char::is_whitespace)),
            c if c.is_ascii_digit() => Token::Number(run(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '#' | '@' | '_')
            })),
            c if c.is_ascii_alphabetic() || c == '_' => {
                Token::Name(run(|c| c.is_ascii_alphanumeric() || c == '_'))
            }
            c => {
                let known = OPERATORS
                    .iter()
                    .find(|op| op.chars().enumerate().all(|(i, o)| rest.get(i) == Some(&o)));
                Token::Operator(known.map_or_else(|| c.to_string(), ToString::to_string))
            }
        }
    }

    /// The expression for sh. It is a whole one: the caller puts `$(( ))` around it.
    pub(super) fn posix_arith(&mut self, tokens: &[Token], span: Span) -> Res<String> {
        let mut out = String::new();
        let mut at = 0;
        while at < tokens.len() {
            let (text, used) = self.step(&tokens[at..], span)?;
            let mut others = tokens[..at].iter().chain(&tokens[at + used..]);
            if used > 1 && others.all(|t| matches!(t, Token::Blank(_))) {
                // `x++` and nothing else needs no parentheses of its own
                out.push_str(&text[1..text.len() - 1]);
            } else {
                out.push_str(&text);
            }
            at += used;
        }
        Ok(out)
    }

    /// Translate the first token, with the ones it belongs to.
    fn step(&mut self, tokens: &[Token], span: Span) -> Res<(String, usize)> {
        // The token after `tokens[0]`, past any blank
        let next = tokens
            .iter()
            .skip(1)
            .position(|t| !matches!(t, Token::Blank(_)))
            .map(|n| n + 1);
        let following = next.and_then(|n| tokens.get(n));
        match (&tokens[0], following) {
            (Token::Name(name), Some(Token::Operator(op))) if op == "++" || op == "--" => {
                self.check_counted(name, span)?;
                // The new value, less the change, is the old value
                let (change, undo) = if op == "++" { ('+', '-') } else { ('-', '+') };
                Ok((
                    format!("(({name}{change}=1){undo}1)"),
                    next.unwrap_or(0) + 1,
                ))
            }
            (Token::Operator(op), Some(Token::Name(name))) if op == "++" || op == "--" => {
                self.check_counted(name, span)?;
                Ok((format!("({name}{}=1)", &op[..1]), next.unwrap_or(0) + 1))
            }
            (Token::Name(name), following) => Ok((self.name_step(name, following, span)?, 1)),
            (Token::Operator(op), _) if [",", "**", "'", "++", "--"].contains(&op.as_str()) => {
                self.refuse_at(span, format!("`{op}` in arithmetic"))
            }
            (Token::Number(number), _) if is_bash_number(number) => {
                self.refuse_at(span, format!("the number `{number}`"))
            }
            (token, _) => Ok((token.text().to_string(), 1)),
        }
    }

    /// A name that is read or set; `following` is the token after it.
    fn name_step(&mut self, name: &str, following: Option<&Token>, span: Span) -> Res<String> {
        if following.is_some_and(|t| t.is("[")) {
            return self.refuse_at(span, format!("the array `{name}[...]`"));
        }
        if following.is_some_and(Token::assigns) {
            self.check_counted(name, span)?;
        }
        self.arith_name(name, span)
    }

    fn arith_name(&mut self, name: &str, span: Span) -> Res<String> {
        if !is_set_by_bash(name) && !is_terminal_size(name) {
            return Ok(name.to_string());
        }
        let param = self.param(&format!("${name}"), &[], span, Quoting::InQuotes)?;
        if param.text.starts_with("$(") || param.text == "0" {
            self.reasons.push((span.start, param.why));
            return Ok(param.text);
        }
        Ok(name.to_string())
    }
}

/// A test that succeeds when `expression` is not 0.
pub(super) fn is_not_zero(expression: &str) -> String {
    if expression.is_empty() {
        return "false".to_string();
    }
    format!("[ \"$(({expression}))\" -ne 0 ]")
}

/// `16#ff`, or a number too large for sh: it takes the largest one it has, and
/// bash goes on from the smallest.
fn is_bash_number(number: &str) -> bool {
    let digits = number.trim_start_matches("0x").trim_start_matches("0X");
    let radix = if digits.len() < number.len() { 16 } else { 10 };
    let is_number = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
    number.contains('#') || is_number && i64::from_str_radix(digits, radix).is_err()
}
