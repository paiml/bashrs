//! `[[ ... ]]` and `[ ... ]`.

use super::params::Quoting;
use super::{Editor, Place, Res};
use crate::bash_parser::shell_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    /// `[ ... ]`, with what stands between the brackets
    Bracket(String),
    /// A word against a pattern
    Matches {
        word: String,
        pattern: String,
        wanted: bool,
    },
    Not(Box<Test>),
    And(Box<Test>, Box<Test>),
    Or(Box<Test>, Box<Test>),
}

const NUMERIC: [&str; 6] = ["-eq", "-ne", "-lt", "-le", "-gt", "-ge"];
/// What `[` compares in bash and not in every `sh`
const BASH_COMPARISONS: [&str; 6] = ["-nt", "-ot", "-ef", "=~", "<", ">"];
const POSIX_UNARY: &str = "bcdefghLnprsStuwxz";
const BASH_UNARY: &str = "abcdefghknoprstuvwxzGLNORS";
const PLAIN_IN_TEST: &str = "`[ ]` expands wildcards and reads `-f` as an operator, unlike `[[ ]]`";

/// How many `!`, `(`, `&&` and `||` one `[[ ]]` may have
const MOST_CONNECTIVES: usize = 50;

struct Words<'a> {
    words: &'a [Word],
    at: usize,
}

impl<'a> Words<'a> {
    fn peek(&self, ahead: usize) -> &'a str {
        self.words.get(self.at + ahead).map_or("", |w| &w.text)
    }

    fn take(&mut self, wanted: &str) -> bool {
        let found = self.peek(0) == wanted;
        self.at += usize::from(found);
        found
    }

    fn next(&mut self) -> Option<&'a Word> {
        self.at += 1;
        self.words.get(self.at - 1)
    }

    /// `@(`, `!(` and so on, with nothing between
    fn extended_glob(&self) -> Option<&'a Word> {
        self.words.windows(2).find_map(|pair| {
            let touching = pair[0].span.end == pair[1].span.start && pair[1].text == "(";
            let opens = pair[0].text.ends_with(['@', '?', '*', '+'])
                || pair[0].text.len() > 1 && pair[0].text.ends_with('!');
            (touching && opens).then_some(&pair[0])
        })
    }
}

impl Editor {
    /// `[[ ... ]]`
    pub(super) fn condition(&mut self, span: Span, words: &[Word], place: Place) -> Res<()> {
        let connects = |w: &&Word| ["!", "(", "&&", "||"].contains(&w.text.as_str());
        if words.iter().filter(connects).count() > MOST_CONNECTIVES {
            let what = format!("a test with more than {MOST_CONNECTIVES} `!`, `(`, `&&` and `||`");
            return self.refuse_at(span, what);
        }
        let mut words = Words { words, at: 0 };
        if let Some(word) = words.extended_glob() {
            return self.refuse_at(word.span, "an extended pattern such as `@(a|b)`");
        }
        let test = self.or_test(&mut words, span)?;
        if words.at < words.words.len() {
            return self.refuse_at(span, format!("`{}`", self.source(span)));
        }
        self.replace(span, placed(&test, place), "sh has no `[[ ]]`");
        Ok(())
    }

    fn or_test(&mut self, words: &mut Words<'_>, span: Span) -> Res<Test> {
        let mut left = self.and_test(words, span)?;
        while words.take("||") {
            left = Test::Or(Box::new(left), Box::new(self.and_test(words, span)?));
        }
        Ok(left)
    }

    fn and_test(&mut self, words: &mut Words<'_>, span: Span) -> Res<Test> {
        let mut left = self.one_test(words, span)?;
        while words.take("&&") {
            left = Test::And(Box::new(left), Box::new(self.one_test(words, span)?));
        }
        Ok(left)
    }

    fn one_test(&mut self, words: &mut Words<'_>, span: Span) -> Res<Test> {
        if words.take("!") {
            return Ok(negated(self.one_test(words, span)?));
        }
        if words.take("(") {
            let inside = self.or_test(words, span)?;
            return match words.take(")") {
                true => Ok(inside),
                false => self.refuse_at(span, format!("`{}`", self.source(span))),
            };
        }
        let (operator, second) = (words.peek(0), words.peek(1));
        let ends = ["", "&&", "||", ")"].contains(&second);
        let is_unary = is_unary_operator(operator);
        let Some(first) = words.next().filter(|_| !(is_unary && ends)) else {
            return self.refuse_at(span, format!("`{}`", self.source(span)));
        };
        if is_unary {
            let operand = words.next();
            return self.unary(operator, operand.unwrap_or(first));
        }
        if ends {
            let word = self.whole(first)?;
            // shellcheck cannot read `[ -n -5 ]`
            return Ok(Test::Bracket(if first.text.starts_with('-') {
                format!("{word} != ''")
            } else {
                format!("-n {word}")
            }));
        }
        let (operator, right) = (words.next(), words.next());
        match (operator, right) {
            (Some(operator), Some(right)) => self.binary(first, operator, right),
            _ => self.refuse_at(span, format!("`{}`", self.source(span))),
        }
    }

