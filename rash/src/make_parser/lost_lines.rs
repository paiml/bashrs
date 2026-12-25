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
/// Comments of make, blank lines, blanks between the words of a rule, the place of `.PHONY`, and the place where a
/// backslash splits a line do not count. `None` means that make reads the same rules, recipes, variables and conditions
/// from both, except for the texts that [`changed_texts`] names. Files that the Makefile includes are not read.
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

/// The commands for which the shell gets another text from `written` than from `source`, because a backslash splits a
/// text in only one of them.
///
/// In quotes, the shell sees all blanks at the place of the split, and between single quotes the backslash and the end
/// of the line too. Written as one line, the text has one blank there. The same is true for a here-document with
/// `.ONESHELL`, and for a `SHELL` that is no shell. Both Makefiles must have the same lines, see [`first_lost_line`].
#[must_use]
pub fn changed_texts(source: &str, written: &str) -> Vec<LostLine> {
    let written = Makefile::read(written);
    let lines = Makefile::read(source).lines.into_iter().zip(&written.lines);
    lines
        .filter(|(line, other)| line.for_the_shell != other.for_the_shell)
        .map(|(line, _)| line.lost())
        .collect()
}

/// Does the Makefile give a whole recipe to one shell, or to a program that is no shell? There each blank and each end
/// of a line can count.
pub(super) fn recipes_are_scripts(source: &str) -> bool {
    let shell = Shell::of(&joined_lines(source));
    shell.one_script || shell.other_language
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
    /// The same text for two lines that make and the shell read in the same way, apart from splits in a text.
    meaning: String,
    /// The same text for two commands if the shell gets the same from them. Empty for a line without a command.
    for_the_shell: String,
}

impl Line {
    /// A line of a recipe, without the tab.
    fn of_a_recipe(number: usize, command: &str, shell: &Shell) -> Self {
        Self {
            number,
            text: up_to_a_split(command),
            meaning: format!("\t{}", shell.joined(command, false)),
            for_the_shell: shell.joined(command, true),
        }
    }

