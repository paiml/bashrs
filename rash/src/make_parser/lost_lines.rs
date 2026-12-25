//! Does a Makefile still have all of its lines after it was parsed and written again?
//!
//! The parser knows a part of the language of make. A line that it does not know, such as `export V` or `clean::`, is
//! not in the tree, and the writer cannot write it. `make purify` compares the lines before it changes anything, and
//! refuses a Makefile with such a line.

use provable_contracts_macros::contract;
use std::collections::BTreeSet;

/// A line that is missing or different in the Makefile that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostLine {
    /// The number of the line in the source, from 1 on.
    pub number: usize,
    /// The line without the blanks at its ends.
    pub text: String,
}

/// The first line of `source` that `written` does not have at the same place.
///
/// Comments, blank lines, blanks between words, the place of `.PHONY`, and lines that a backslash splits do not count.
/// `None` means that make reads the same rules, recipes, variables and conditions from both.
#[must_use]
#[contract("purification-pipeline-v1", equation = "makefile_lines")]
pub fn first_lost_line(source: &str, written: &str) -> Option<LostLine> {
    let source = Makefile::read(source);
    let written = Makefile::read(written);

    let mut there = written.lines.iter();
    for line in &source.lines {
        if there.next().map(|other| &other.meaning) != Some(&line.meaning) {
            return Some(line.lost());
        }
    }
    if there.next().is_some() {
        return source.lines.last().map(Line::lost);
    }

    let phony: BTreeSet<&str> = written.phony.iter().flat_map(Line::names).collect();
    source
        .phony
        .iter()
        .find(|line| line.names().any(|name| !phony.contains(name)))
        .map(Line::lost)
}

/// The recipe lines for which the shell gets a quoted text with other blanks from `written` than from `source`.
///
/// In a text that a backslash splits, the shell sees all blanks at the place of the split, and between single quotes
/// the backslash and the end of the line too. Written as one line, the text has one blank there. Both texts must have
/// the same lines, see [`first_lost_line`].
#[must_use]
pub fn changed_texts(source: &str, written: &str) -> Vec<LostLine> {
    let written = Makefile::read(written);
    let lines = Makefile::read(source).lines.into_iter().zip(&written.lines);
    lines
        .filter(|(line, other)| line.for_the_shell != other.for_the_shell)
        .map(|(line, _)| line.lost())
        .collect()
}

/// The lines of a Makefile without comments and blank lines, and its `.PHONY` lines apart.
#[derive(Default)]
struct Makefile {
    lines: Vec<Line>,
    phony: Vec<Line>,
}

struct Line {
    number: usize,
    /// The line up to the first split.
    text: String,
    /// The same text for two lines that make and the shell read in the same way, apart from blanks in quotes.
    meaning: String,
    /// The same text for two lines of a recipe if the shell gets the same command.
    for_the_shell: String,
}

impl Line {
    /// `None` for a blank line and for a comment of make.
    fn read(number: usize, text: &str, recipe: bool) -> Option<Self> {
        let one_line = without_splits(text, false);
        let trimmed = one_line.trim();
        if trimmed.is_empty() || (!recipe && trimmed.starts_with('#')) {
            return None;
        }
        let first = text.split(SPLIT).next().unwrap_or_default();
        let (meaning, for_the_shell) = if recipe {
            let exact = without_splits(text, true);
            (format!("\t{trimmed}"), exact.trim().to_string())
        } else if text.starts_with('\t') && !is_condition(trimmed) && !is_variable(trimmed) {
            // An error for make. Without the tab it can be a rule.
            (format!("\t{}", meaning_of(trimmed)), String::new())
        } else {
            (meaning_of(trimmed), String::new())
        };
        Some(Self {
            number,
            text: first.trim().to_string(),
            meaning,
            for_the_shell,
        })
    }

    fn lost(&self) -> LostLine {
        LostLine {
            number: self.number,
            text: self.text.clone(),
        }
    }

    /// The targets of a `.PHONY` line.
    fn names(&self) -> impl Iterator<Item = &str> {
        self.meaning
            .trim_start_matches(".PHONY:")
            .split_whitespace()
    }
}

impl Makefile {
    fn read(source: &str) -> Self {
        let mut makefile = Self::default();
        // A line that starts with a tab belongs to a recipe only after a rule.
        let mut after_a_rule = false;
        for (number, text) in joined_lines(source) {
            let recipe = after_a_rule && text.starts_with('\t');
            let Some(line) = Line::read(number, &text, recipe) else {
                continue;
            };
            if !recipe && !is_condition(&line.meaning) {
                after_a_rule = is_rule(&line.meaning);
            }
            if !recipe && line.meaning.starts_with(".PHONY:") {
                makefile.phony.push(line);
            } else {
                makefile.lines.push(line);
            }
        }
        makefile
    }
}

/// The place in a recipe line where a backslash and the end of a line were.
const SPLIT: char = '\0';

/// Each line with its number. A line that ends in a backslash is joined with the next one. If it starts with a tab, a
/// [`SPLIT`] stays at the place, because the shell reads more than make there.
fn joined_lines(source: &str) -> Vec<(usize, String)> {
    let mut joined = Vec::new();
    let mut lines = source.lines().enumerate().peekable();
    while let Some((index, first)) = lines.next() {
        let mut text = first.to_string();
        while goes_on(&text) && lines.peek().is_some() {
            let next = lines.next().map_or("", |(_, next)| next);
            text.pop();
            text = if first.starts_with('\t') {
                // Make takes one tab away.
                format!("{text}{SPLIT}{}", next.strip_prefix('\t').unwrap_or(next))
            } else {
                format!("{} {}", text.trim_end(), next.trim_start())
            };
        }
        joined.push((index + 1, text));
    }
    joined
}