    fn whole(&mut self, word: &Word) -> Res<String> {
        if word.text.trim_matches('"') == "$-" {
            // `[[ $- == *i* ]]` gives the same answer in both shells
            return Ok("\"$-\"".to_string());
        }
        self.unsplit_word(word)?;
        for (i, part) in word.parts.iter().enumerate() {
            if let Part::Lit { value, span, .. } = part {
                self.quote_literal(value, *span, i == 0);
            }
        }
        Ok(self.render(word.span))
    }

    /// `[[` expands no wildcard and no brace list, but `[` does. shellcheck
    /// takes a bare `-q` for an operator.
    fn quote_literal(&mut self, value: &str, span: Span, is_first: bool) {
        let source = self.source(span);
        // Quotes would stop `~` from expanding
        let tilde = match source.find('/') {
            Some(end) if is_first && source.starts_with('~') => end + 1,
            _ => 0,
        };
        let rest = &value[tilde..];
        let like_operator = is_first
            && rest.starts_with('-')
            && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic());
        if like_operator || rest.contains(['*', '?', '[', '{']) {
            let span = Span {
                start: span.start + tilde,
                end: span.end,
            };
            self.replace(span, super::text::single_quoted(rest), PLAIN_IN_TEST);
        }
    }

    fn unary(&mut self, operator: &str, operand: &Word) -> Res<Test> {
        if operator == "-v" {
            return Ok(Test::Bracket(self.is_set(operand)?));
        }
        let operator = self.unary_operator(operator, operand.span)?;
        Ok(Test::Bracket(format!(
            "{operator} {}",
            self.whole(operand)?
        )))
    }

    /// The POSIX spelling of `-f`, `-a` and so on.
    fn unary_operator<'o>(&self, operator: &'o str, span: Span) -> Res<&'o str> {
        match operator {
            "-a" => Ok("-e"),
            "-h" => Ok("-L"),
            _ if POSIX_UNARY.contains(&operator[1..]) => Ok(operator),
            _ => self.refuse_at(span, format!("the test `{operator}`")),
        }
    }

    /// `-v name`
    fn is_set(&self, word: &Word) -> Res<String> {
        match word.value() {
            Some(name) if super::text::is_name(&name) => Ok(format!("-n \"${{{name}+x}}\"")),
            _ => self.refuse_at(word.span, format!("the test `-v {}`", word.text)),
        }
    }

    fn binary(&mut self, left: &Word, operator: &Word, right: &Word) -> Res<Test> {
        let op = operator.text.as_str();
        match op {
            "=" | "==" | "!=" => {
                let word = self.whole(left)?;
                if self.is_pattern(right) {
                    self.refuse_extended_pattern(right)?;
                    self.pattern_word(right)?;
                    return Ok(Test::Matches {
                        word,
                        pattern: self.render(right.span),
                        wanted: op != "!=",
                    });
                }
                let op = if op == "!=" { "!=" } else { "=" };
                Ok(Test::Bracket(format!("{word} {op} {}", self.whole(right)?)))
            }
            _ if NUMERIC.contains(&op) => {
                let (left, right) = (self.number(left)?, self.number(right)?);
                Ok(Test::Bracket(format!("{left} {op} {right}")))
            }
            "=~" => self.refuse_at(operator.span, "matching a regular expression with `=~`"),
            "<" | ">" => self.refuse_at(operator.span, format!("comparing text with `{op}`")),
            _ => self.refuse_at(operator.span, format!("the test `{op}`")),
        }
    }

    /// After `==`, only what is unquoted is a pattern.
    fn is_pattern(&self, word: &Word) -> bool {
        let expands = |part: &Part| matches!(part, Part::Param { .. } | Part::CmdSubst { .. });
        word.parts.iter().any(expands) || self.has_wildcard(word)
    }

    /// `[[` also reads `+(a)` as a pattern when it comes from a variable.
    fn refuse_extended_pattern(&self, word: &Word) -> Res<()> {
        for part in &word.parts {
            if let Part::Param { raw, inner, span } = part {
                if self.gives_extended_pattern(raw, inner, *span) {
                    return self.refuse_at(*span, format!("the extended pattern in `{raw}`"));
                }
            }
        }
        Ok(())
    }

    /// In `[[`, both sides of `-lt` are arithmetic: a name, or `$x + 1`, works
    /// and nothing counts as 0.
    fn number(&mut self, word: &Word) -> Res<String> {
        if let Some(value) = word.value() {
            if is_plain_number(&value) {
                return Ok(value);
            }
            if is_not_arithmetic(&value) || word.text.contains('\\') {
                return self.refuse_at(word.span, format!("comparing `{}` as a number", word.text));
            }
        }
        let (only, quoting) = match &word.parts[..] {
            [Part::Double { parts, .. }] => (&parts[..], Quoting::InQuotes),
            parts => (parts, Quoting::GetsQuotes),
        };
        match only {
            [Part::Param { raw, inner, span }] => {
                self.number_in_variable(raw, inner, *span, quoting)
            }
            [part @ Part::CmdSubst { span, .. }] => {
                self.substitution(part, quoting == Quoting::InQuotes)?;
                Ok(format!("\"$(({} + 0))\"", self.render(*span)))
            }
            [part @ Part::Arith { span, .. }] => {
                self.part_in_quotes(part)?;
                Ok(format!("\"{}\"", self.render(*span)))
            }
            _ if word.parts.iter().any(has_quoted_operand) => {
                self.refuse_at(word.span, format!("comparing `{}` as a number", word.text))
            }
            _ => {
                let inner: Vec<Part> = word.parts.iter().flat_map(flat).collect();
                let text = self.expression(word.span, &inner)?;
                Ok(format!("\"$(({text}))\""))
            }
        }
    }

    /// An empty or unset variable counts as 0.
    fn number_in_variable(
        &mut self,
        raw: &str,
        inner: &[Part],
        span: Span,
        quoting: Quoting,
    ) -> Res<String> {
        let param = self.param(raw, inner, span, quoting)?;
        let name = raw.trim_start_matches(['$', '{']).trim_end_matches('}');
        let simple = super::text::is_name(name) || name.parse::<u32>().is_ok();
        Ok(
            match (param.needs_quotes, simple && param.text.contains(name)) {
                (false, _) => format!("\"{}\"", param.text),
                (true, true) => format!("\"${{{name}:-0}}\""),
                (true, false) => format!("\"$(({} + 0))\"", param.text),
            },
        )
    }

    /// The arguments of `test`, or of `[` without the last `]`.
    pub(super) fn bracket(&mut self, words: &[Word]) -> Res<()> {
        for operator in operators(words) {
            match operator {
                Operator::Compares(at) => self.bracket_comparison(&words[at])?,
                Operator::Unary(at) => self.bracket_unary(&words[at], &words[at + 1])?,
            }
        }
        Ok(())
    }

    fn bracket_comparison(&mut self, operator: &Word) -> Res<()> {
        let text = text_of(operator);
        if text == "==" {
            self.replace(operator.span, "=", "`==` in `[ ]` is only in bash");
        } else if BASH_COMPARISONS.contains(&text.as_str()) {
            return self.refuse_at(operator.span, format!("the test `{}`", operator.text));
        }
        Ok(())
    }

    fn bracket_unary(&mut self, operator: &Word, operand: &Word) -> Res<()> {
        let text = text_of(operator);
        if text == "-v" {
            let test = self.is_set(operand)?;
            let span = Span {
                start: operator.span.start,
                end: operand.span.end,
            };
            self.replace(span, test, "sh has no `-v` test");
            return Ok(());
        }
        let posix = self.unary_operator(&text, operator.span)?;
        if posix != text {
            self.replace(operator.span, posix, "sh writes this test in another way");
        }
        Ok(())
    }
}

