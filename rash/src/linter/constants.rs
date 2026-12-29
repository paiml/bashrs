//! Values that no one outside the script can choose (#1469, #1470).
//!
//! The security rules may stay silent about a variable only if the file proves its value: every
//! binding of the name in the file is a constant, and one of them always runs before the use.
//! Everything else, unknown names included, is not proven.

use super::arrays::is_name;
use super::shell_words::{
    assignment_name, Expansion, Reach, Script, ScriptCommand, ShellWord, WordRole,
};
use std::collections::{HashMap, HashSet};

/// An assignment `name=value`.
struct Binding {
    offset: usize,
    blocks: Vec<u32>,
    always_runs: bool,
    /// The names in a value of plain text, `/var/${x}.pid`. `None` if the value has anything that
    /// the shell may split or expand to file names.
    parts: Option<Vec<String>>,
}

/// The names whose every binding in the file is a constant.
pub struct Constants {
    bindings: HashMap<String, Vec<Binding>>,
    /// The script sets `IFS` to something that can be part of a plain value: `IFS=/`.
    splits_text: bool,
}

/// Commands that write to the names in their arguments.
const WRITERS: &[&str] = &[
    "read",
    "readarray",
    "mapfile",
    "getopts",
    "printf",
    "let",
    "unset",
    "for",
    "select",
    "wait",
    "coproc",
];

/// Commands whose `name=value` arguments are assignments, and whose bare names are not.
const DECLARERS: &[&str] = &["export", "readonly", "local", "declare", "typeset"];

/// Commands that say where the script is, if they are given nothing but `$0`.
const LOCATORS: &[&str] = &["cd", "dirname", "pwd", "readlink", "realpath"];

impl Constants {
    pub fn new(script: &Script<'_>) -> Self {
        let mut out = Self {
            bindings: HashMap::new(),
            splits_text: false,
        };
        // `eval` may assign anything.
        let evals = |c: &ScriptCommand| c.words().iter().any(|w| w.literal == "eval");
        if script
            .commands()
            .iter()
            .any(|c| evals(c) || writes_any_name(c))
        {
            return out;
        }
        let mut unproven = names_in_arithmetic(script.source());
        let mut values: Vec<(String, &ShellWord, usize)> = Vec::new();
        for (at, c) in script.commands().iter().enumerate() {
            out.record_command_assignments(script, at, c, &mut unproven, &mut values);
        }
        out.bindings.retain(|name, _| !unproven.contains(name));
        out.drop_dependents(script, &values);
        out
    }

    fn record_command_assignments<'a>(
        &mut self,
        script: &Script<'a>,
        at: usize,
        c: &'a ScriptCommand,
        unproven: &mut HashSet<String>,
        values: &mut Vec<(String, &'a ShellWord, usize)>,
    ) {
        unproven.extend(written_names(c));
        for w in c
            .words()
            .iter()
            .filter(|w| is_assignment(c, w) && !word_in_array_literal(script, c, w))
        {
            let Some((name, value)) = w.raw.split_once('=') else {
                continue;
            };
            self.splits_text |= name == "IFS" && splits_text(value);
            if !is_name(name) || is_list(script, w) {
                unproven.insert(target_name(&w.raw));
                continue;
            }
            values.push((name.to_string(), w, at));
            self.bindings
                .entry(name.to_string())
                .or_default()
                .push(Binding {
                    offset: w.col - 1,
                    blocks: c.blocks.clone(),
                    // `A=1 cmd` sets A for `cmd` alone.
                    always_runs: !c.guarded
                        && c.reach == Reach::Code
                        && (c.command.name.is_none() || w.role != WordRole::AssignPrefix),
                    parts: names_in_text(value),
                });
        }
    }

    /// Drop a name when a value of it is not constant, until nothing changes.
    fn drop_dependents(&mut self, script: &Script<'_>, values: &[(String, &ShellWord, usize)]) {
        loop {
            let open = values.iter().find(|(name, value, at)| {
                self.bindings.contains_key(name) && !self.is_constant(script, value, *at)
            });
            let Some((name, ..)) = open else { return };
            self.bindings.remove(name);
        }
    }

    fn is_constant(&self, script: &Script<'_>, value: &ShellWord, at: usize) -> bool {
        // In `a=$a` the assignment is no proof of its own value.
        let start = value.col - 1;
        let known = |e: &Expansion| is_plain(e) && self.is_proven(script, &e.name, start);
        value.raw.matches('$').count() == dollars(value)
            && !value.raw.contains('`')
            && value.expansions.iter().all(known)
            && value
                .substitutions
                .iter()
                .all(|s| self.is_own_directory(script, s, at, start))
    }

