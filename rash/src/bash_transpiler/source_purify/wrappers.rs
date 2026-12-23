//! Functions that make a command of their arguments, as in `run() { "$@"; }` and
//! `try() { local cmd=$1; shift; "$cmd" "$@"; }`.

use super::handed_on::{after_command, plain_word};
use super::params::{has_all_arguments, name_of, split};
use crate::bash_parser::shell_ast::*;
use std::collections::{HashMap, HashSet};

/// Which arguments a `$name` stands for
#[derive(Debug, Clone, Copy, Default)]
struct Given {
    /// How many arguments come before
    at: usize,
    /// It is all of them from there on, as in `$@`
    all: bool,
    /// Nobody knows how many more come before, as after a `shift` in a loop
    floats: bool,
}

/// What stands for the arguments at one place of a function
#[derive(Debug, Clone, Default)]
struct Arguments {
    /// `$1`, if it is one of them here
    first: Option<Given>,
    /// The variables that hold one of them, or all
    held: HashMap<String, Given>,
}

/// The arguments of a call
pub(super) struct Call<'a> {
    pub arguments: &'a [Word],
    /// How many more come before those that float
    pub skipped: usize,
    /// The word that names the function
    pub span: Span,
}

/// A command with arguments of the function around it
#[derive(Debug, Clone)]
pub(super) struct Wrapped {
    argv: Vec<Word>,
    given: HashMap<String, Given>,
    /// They come from a `set --`, not from the call of the function
    by_set: bool,
}

/// All such commands of a script
#[derive(Debug, Clone, Default)]
pub(super) struct Wrappers {
    /// By the function they are in; those outside of functions are under `""`
    commands: HashMap<String, Vec<Wrapped>>,
    /// The function being read, and where its body ends
    function: String,
    end: usize,
    by_call: Arguments,
    by_set: Arguments,
    shifts: usize,
}

/// The `$name` of the word `$name` or `"$name"`, and whether it is in quotes
fn lone_param(parts: &[Part]) -> Option<(&str, bool)> {
    match parts {
        [Part::Double { parts, .. }] => lone_param(parts).map(|(raw, _)| (raw, true)),
        [Part::Param { raw, .. }] if hands_over(raw) => Some((raw, false)),
        _ => None,
    }
}

fn hands_over(raw: &str) -> bool {
    split(raw).is_some_and(|expansion| expansion.gives_value())
}

/// The names of the variables in a word, but not those in a `$( )`
fn names_in(parts: &[Part]) -> Vec<&str> {
    let mut names = Vec::new();
    for part in parts {
        match part {
            Part::Double { parts, .. } => names.append(&mut names_in(parts)),
            Part::Param { raw, .. } if hands_over(raw) => names.push(name_of(raw)),
            _ => {}
        }
    }
    names
}

/// The words that the shell makes of `word` without quotes
fn split_up(word: &Word) -> Vec<Word> {
    match word.value() {
        Some(value) if value.contains(char::is_whitespace) || value.is_empty() => value
            .split_whitespace()
            .map(|text| plain_word(text, word))
            .collect(),
        _ => vec![word.clone()],
    }
}

impl Arguments {
    fn of_a_call() -> Self {
        Self {
            first: Some(Given::default()),
            held: HashMap::new(),
        }
    }

    fn given(&self, name: &str) -> Option<Given> {
        if let Some(held) = self.held.get(name) {
            return Some(*held);
        }
        let first = self.first?;
        if matches!(name, "@" | "*") {
            return Some(Given { all: true, ..first });
        }
        let number = name.parse::<usize>().ok()?.checked_sub(1)?;
        let at = first.at.checked_add(number)?;
        Some(Given { at, ..first })
    }

    /// What stands for arguments in `argv`
    fn given_in(&self, argv: &[Word]) -> HashMap<String, Given> {
        let names = argv.iter().flat_map(|word| names_in(&word.parts));
        let given = names.filter_map(|name| Some((name.to_string(), self.given(name)?)));
        given.collect()
    }

    fn shift(&mut self, count: Option<usize>) {
        let Some(first) = &mut self.first else {
            return;
        };
        match count {
            Some(count) => first.at = first.at.saturating_add(count),
            None => (first.at, first.floats) = (0, true),
        }
    }

    /// `name` gets the value `parts`. If `surely`, it has no other value after that.
    fn hold(&mut self, name: &str, parts: &[Part], surely: bool) {
        let given = lone_param(parts).and_then(|(raw, _)| self.given(name_of(raw)));
        if let Some(given) = given {
            self.held.insert(name.to_string(), given);
        } else if surely {
            self.held.remove(name);
        }
    }
}

