//! Which variables a `case` proves to be one of a few plain names (#1471).
//!
//! ```sh
//! case $1 in
//!     02 | 05) ;;
//!     *) exit 1 ;;
//! esac
//! cp "$1" out/
//! ```
//!
//! A finding that goes because of a guard that does not hold is a hole, so the guard must be
//! certain: the `case` stands at the top level and always runs, its last arm is `*` and exits,
//! each other pattern is a literal name, and nothing in an arm, a loop or a function can give
//! the variable a new value.
use crate::linter::constants::writes_any_name;
use crate::linter::shell_words::{assignment_name, Script, ScriptCommand, ShellWord};

/// Names that a command can write without naming them.
const SPECIAL: [&str; 4] = ["REPLY", "OPTARG", "OPTIND", "MAPFILE"];

/// The 0-based line of each such `esac`, and the variable.
pub(super) fn checked_names(script: &Script<'_>) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for &(start, end) in script.cases() {
        if let Some(name) = checked_name(script, start, end) {
            out.push((script.position(end).0 - 1, name));
        }
    }
    out
}

fn checked_name(script: &Script<'_>, start: usize, end: usize) -> Option<String> {
    let head = script.code().find(|c| c.start() == start)?;
    let [_, subject] = head.words() else {
        return None;
    };
    let name = lone_variable(subject)?;
    // The `case` itself is the one block around its head.
    let always_runs = head.blocks.len() == 1 && !head.guarded && ends_line(script.source(), end);
    let holds = always_runs
        && allows_only_names(script, start, end)
        && !script.commands().iter().any(|c| may_change(c, name, end));
    holds.then(|| name.to_string())
}

/// `$name`, `${name}` or one of them in double quotes, and nothing else.
fn lone_variable(word: &ShellWord) -> Option<&str> {
    let [e] = word.expansions.as_slice() else {
        return None;
    };
    let raw = word.raw.trim_matches('"');
    let is_lone = raw == format!("${}", e.name) || raw == format!("${{{}}}", e.name);
    let is_name = e
        .name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let is_own = !SPECIAL.contains(&e.name.as_str());
    (is_lone && is_name && is_own).then_some(e.name.as_str())
}

/// Is there nothing behind `esac`? In `esac | cat` and `esac &` the `case` runs in a subshell.
fn ends_line(source: &str, end: usize) -> bool {
    let rest = source.get(end..).and_then(|s| s.lines().next());
    let rest = rest.unwrap_or("").trim_start().trim_start_matches(';');
    rest.trim().is_empty() || rest.trim_start().starts_with('#')
}

fn allows_only_names(script: &Script<'_>, start: usize, end: usize) -> bool {
    let patterns = script.case_patterns().iter();
    let patterns: Vec<_> = patterns.filter(|p| (start..end).contains(&p.col)).collect();
    let Some((default, names)) = patterns.split_last() else {
        return false;
    };
    let mut default_arm = script
        .code()
        .filter(|c| (default.col..end).contains(&c.start()));
    default.raw == "*"
        && names.iter().all(|p| is_plain_name(&p.raw))
        && default_arm.any(|c| c.is_named("exit") && c.blocks.len() == 1 && !c.guarded)
}

fn is_plain_name(pattern: &str) -> bool {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b"_.-+@:".contains(&b);
    let name = pattern.trim_matches(['"', '\'']);
    !matches!(name, "" | "." | "..") && name.bytes().all(is_plain)
}

/// Can `c` change `name` where the pass over the lines does not see it? It sees an assignment
/// and a `shift` at the top level behind the guard. It does not see one in an arm, nor one
/// that a loop or a function runs before the use.
fn may_change(c: &ScriptCommand, name: &str, end: usize) -> bool {
    let command = c.command.name.as_deref();
    let moves_parameters = matches!(command, Some("shift" | "set"));
    let is_seen = c.start() >= end && c.blocks.is_empty() && !c.guarded;
    if is_seen && (moves_parameters || command.is_none()) {
        return false;
    }
    // They run text that is not in this file. The lexer reads `eval` as a prefix.
    let runs_text =
        matches!(command, Some("source" | ".")) || c.words().iter().any(|w| w.literal == "eval");
    if moves_parameters || runs_text {
        return true;
    }
    // A `1` is a number: no other word names a parameter.
    let is_parameter = name.starts_with(|c: char| c.is_ascii_digit());
    !is_parameter && (writes_any_name(c) || c.words().iter().any(|w| names(w, name)))
}

/// `f`, `-vf`, `f=x` also in quotes or in a longer text, and `r=f`, which may be a reference
/// (`declare -n r=f`).
fn names(word: &ShellWord, name: &str) -> bool {
    let text = word.literal.as_str();
    let is_name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let is_target = |before: &str| {
        let before = before.strip_suffix(name);
        before.is_some_and(|b| !b.ends_with(is_name_char))
    };
    text == name
        || text.strip_prefix("-v") == Some(name)
        || assignment_name(&word.raw) == Some(name)
        || text
            .match_indices('=')
            .any(|(at, _)| is_target(text.get(..at).unwrap_or("")))
        || text.split_once('=').is_some_and(|(_, value)| value == name)
}

#[cfg(test)]
#[path = "case_guard_tests.rs"]
mod tests;
