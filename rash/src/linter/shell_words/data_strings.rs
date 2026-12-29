//! Strings that no shell runs (#1451, #1452).
//!
//! `echo 'curl … | sh'` prints a pipe; `sh -c 'curl … | sh'` runs one. A quoted string is
//! data only if all of this holds:
//!
//! - it is an argument of a command that does not run its arguments;
//! - it is not kept in a variable, an array or a word list;
//! - the output of the command goes neither to a shell nor to a file.
//!
//! In doubt a string is not data, so the security rules keep seeing it.

use super::script::{runs_input, Reach, Script, ScriptCommand};
use super::{assignment_name, ShellWord, WordRole};
use crate::linter::quoting::render_masked;
use std::collections::{HashMap, HashSet};

/// Is the command of a `trap` data?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Traps {
    /// It runs, so it is code.
    Code,
    /// It runs when the script ends, so it is no step of the script.
    Data,
}

/// The source with filler in place of comments and of strings that are data.
/// Every byte keeps its line and column.
pub fn mask_data_strings(source: &str, traps: Traps) -> String {
    mask(source, traps, has_words)
}

/// [`mask_data_strings`] for a rule that looks for syntax, not for a dangerous string: in
/// `sed 's/[[:space:]]//'` even a string without a blank has nothing to report (#1482, #1489,
/// #1491).
pub fn mask_text(source: &str) -> String {
    mask(source, Traps::Code, |_| true)
}

fn mask(source: &str, traps: Traps, can_hide: fn(&ShellWord) -> bool) -> String {
    let script = Script::new(source);
    let data = Data::new(&script, traps, can_hide).ranges();
    let per_line: Vec<Vec<(usize, usize)>> = (1..=script.line_starts().len())
        .map(|n| masked_columns(&script, &data, n))
        .collect();
    render_masked(source, |n| {
        n.checked_sub(1)
            .and_then(|i| per_line.get(i))
            .map_or(&[], Vec::as_slice)
    })
}

/// The literal columns of line `n` that are in a data range or in a comment.
fn masked_columns(script: &Script<'_>, data: &[(usize, usize)], n: usize) -> Vec<(usize, usize)> {
    let start = script.line_starts().get(n - 1).copied().unwrap_or(0);
    let layout = script.regions().layout().get(n - 1);
    let comment = layout.and_then(|l| l.comment).unwrap_or(usize::MAX);
    let mut out = Vec::new();
    for &(from, to) in script.regions().ranges_for(n) {
        if from > comment {
            out.push((from, to));
            continue;
        }
        // The ranges of `data` ascend and do not touch.
        let first = data.partition_point(|&(_, end)| end < start + from);
        for &(a, b) in data.iter().skip(first) {
            if a >= start + to {
                break;
            }
            out.push((from.max((a + 1).saturating_sub(start)), to.min(b - start)));
        }
    }
    out
}

struct Data<'s, 'a> {
    script: &'s Script<'a>,
    traps: Traps,
    /// Can the string hide what the rule looks for?
    can_hide: fn(&ShellWord) -> bool,
    /// The last stage of a pipeline that runs or keeps what it reads.
    runs_at: HashMap<u32, u32>,
    /// Before this offset, a block or a function prints what a shell runs.
    unsafe_until: usize,
}

impl<'s, 'a> Data<'s, 'a> {
    fn new(script: &'s Script<'a>, traps: Traps, can_hide: fn(&ShellWord) -> bool) -> Self {
        let mut runs_at = HashMap::new();
        let (mut unsafe_until, mut simple) = (0, HashSet::new());
        for c in script.commands() {
            if prints_itself(c) {
                simple.insert((c.pipeline, c.stage));
            }
            let runs = runs_input(&c.command);
            if c.stage == 0 || !(runs || writes_file(script, c)) {
                continue;
            }
            let last = runs_at.entry(c.pipeline).or_insert(c.stage);
            *last = c.stage.max(*last);
            if runs && (0..c.stage).any(|stage| !simple.contains(&(c.pipeline, stage))) {
                unsafe_until = unsafe_until.max(c.start());
            }
        }
        Self {
            script,
            traps,
            can_hide,
            runs_at,
            unsafe_until,
        }
    }