/// The parts of a word, without the double quotes around them.
fn flat(part: &Part) -> Vec<Part> {
    match part {
        Part::Double { parts, .. } => parts.clone(),
        other => vec![other.clone()],
    }
}

/// Whether some of the text in a `${x:-text}` is quoted or escaped.
fn has_quoted_operand(part: &Part) -> bool {
    matches!(part, Part::Param { raw, .. } if raw.contains(['\'', '"', '\\']))
}

fn negated(test: Test) -> Test {
    match test {
        Test::Bracket(inside) => match inside.strip_prefix("! ") {
            Some(positive) => Test::Bracket(positive.to_string()),
            None => Test::Bracket(format!("! {inside}")),
        },
        Test::Matches {
            word,
            pattern,
            wanted,
        } => Test::Matches {
            word,
            pattern,
            wanted: !wanted,
        },
        Test::Not(inside) => *inside,
        joined => Test::Not(Box::new(joined)),
    }
}

/// The test as commands, joined with `&&` and `||`.
fn commands(test: &Test) -> String {
    match test {
        Test::Bracket(inside) => format!("[ {inside} ]"),
        Test::Matches {
            word,
            pattern,
            wanted,
        } => {
            let other = !wanted;
            format!("case {word} in {pattern}) {wanted} ;; *) {other} ;; esac")
        }
        Test::Not(inside) => format!("! {}", grouped(inside)),
        Test::And(left, right) => {
            let left = match **left {
                Test::Or(..) => grouped(left),
                _ => commands(left),
            };
            format!("{left} && {}", grouped(right))
        }
        Test::Or(left, right) => format!("{} || {}", commands(left), grouped(right)),
    }
}