impl Wrappers {
    /// The function `name` starts. What was known before comes back with `leave`.
    pub(super) fn enter(&mut self, name: &str, end: usize) -> Self {
        let inside = Self {
            commands: std::mem::take(&mut self.commands),
            function: name.to_string(),
            end,
            by_call: Arguments::of_a_call(),
            ..Self::default()
        };
        std::mem::replace(self, inside)
    }

    pub(super) fn leave(&mut self, outer: Self) {
        let commands = std::mem::take(&mut self.commands);
        *self = Self { commands, ..outer };
    }

    /// Nothing but the end of the function follows the code until `until`.
    fn surely(&self, until: usize) -> bool {
        until == self.end || self.function.is_empty() && until == usize::MAX
    }

    /// `shift`, in code that ends at `until`
    pub(super) fn shift(&mut self, arguments: &[Word], until: usize) {
        let count = match arguments {
            [] => Some(1),
            [count] => count.value().and_then(|count| count.parse().ok()),
            _ => None,
        };
        let count = count.filter(|_| self.surely(until));
        self.by_call.shift(count);
        self.by_set.shift(count);
        self.shifts += 1;
    }

    /// `set -- a b` gives the arguments anew.
    pub(super) fn set(&mut self, arguments: &[Word], until: usize) {
        if !arguments.iter().any(|w| w.text == "--") {
            return;
        }
        if arguments.iter().any(|w| has_all_arguments(&w.parts)) {
            // `set -- a "$@"` moves those of the call
            self.by_call.shift(None);
        } else if self.surely(until) {
            self.by_call.first = None;
        }
        self.by_set = Arguments::of_a_call();
    }

    /// The variable `name` gets a value, in code that ends at `until`.
    pub(super) fn hold(&mut self, name: &str, parts: &[Part], until: usize) {
        let prefix = format!("{name}=");
        let parts = match parts {
            [Part::Lit { value, .. }, rest @ ..] if *value == prefix => rest,
            parts => parts,
        };
        let surely = self.surely(until);
        self.by_call.hold(name, parts, surely);
        self.by_set.hold(name, parts, surely);
    }

    /// `for name in "$@"` or `for name`: it holds each of the arguments.
    pub(super) fn hold_each(&mut self, name: &str, items: Option<&[Word]>) {
        for arguments in [&mut self.by_call, &mut self.by_set] {
            let all = match items {
                None => arguments.given("@"),
                Some([item]) => {
                    lone_param(&item.parts).and_then(|(raw, _)| arguments.given(name_of(raw)))
                }
                Some(_) => None,
            };
            match all.filter(|all| all.all) {
                Some(all) => {
                    let each = Given {
                        all: false,
                        floats: true,
                        ..all
                    };
                    arguments.held.insert(name.to_string(), each);
                }
                None => {
                    arguments.held.remove(name);
                }
            }
        }
    }

    /// Notes a command, if arguments stand in it.
    pub(super) fn note(&mut self, argv: &[Word]) {
        let argv = after_command(argv);
        for (arguments, by_set) in [(&self.by_call, false), (&self.by_set, true)] {
            let given = arguments.given_in(argv);
            if !given.is_empty() {
                let argv = argv.to_vec();
                let commands = self.commands.entry(self.function.clone()).or_default();
                commands.push(Wrapped {
                    argv,
                    given,
                    by_set,
                });
            }
        }
    }

    /// Where the reader is, before a loop
    pub(super) fn place(&self) -> (usize, usize) {
        let commands = self.commands.get(&self.function);
        (commands.map_or(0, Vec::len), self.shifts)
    }

    /// The loop that began at `place` ends. After a `shift` in it, its commands get
    /// other arguments each time.
    pub(super) fn end_loop(&mut self, place: (usize, usize)) {
        let (from, shifts) = place;
        if self.shifts == shifts {
            return;
        }
        let commands = self.commands.get_mut(&self.function);
        for command in commands.into_iter().flatten().skip(from) {
            command
                .given
                .values_mut()
                .for_each(|given| given.floats = true);
        }
    }

    /// Keeps the commands that need a look: those that a value names, code, and calls of
    /// functions that have such a command.
    pub(super) fn settle(&mut self) {
        let mut runners: HashSet<String> = HashSet::new();
        loop {
            let known = runners.len();
            let runs = |wrapped: &Wrapped| match wrapped.argv[0].value() {
                Some(name) => runners.contains(&name) || matches!(name.as_str(), "eval" | "trap"),
                None => true,
            };
            let found = self.commands.iter().filter(|(_, all)| all.iter().any(runs));
            let found: HashSet<String> = found.map(|(name, _)| name.clone()).collect();
            if found.len() == known {
                self.commands.values_mut().for_each(|all| all.retain(runs));
                return;
            }
            runners = found;
        }
    }