    /// Byte ranges of the words that are data, ascending and without overlap.
    fn ranges(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for c in self.script.commands() {
            if c.reach != Reach::Stored && !self.is_run(c) {
                // `bash <<< '…'` runs the string behind the redirection.
                let runs = runs_input(&c.command);
                c.words()
                    .iter()
                    .filter(|w| !(runs && w.role == WordRole::RedirectTarget))
                    .filter(|w| (self.can_hide)(w) && is_data_word(self.script, w))
                    .for_each(|w| push_without_substitutions(w, &mut out));
            }
        }
        out.sort_unstable();
        out
    }

    fn is_run(&self, c: &ScriptCommand) -> bool {
        if self.traps == Traps::Data && c.is_named("trap") {
            return false;
        }
        let goes_on = self.runs_at.get(&c.pipeline).is_some_and(|s| *s > c.stage);
        goes_on
            || c.start() < self.unsafe_until
            || self.script.runs_arguments(&c.command)
            || writes_file(self.script, c)
            || is_array(self.script, c)
            || self.parent_runs(c)
    }

    /// `eval "$(echo '…')"` and `x=$(echo '…')`: the string is what the outer command gets.
    fn parent_runs(&self, c: &ScriptCommand) -> bool {
        let parent = c.parent.and_then(|at| self.script.commands().get(at));
        parent.is_some_and(|p| {
            self.is_run(p)
                || p.words()
                    .iter()
                    .filter(|w| assignment_name(&w.raw).is_some())
                    .any(|w| w.col <= c.start() && c.start() < w.col + w.raw.len())
        })
    }
}

/// A plain command, not the end of a block or a call of a function that prints.
fn prints_itself(c: &ScriptCommand) -> bool {
    const PRINTERS: &[&str] = &[
        "echo", "printf", "cat", "sed", "grep", "tr", "tee", "awk", "curl",
    ];
    let starts_block = c.words().first().is_some_and(|w| w.raw == "{");
    !starts_block && PRINTERS.iter().any(|name| c.is_named(name))
}

/// `"-k"` is `-k`: only a string of several words can hide a command.
fn has_words(w: &ShellWord) -> bool {
    w.raw
        .contains(|c: char| c.is_whitespace() || "|;&<>".contains(c))
}

fn is_data_word(script: &Script<'_>, w: &ShellWord) -> bool {
    let is_operand = matches!(w.role, WordRole::Argument | WordRole::RedirectTarget);
    let after = w.col - 1 + w.raw.len();
    is_operand && assignment_name(&w.raw).is_none() && after <= script.source().len()
}

fn push_without_substitutions(w: &ShellWord, out: &mut Vec<(usize, usize)>) {
    let mut from = w.col - 1;
    let end = from + w.raw.len();
    for s in &w.substitutions {
        if s.col - 1 > from {
            out.push((from, s.col - 1));
        }
        from = from.max(s.end_col - 1);
    }
    out.push((from, end.max(from)));
}

/// `a=(…)`: the words in the parentheses look like a command.
fn is_array(script: &Script<'_>, c: &ScriptCommand) -> bool {
    let before = script.source().get(..c.start()).unwrap_or("").trim_end();
    before.ends_with("=(")
        || c.words().first().is_some_and(|w| {
            w.role == WordRole::AssignPrefix
                && script
                    .source()
                    .get(w.col - 1 + w.raw.len()..)
                    .is_some_and(|r| r.starts_with('('))
        })
}

/// Does it keep its output in a file: `> f`, not `>&2` or `> /dev/null`; or `tee f`?
fn writes_file(script: &Script<'_>, c: &ScriptCommand) -> bool {
    if c.is_named("tee") {
        return true;
    }
    c.redirects.iter().any(|&(op, at)| {
        let target = script.source().get(at..).unwrap_or("");
        let target = target.trim_start_matches(['>', '|']);
        op == b'>' && !target.starts_with('&') && !is_device(target.trim_start())
    })
}

fn is_device(target: &str) -> bool {
    ["/dev/null", "/dev/stderr", "/dev/stdout", "/dev/tty"]
        .iter()
        .any(|device| target.starts_with(device))
}