    /// `$(cd "$(dirname "$0")" && pwd)`: only locators, only on `$0` and constants.
    fn is_own_directory(
        &self,
        script: &Script<'_>,
        sub: &Expansion,
        at: usize,
        start: usize,
    ) -> bool {
        let commands = script.commands().iter().skip(at);
        let inside = commands
            .filter(|c| c.reach == Reach::Code)
            .filter(|c| (sub.col..sub.end_col).contains(&c.start()));
        // `$(pwd)` and `$(realpath .)` say where the caller is, not where the script is.
        let mut names_script = false;
        for c in inside {
            let name = c.command.name.as_deref().unwrap_or("");
            let expansions = c.words().iter().flat_map(|w| &w.expansions);
            let is_known = |e: &Expansion| {
                matches!(
                    e.text.as_str(),
                    "$0" | "${BASH_SOURCE[0]}" | "$BASH_SOURCE" | "${BASH_SOURCE}"
                ) || (is_plain(e) && self.is_proven(script, &e.name, start))
            };
            let mut expansions = expansions.peekable();
            names_script |= expansions.peek().is_some();
            if !LOCATORS.contains(&name) || !expansions.all(is_known) {
                return false;
            }
        }
        names_script
    }

    /// Is `$name` at `offset` always a constant?
    pub fn is_proven(&self, script: &Script<'_>, name: &str, offset: usize) -> bool {
        let Some(bindings) = self.bindings.get(name) else {
            return false;
        };
        let user = script.commands().iter().rev().find(|c| c.start() <= offset);
        let blocks = user.map_or(&[][..], |c| c.blocks.as_slice());
        bindings
            .iter()
            .any(|b| b.always_runs && b.offset < offset && blocks.starts_with(&b.blocks))
    }

    /// Is `$name` at `offset` always one word, with no blank and no `*`, whatever runs before?
    pub fn is_whole(&self, script: &Script<'_>, name: &str, offset: usize) -> bool {
        !self.splits_text && self.is_text(name, 0) && self.is_proven(script, name, offset)
    }

    /// Is every value of `name` plain text, and every value of the names in it?
    fn is_text(&self, name: &str, depth: usize) -> bool {
        // `a=$b` with `b=$a` would never end.
        const MAX_DEPTH: usize = 8;
        let is_text = |b: &Binding| {
            let mut parts = b.parts.iter().flatten();
            b.parts.is_some() && parts.all(|part| self.is_text(part, depth + 1))
        };
        depth < MAX_DEPTH
            && self
                .bindings
                .get(name)
                .is_some_and(|b| b.iter().all(is_text))
    }

    /// Is every expansion in `text`, which stands at `offset`, always a constant?
    pub fn proves(&self, script: &Script<'_>, text: &str, offset: usize) -> bool {
        !text.contains('`')
            && text.match_indices('$').all(|(at, _)| {
                if text.get(..at).is_some_and(|t| t.ends_with('\\')) {
                    return true;
                }
                let name = expanded_name(text.get(at + 1..).unwrap_or(""));
                name.is_some_and(|name| self.is_proven(script, name, offset + at))
            })
    }
}

fn is_text(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_-./:@%+,=".contains(c)
}

/// `x` for `/var/run/${x}.pid`, with or without double quotes. `None` for the empty value, which
/// is no word at all, and for all that is more than plain text and names.
fn names_in_text(value: &str) -> Option<Vec<String>> {
    let inner = ['"', '\''].iter().find_map(|q| {
        let rest = value.strip_prefix(*q)?;
        rest.strip_suffix(*q)
    });
    let mut rest = inner.unwrap_or(value);
    if rest.is_empty() || (value.starts_with('\'') && rest.contains('$')) {
        return None;
    }
    let mut names = Vec::new();
    while let Some((text, tail)) = rest.split_once('$') {
        if !text.chars().all(is_text) {
            return None;
        }
        let name = expanded_name(tail)?;
        let braces = if tail.starts_with('{') { 2 } else { 0 };
        rest = tail.get(name.len() + braces..)?;
        names.push(name.to_string());
    }
    rest.chars().all(is_text).then_some(names)
}

/// Can this value of `IFS` split a value of plain text? `$'\n\t'` cannot, `:` can.
fn splits_text(ifs: &str) -> bool {
    let blanks = ["\\n", "\\t", "\\r"];
    let rest = blanks.iter().fold(ifs.to_string(), |t, b| t.replace(b, ""));
    rest.contains(is_text)
}