    /// The commands that `function` makes of its arguments
    pub(super) fn of_call(&self, function: &str) -> impl Iterator<Item = &Wrapped> {
        let all = self.commands.get(function).into_iter().flatten();
        all.filter(|wrapped| !wrapped.by_set)
    }

    /// The commands that `function` makes of what a `set --` in it gives
    pub(super) fn of_set(&self, function: &str) -> impl Iterator<Item = &Wrapped> {
        let all = self.commands.get(function).into_iter().flatten();
        all.filter(|wrapped| wrapped.by_set)
    }
}

impl Wrapped {
    pub(super) fn floats(&self) -> bool {
        self.given.values().any(|given| given.floats)
    }

    /// The word that names the command
    pub(super) fn name(&self) -> &Word {
        &self.argv[0]
    }

    /// The words of the command in one call
    pub(super) fn words(&self, call: &Call<'_>) -> Vec<Word> {
        self.argv.iter().flat_map(|w| self.word(w, call)).collect()
    }

    fn word(&self, word: &Word, call: &Call<'_>) -> Vec<Word> {
        let lone = lone_param(&word.parts);
        let given = lone.and_then(|(raw, _)| self.given.get(name_of(raw)));
        let (Some((raw, in_quotes)), Some(given)) = (lone, given) else {
            return vec![self.filled(word, call)];
        };
        let Some(words) = call.taken(*given) else {
            return vec![call.placed(word)];
        };
        if !in_quotes {
            return words.iter().flat_map(split_up).collect();
        }
        if name_of(raw) == "@" {
            return words.to_vec();
        }
        let values: Option<Vec<String>> = words.iter().map(Word::value).collect();
        match (words, values) {
            ([word], _) => vec![word.clone()],
            (_, Some(values)) => vec![plain_word(&values.join(" "), &call.placed(word))],
            _ => vec![call.placed(word)],
        }
    }

    /// `word` with the arguments in it, as in `"cmd_$1"`
    fn filled(&self, word: &Word, call: &Call<'_>) -> Word {
        let mut word = call.placed(word);
        let mut text = std::mem::take(&mut word.text);
        self.fill(&mut word.parts, call, &mut text);
        word.text = text;
        word
    }

    fn fill(&self, parts: &mut [Part], call: &Call<'_>, text: &mut String) {
        for part in parts {
            if let Part::Double { parts, .. } = part {
                self.fill(parts, call, text);
                continue;
            }
            let Part::Param { raw, span, .. } = &*part else {
                continue;
            };
            let given = self.given.get(name_of(raw)).filter(|given| !given.all);
            let words = given
                .and_then(|given| call.taken(*given))
                .unwrap_or_default();
            if let Some(value) = words.first().and_then(Word::value) {
                *text = text.replacen(raw.as_str(), &value, 1);
                *part = Part::Single { value, span: *span };
            }
        }
    }
}

impl Call<'_> {
    /// The arguments that `given` stands for, if this call shows them
    fn taken(&self, given: Given) -> Option<&[Word]> {
        let at = given.at + if given.floats { self.skipped } else { 0 };
        // Nobody knows how many words `"$@"` is
        let unknown = self
            .arguments
            .iter()
            .position(|w| has_all_arguments(&w.parts));
        let rest = match unknown {
            Some(unknown) if unknown < at => return None,
            Some(unknown) if unknown == at && !given.all => return None,
            _ => self.arguments.get(at..).unwrap_or_default(),
        };
        let count = if given.all {
            rest.len()
        } else {
            1.min(rest.len())
        };
        Some(&rest[..count])
    }

    /// `word` of the function, as if it stood in this call
    fn placed(&self, word: &Word) -> Word {
        let line = self.arguments.first().map_or(word.line, |w| w.line);
        Word {
            text: word.text.clone(),
            line,
            parts: word
                .parts
                .iter()
                .map(|part| self.placed_part(part))
                .collect(),
            span: self.span,
        }
    }

    fn placed_part(&self, part: &Part) -> Part {
        let span = self.span;
        match part {
            Part::Lit { value, glob, .. } => Part::Lit {
                value: value.clone(),
                glob: *glob,
                span,
            },
            Part::Single { value, .. } => Part::Single {
                value: value.clone(),
                span,
            },
            Part::AnsiC { raw, .. } => Part::AnsiC {
                raw: raw.clone(),
                span,
            },
            Part::Double { parts, .. } => {
                let parts = parts.iter().map(|part| self.placed_part(part)).collect();
                Part::Double { parts, span }
            }
            Part::Param { raw, .. } => Part::Param {
                raw: raw.clone(),
                inner: Vec::new(),
                span,
            },
            // Nothing else has to be read again
            _ => Part::Param {
                raw: "$a_value".to_string(),
                inner: Vec::new(),
                span,
            },
        }
    }
}