/// The same as one command.
fn grouped(test: &Test) -> String {
    match test {
        Test::Bracket(_) | Test::Matches { .. } => commands(test),
        _ => format!("{{ {}; }}", commands(test)),
    }
}

fn placed(test: &Test, place: Place) -> String {
    match (test, place) {
        (Test::Bracket(_) | Test::Matches { .. }, _) | (_, Place::Condition) => commands(test),
        (_, Place::Operand) => grouped(test),
        // `set -e` ignores a failure on the left of `&&`, but `[[ a && b ]]` is
        // one command and its failure counts
        (_, Place::List | Place::Single | Place::Process) => {
            format!("if {}; then true; else false; fi", commands(test))
        }
    }
}

/// `10` or `-3`. `010` is not: `[[` reads it as octal.
fn is_plain_number(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    let plain = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
    plain && (digits.len() == 1 || !digits.starts_with('0'))
}

/// Letters that are neither a variable name nor a hexadecimal number.
fn is_not_arithmetic(value: &str) -> bool {
    let hexadecimal = value.trim_start_matches('-').starts_with("0x");
    value.contains(|c: char| c.is_ascii_alphabetic())
        && !hexadecimal
        && !super::text::is_name(value)
}

/// `-f` is an operator; `-5` and `-q` are words.
fn is_unary_operator(text: &str) -> bool {
    text.strip_prefix('-')
        .is_some_and(|letter| letter.len() == 1 && BASH_UNARY.contains(letter))
}

/// The text of a word without its quotes; `[` sees no difference.
fn text_of(word: &Word) -> String {
    word.value().unwrap_or_default()
}

/// An operator between `[` and `]`, and which word it is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    /// Stands between two words
    Compares(usize),
    /// Stands before one word
    Unary(usize),
}

/// Reads the words between `[` and `]` as bash does. The same text in another
/// place is plain text: `[ "$x" = == ]` compares `$x` with `==`.
fn operators(words: &[Word]) -> Vec<Operator> {
    let texts: Vec<String> = words.iter().map(text_of).collect();
    let is = |at: usize, wanted: &[&str]| texts.get(at).is_some_and(|t| wanted.contains(&&**t));
    let mut found = Vec::new();
    let mut at = 0;
    while at < texts.len() {
        // Of three words, the middle one decides before a first `!` or `(` does
        let decides = texts.len() == 3 && is_comparison(&texts[1]);
        while !decides && is(at, &["!", "("]) {
            at += 1;
        }
        let operator = operator_at(&texts, at);
        at += match operator {
            Some(Operator::Compares(_)) => 3,
            Some(Operator::Unary(_)) => 2,
            None => 1,
        };
        found.extend(operator);
        while is(at, &[")"]) {
            at += 1;
        }
        at += usize::from(is(at, &["-a", "-o"]));
    }
    found
}

/// The operator of the test that starts at word `at`
fn operator_at(texts: &[String], at: usize) -> Option<Operator> {
    if at + 2 < texts.len() && is_comparison(&texts[at + 1]) {
        return Some(Operator::Compares(at + 1));
    }
    (at + 1 < texts.len() && is_unary_operator(&texts[at])).then_some(Operator::Unary(at))
}

fn is_comparison(text: &str) -> bool {
    ["=", "==", "!="].contains(&text) || NUMERIC.contains(&text) || BASH_COMPARISONS.contains(&text)
}