    /// A line outside of a recipe. `None` for a blank line and for a comment.
    fn of_make(number: usize, text: &str, shell: &Shell) -> Option<Self> {
        let one_line = as_make_joins(text);
        let line = one_line.trim_start();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (mut meaning, for_the_shell) = match recipe_on_the_line(text) {
            Some((rule, command)) => {
                let rule = meaning_of(as_make_joins(rule).trim_start());
                // The blanks after the `;` do not count, but a split there does: make finds no `@` after it.
                let command = command.trim_start();
                let shell = shell.of_a_new_recipe();
                let meaning = format!("{rule};{}", shell.joined(command, false));
                (meaning, shell.joined(command, true))
            }
            None => (meaning_of(line), String::new()),
        };
        if text.starts_with('\t') && !is_condition(line) && !sets_one_variable(line) {
            // An error for make. Without the tab it can be a rule.
            meaning.insert(0, '\t');
        }
        Some(Self {
            number,
            text: up_to_a_split(text),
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
        let joined = joined_lines(source);
        let mut makefile = Self::default();
        let mut shell = Shell::of(&joined);
        // A line that starts with a tab belongs to a recipe only after a rule.
        let mut after_a_rule = false;
        for (number, text) in &joined {
            if let Some(command) = text.strip_prefix('\t').filter(|_| after_a_rule) {
                let line = Line::of_a_recipe(*number, command, &shell);
                shell.read(&line);
                makefile.lines.push(line);
                continue;
            }
            let Some(line) = Line::of_make(*number, text, &shell) else {
                continue;
            };
            if !is_condition(&line.meaning) {
                after_a_rule = is_rule(&line.meaning) || recipe_on_the_line(text).is_some();
                shell = shell.of_a_new_recipe();
                shell.read(&line);
            }
            if line.meaning.starts_with(".PHONY:") {
                makefile.phony.push(line);
            } else {
                makefile.lines.push(line);
            }
        }
        makefile
    }
}

fn up_to_a_split(text: &str) -> String {
    let first = text.split(SPLIT).next().unwrap_or_default();
    first.trim().to_string()
}

/// The place in a line where a backslash and the end of a line were.
const SPLIT: char = '\0';

/// Each line with its number. A line that ends in a backslash is joined with the next one, with a [`SPLIT`] between
/// them, because the shell reads more than make there.
fn joined_lines(source: &str) -> Vec<(usize, String)> {
    let mut joined = Vec::new();
    let mut lines = source.lines().enumerate().peekable();
    while let Some((index, first)) = lines.next() {
        let mut text = first.to_string();
        while goes_on(&text) && lines.peek().is_some() {
            let next = lines.next().map_or("", |(_, next)| next);
            text.pop();
            text.push(SPLIT);
            // Make takes one tab away.
            text.push_str(next.strip_prefix('\t').unwrap_or(next));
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

/// Outside of a recipe, make reads a split and the blanks around it as one blank.
fn as_make_joins(line: &str) -> String {
    let mut parts = line.split(SPLIT);
    let mut text = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        text = format!("{} {}", text.trim_end(), rest.trim_start());
    }
    text
}

/// `rule` and `command` of the line `rule ; command`.
pub(super) fn recipe_on_the_line(text: &str) -> Option<(&str, &str)> {
    let (rule, command) = text.split_once(';')?;
    is_rule(&as_make_joins(rule)).then_some((rule, command))
}

/// The program that reads the recipes.
#[derive(Default)]
struct Shell {
    /// `.ONESHELL`: one shell reads all lines of a recipe.
    one_script: bool,
    /// `SHELL` is python or the like.
    other_language: bool,
    /// What the shell read before in the same script.
    before: String,
}

impl Shell {
    fn of(lines: &[(usize, String)]) -> Self {
        let mut shell = Self::default();
        let of_make = lines.iter().filter(|(_, text)| !text.starts_with('\t'));
        for (_, text) in of_make {
            let text = &as_make_joins(text);
            let targets = split_at_operator(text).map_or("", |(targets, _, _)| targets);
            shell.one_script |= targets.split_whitespace().any(|name| name == ".ONESHELL");
            shell.other_language |= shell_set_in(text).is_some_and(|program| !is_a_shell(program));
        }
        shell
    }

    fn of_a_new_recipe(&self) -> Self {
        Self {
            before: String::new(),
            ..*self
        }
    }

    fn read(&mut self, line: &Line) {
        if self.one_script && !line.for_the_shell.is_empty() {
            self.before.push_str(&line.for_the_shell);
            self.before.push('\n');
        }
    }

    fn state_after(&self, text: &str) -> State {
        if self.other_language || self.before.contains("<<") {
            // In a text of another program or in a here-document.
            return State::Quoted('\'');
        }
        state_at_the_end(&format!("{}{text}", self.before))
    }

    /// The command without the places of the splits. One blank stands for a split, or none in the middle of a word.
    /// With `exact` a quoted text is what the shell gets.
    fn joined(&self, command: &str, exact: bool) -> String {
        let mut parts = command.split(SPLIT);
        let mut text = parts.next().unwrap_or_default().to_string();
        for rest in parts {
            text = match self.state_after(&text) {
                // The comment ends here, and the next line is a command.
                State::Comment => format!("{text}\n{rest}"),
                State::Quoted('\'' | '$') if exact => format!("{text}\\\n{rest}"),
                State::Quoted(_) if exact => format!("{text}{rest}"),
                _ if one_word(&text, rest) => format!("{text}{rest}"),
                _ => format!("{} {}", text.trim_end(), rest.trim_start()),
            };
        }
        text
    }
}

/// The value of `SHELL := …`, also after `all:` or `export`.
fn shell_set_in(line: &str) -> Option<&str> {
    match split_at_operator(line)? {
        (name, operator, value) if operator.ends_with('=') => {
            (name.split_whitespace().last() == Some("SHELL")).then_some(value)
        }
        (_, _, rest) => shell_set_in(rest),
    }
}

/// `/bin/bash`, `zsh -e`, `/usr/bin/env dash`, `$(shell which bash)` and so on. Not fish and pwsh, which read a
/// backslash at the end of a line in another way.
fn is_a_shell(program: &str) -> bool {
    const SHELLS: [&str; 8] = ["sh", "ash", "bash", "dash", "ksh", "mksh", "yash", "zsh"];
    let program = program.split('#').next().unwrap_or_default();
    let mut names = program.split_whitespace().map(|word| {
        let name = word.rsplit('/').next().unwrap_or_default();
        name.trim_start_matches("$(").trim_end_matches(')')
    });
    names.any(|name| SHELLS.contains(&name.to_ascii_lowercase().as_str()))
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
    /// In `'…'`, in `"…"`, or in `$'…'` of bash, which is `Quoted('$')`.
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
    matches!(open, Some('"' | '\'' | '$'))
}

fn open_or_close(open: &mut Vec<char>, before: char, c: char) {
    match (open.last(), c) {
        (Some('\'' | '$'), '\'') | (Some('"'), '"') | (Some('`'), '`') | (Some('('), ')') => {
            open.pop();
        }
        (Some('\'' | '$'), _) | (Some('"'), '\'') => {}
        (_, '\'') if before == '$' => open.push('$'),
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

/// `V = x`, `export override V := x`. Not `V W = x`, which is an error for make if the line starts with a tab.
fn sets_one_variable(line: &str) -> bool {
    let Some((name, operator, _)) = split_at_operator(line) else {
        return false;
    };
    let mut names = name
        .split_whitespace()
        .skip_while(|word| ["export", "unexport", "override", "private"].contains(word));
    operator.ends_with('=') && names.next().is_some() && names.next().is_none()
}

fn is_rule(line: &str) -> bool {
    matches!(split_at_operator(line), Some((_, ":" | "::", rest)) if !is_variable(rest))
}

/// The line with one blank between words and none around an operator. The value of a variable stays as it is, with the
/// blanks at its end.
fn meaning_of(line: &str) -> String {
    if is_condition(line) {
        return words(line).replace(" ,", ",").replace(", ", ",");
    }
    if let Some(files) = line.strip_prefix("sinclude ") {
        return format!("-include {}", words(files));
    }
    match split_at_operator(line) {
        Some((name, operator, value)) if operator.ends_with('=') => {
            format!("{}{operator}{}", words(name), value.trim_start())
        }
        Some((targets, colon, rest)) if split_at_operator(rest).is_some() => {
            // With a blank, because `a: :` is not `a::`.
            format!(
                "{}{colon} {}",
                words(targets),
                meaning_of(rest.trim_start())
            )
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