/// `NAME` in `NAME…` or in `{NAME}…`; `None` for anything that is more than a plain name.
fn expanded_name(text: &str) -> Option<&str> {
    let (body, close) = match text.strip_prefix('{') {
        Some(rest) => (rest, "}"),
        None => (text, ""),
    };
    let end = body
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    let (name, rest) = body.split_at(end);
    (is_name(name) && rest.starts_with(close)).then_some(name)
}

/// `$x` or `${x}`, without an operator.
fn is_plain(e: &Expansion) -> bool {
    e.text == format!("${}", e.name) || e.text == format!("${{{}}}", e.name)
}

/// The `$` that the expansions and substitutions of a word account for.
fn dollars(w: &ShellWord) -> usize {
    let known = w.substitutions.iter().chain(&w.expansions);
    known.map(|e| e.text.matches('$').count()).sum()
}

fn is_assignment(c: &ScriptCommand, w: &ShellWord) -> bool {
    w.role == WordRole::AssignPrefix
        || (DECLARERS.iter().any(|d| c.is_named(d)) && assignment_name(&w.raw).is_some())
}

fn word_in_array_literal(script: &Script<'_>, c: &ScriptCommand, w: &ShellWord) -> bool {
    if w.role == WordRole::AssignPrefix {
        return false;
    }
    let pos = w.col.saturating_sub(1);
    c.words()
        .iter()
        .take_while(|prev| prev.col < w.col)
        .filter(|prev| is_list(script, prev))
        .any(|prev| {
            let open = prev.col.saturating_sub(1) + prev.raw.len();
            let close = crate::linter::shell_words::find_close_simple(
                script.source().as_bytes(),
                open,
                b'(',
                b')',
            );
            pos > open && pos < close
        })
}

/// `x=(…)`: the lexer ends the word before the parenthesis.
fn is_list(script: &Script<'_>, w: &ShellWord) -> bool {
    let after = script.source().get(w.col - 1 + w.raw.len()..);
    w.raw.ends_with('=') && after.is_some_and(|t| t.starts_with('('))
}

/// `x` in `x+=1` and `x[1]=2`.
fn target_name(raw: &str) -> String {
    raw.chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

/// Does the command write to a name that only the running script knows: `read "$1"`?
pub(super) fn writes_any_name(c: &ScriptCommand) -> bool {
    let has = |list: &[&str]| c.words().iter().any(|w| list.contains(&w.literal.as_str()));
    let writes = has(DECLARERS)
        || has(&["read", "readarray", "mapfile", "getopts"])
        || has(&["printf"]) && has(&["-v"]);
    let is_open = |w: &ShellWord| w.raw.trim_start_matches('"').starts_with(['$', '`']);
    writes && c.words().iter().any(is_open)
}

/// `a` at the end of `cd /; a`.
fn last_name(text: &str) -> String {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let start = text.trim_end_matches(is_name).len();
    text.get(start..).unwrap_or("").to_string()
}

/// Names that a command writes in another way than by `name=value`.
fn written_names(c: &ScriptCommand) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // `${x:=…}` and `${x=…}`.
    for e in c.words().iter().flat_map(|w| &w.expansions) {
        if e.text.contains('=') {
            out.push(e.name.clone());
        }
    }
    let literals = || c.words().iter().map(|w| w.literal.as_str());
    if c.is_named("trap") {
        let assigned = |l: &str| l.split('=').map(last_name).collect::<Vec<_>>();
        out.extend(literals().flat_map(assigned));
    }
    let is_writer = literals().any(|l| WRITERS.contains(&l));
    let is_declarer = literals().any(|l| DECLARERS.contains(&l));
    if is_writer || is_declarer {
        // `declare "a=$1"` is one word in quotes. In `declare -n r=a`, `r` is another name of `a`.
        let words = c.words().iter().filter(|w| !is_assignment(c, w));
        out.extend(words.map(|w| target_name(&w.literal)));
        let values = literals().filter_map(|l| l.split_once('='));
        out.extend(values.map(|(_, value)| value.to_string()));
    }
    if is_writer {
        out.extend(literals().map(|l| target_name(l.trim_start_matches("-v"))));
    }
    out
}

/// Every name on a line with `((`: arithmetic assigns without `name=`.
fn names_in_arithmetic(source: &str) -> HashSet<String> {
    source
        .lines()
        .filter(|line| line.contains("(("))
        .flat_map(|line| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
        .filter(|name| is_name(name))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
