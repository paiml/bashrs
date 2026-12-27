//! The names a script declares as arrays (#1447).
//!
//! A name is no evidence: `ids` is as often a string as a list. Only a declaration is.

use super::shell_words::{Script, ScriptCommand, ShellWord, WordRole};
use std::collections::HashSet;

/// Every name that `script` makes an array anywhere: `x=(…)`, `x[1]=…`, `declare -a x`,
/// `mapfile x`, `read -a x`.
pub fn declared(script: &Script<'_>) -> HashSet<String> {
    let mut out = HashSet::new();
    for c in script.code() {
        for w in c.words() {
            out.extend(literal_array(script, w));
        }
        out.extend(filled_by_builtin(c));
    }
    out
}

/// `x=(…)`, `x+=(…)` and `x[1]=…`.
fn literal_array(script: &Script<'_>, w: &ShellWord) -> Option<String> {
    let end = w
        .raw
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let (name, rest) = w.raw.split_at(end);
    let after = script.source().get(w.col - 1 + w.raw.len()..).unwrap_or("");
    let is_list = matches!(rest, "=" | "+=") && after.starts_with('(');
    let is_element = rest.starts_with('[') && rest.contains("]=");
    (is_name(name) && (is_list || is_element)).then(|| name.to_string())
}

fn filled_by_builtin(c: &ScriptCommand) -> Vec<String> {
    let has_a = |w: &&ShellWord| {
        w.raw.starts_with('-') && w.raw.trim_start_matches('-').contains(['a', 'A'])
    };
    let names = |words: &[&ShellWord]| -> Vec<String> {
        let names = words.iter().map(|w| w.raw.split('=').next().unwrap_or(""));
        names.filter(|n| is_name(n)).map(str::to_string).collect()
    };
    let args = c.words().iter().filter(|w| w.role == WordRole::Argument);
    let args: Vec<&ShellWord> = args.collect();
    match c.command.name.as_deref() {
        Some("declare" | "typeset" | "local" | "readonly" | "export") if args.iter().any(has_a) => {
            names(&args)
        }
        // Only the word after `-a` is an array.
        Some("read") => {
            let after = args.iter().skip_while(|w| !has_a(w)).nth(1);
            names(after.map_or(&[], std::slice::from_ref))
        }
        Some("mapfile" | "readarray") => names(&args),
        _ => Vec::new(),
    }
}

pub(crate) fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
#[path = "arrays_tests.rs"]
mod tests;
