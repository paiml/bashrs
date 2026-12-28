//! What the programs of the corpus do as plain Rust, and whether their scripts do the same (#1388).
//!
//! `registry/rust_outcomes.jsonl` has the recorded outcomes. The first line has a hash of all
//! programs. A program without a line of its own prints nothing and ends with 0. A line without an
//! outcome is a program that `rustc` does not accept, or that only declares a command, like
//! `fn helm(args: &str) {}`: in Rust that call does nothing.
//!
//! After a change of the corpus, record again:
//! `cargo test -p bashrs --release --lib corpus::behavior -- --ignored`

use super::registry::corpus_entries;
use super::{CorpusEntry, CorpusFormat};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The seconds that a script may take. `rustc` needs none for these programs, a shell some.
pub(crate) const PATIENCE: &str = "10";

const RECORDED: &str = include_str!("registry/rust_outcomes.jsonl");

/// What a program or a script did.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Outcome {
    pub(crate) code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Outcome {
    /// The script ended by itself, and the shell found nothing wrong with it.
    pub(crate) fn is_clean(&self) -> bool {
        self.code != 124 && !self.stderr.lines().any(is_shell_error)
    }
}

/// `sh: 3: x: parameter not set` from dash, or `sh: line 3: …` from bash.
fn is_shell_error(line: &str) -> bool {
    let Some((shell, rest)) = line.split_once(": ") else {
        return false;
    };
    let place = rest.split(": ").next().unwrap_or_default();
    let number = place.strip_prefix("line ").unwrap_or(place);
    matches!(shell, "sh" | "dash" | "bash")
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Record {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome: Option<Outcome>,
}

fn is_bash(entry: &CorpusEntry) -> bool {
    entry.format == CorpusFormat::Bash
}

/// What the program of `entry` does, if it is a program of the corpus and is plain Rust.
pub(crate) fn rust_outcome(entry: &CorpusEntry) -> Option<Outcome> {
    static PROGRAMS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static RECORDS: OnceLock<HashMap<String, Option<Outcome>>> = OnceLock::new();
    let programs = PROGRAMS.get_or_init(|| {
        let entries = corpus_entries().iter().map(|stored| &stored.entry);
        let bash = entries.filter(|entry| is_bash(entry));
        bash.map(|e| (e.id.as_str(), e.input.as_str())).collect()
    });
    // A test may have an entry with an `id` of the corpus and another program.
    if programs.get(entry.id.as_str()) != Some(&entry.input.as_str()) {
        return None;
    }
    let records = RECORDS.get_or_init(|| {
        let lines = RECORDED.lines().skip(1).enumerate();
        let records = lines.map(|(i, line)| {
            let record: Record = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("rust_outcomes.jsonl line {}: {e}", i + 2));
            (record.id, record.outcome)
        });
        records.collect()
    });
    let recorded = records.get(&entry.id).cloned();
    recorded.unwrap_or_else(|| Some(Outcome::default()))
}

#[cfg(test)]
#[path = "behavior_tests.rs"]
mod tests;