/// An odd number of backslashes at the end: the last one is not escaped.
fn goes_on(text: &str) -> bool {
    let backslashes = text.len() - text.trim_end_matches('\\').len();
    backslashes % 2 == 1
}

/// The line without the places of the splits. One blank stands for a split, or none in the middle of a word. With
/// `exact` a quoted text is what the shell gets.
fn without_splits(line: &str, exact: bool) -> String {
    let mut parts = line.split(SPLIT);
    let mut text = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        text = match state_at_the_end(&text) {
            // The comment ends here, and the next line is a command.
            State::Comment => format!("{text}\n{rest}"),
            State::Quoted('\'') if exact => format!("{text}\\\n{rest}"),
            State::Quoted(_) if exact => format!("{text}{rest}"),
            _ if one_word(&text, rest) => format!("{text}{rest}"),
            _ => format!("{} {}", text.trim_end(), rest.trim_start()),
        };
    }
    text
}

/// `foo\` and `bar` are the word `foobar`. After `;` and the like a blank makes no difference.
fn one_word(text: &str, rest: &str) -> bool {
    text.chars().next_back().is_some_and(|c| !ends_a_word(c))
        && rest.chars().next().is_some_and(|c| !ends_a_word(c))
}

fn ends_a_word(c: char) -> bool {
    c.is_whitespace() || ";&|()".contains(c)
}

/// Where a shell command is cut off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Command,
    /// In `$(…)` or between backquotes, but not in quotes there.
    Nested,
    Quoted(char),
    Comment,
}

fn state_at_the_end(text: &str) -> State {
    // The quotes and parentheses that are open.
    let mut open: Vec<char> = Vec::new();
    let mut comment = false;
    let mut escaped = false;
    // `@`, `-` and `+` in front of a command are for make.
    let mut before = ' ';
    for c in text.trim_start_matches(['\t', ' ', '@', '-', '+']).chars() {
        if comment {
            comment = c != '\n';
        } else if escaped {
            escaped = false;
        } else {
            escaped = c == '\\' && open.last() != Some(&'\'');
            comment = c == '#' && ends_a_word(before) && !is_quote(open.last());
            open_or_close(&mut open, before, c);
        }
        before = c;
    }
    match open.last() {
        _ if comment => State::Comment,
        Some(quote) if is_quote(Some(quote)) => State::Quoted(*quote),
        Some(_) => State::Nested,
        None => State::Command,
    }
}

fn is_quote(open: Option<&char>) -> bool {
    matches!(open, Some('"' | '\''))
}

fn open_or_close(open: &mut Vec<char>, before: char, c: char) {
    match (open.last(), c) {
        (Some('\''), '\'') | (Some('"'), '"') | (Some('`'), '`') | (Some('('), ')') => {
            open.pop();
        }
        (Some('\''), _) | (Some('"'), '\'') => {}
        (_, '"' | '\'' | '`') => open.push(c),
        (_, '(') if before == '$' => open.push(c),
        (Some('('), '(') => open.push(c),
        _ => {}
    }
}

/// Is nothing open at the end of `text`, so that the blanks there only divide two words?
pub(super) fn is_whole(text: &str) -> bool {
    state_at_the_end(text) == State::Command
}

fn is_condition(line: &str) -> bool {
    let word = line.split([' ', '\t', '(']).next().unwrap_or_default();
    matches!(
        word,
        "ifeq" | "ifneq" | "ifdef" | "ifndef" | "else" | "endif"
    )
}

fn is_variable(line: &str) -> bool {
    matches!(split_at_operator(line), Some((_, operator, _)) if operator.ends_with('='))
}

fn is_rule(line: &str) -> bool {
    matches!(split_at_operator(line), Some((_, ":" | "::", rest)) if !is_variable(rest))
}

/// The line with one blank between words and none around an operator. The value of a variable stays as it is.
fn meaning_of(line: &str) -> String {
    if is_condition(line) {
        return words(line).replace(" ,", ",").replace(", ", ",");
    }
    if let Some(files) = line.strip_prefix("sinclude ") {
        return format!("-include {}", words(files));
    }
    match split_at_operator(line) {
        Some((name, operator, value)) if operator.ends_with('=') => {
            format!("{}{operator}{}", words(name), value.trim())
        }
        Some((targets, colon, rest)) if split_at_operator(rest).is_some() => {
            // With a blank, because `a: :` is not `a::`.
            format!("{}{colon} {}", words(targets), meaning_of(rest.trim()))
        }
        // A recipe on the line of the rule.
        Some((targets, colon, rest)) if rest.contains(';') => {
            format!("{}{colon}{}", words(targets), rest.trim())
        }
        Some((targets, colon, rest)) => format!("{}{colon}{}", words(targets), words(rest)),
        None => words(line),
    }
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `=`, `:=`, `?=`, `+=`, `!=`, `:` and so on that is not in `$(…)` or `${…}` and not after a backslash.
fn split_at_operator(line: &str) -> Option<(&str, &str, &str)> {
    const OPERATORS: [&str; 9] = [":::=", "::=", ":=", "?=", "+=", "!=", "=", "::", ":"];
    let mut depth = 0_usize;
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '(' | '{' => depth += 1,
            ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                let rest = line.get(at..).unwrap_or_default();
                if let Some(operator) = OPERATORS.iter().find(|o| rest.starts_with(**o)) {
                    let (name, value) = (line.get(..at)?, rest.get(operator.len()..)?);
                    return Some((name, operator, value));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[path = "lost_lines_tests.rs"]
mod tests;
