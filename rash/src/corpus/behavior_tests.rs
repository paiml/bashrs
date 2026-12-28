#![allow(clippy::unwrap_used)]

use super::*;
use crate::corpus::runner_sandbox::Sandbox;
use crate::corpus::{CorpusRunner, CorpusTier};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn outcome(code: i32, stdout: &str, stderr: &str) -> Outcome {
    let (stdout, stderr) = (stdout.to_string(), stderr.to_string());
    Outcome {
        code,
        stdout,
        stderr,
    }
}

#[test]
fn test_1388_an_error_of_the_shell_is_not_clean() {
    for line in [
        "sh: 1: Syntax error: redirection unexpected",
        "sh: 44: docker: not found",
        "sh: 13: 1: parameter not set",
        "sh: 2: [: Illegal number: x",
        "sh: line 3: x: unbound variable",
        "bash: line 1: docker: command not found",
    ] {
        for code in [0, 2] {
            assert!(
                !outcome(code, "", &format!("a\n{line}\n")).is_clean(),
                "{line}"
            );
        }
    }
    for line in [
        "",
        "sh: usage",
        "error: 3: a",
        "sh: x1: a",
        "sh: : a",
        "ls: 1: a",
        "sh",
    ] {
        assert!(outcome(1, "", line).is_clean(), "{line}");
    }
    assert!(!outcome(124, "", "").is_clean());
}

fn entry(id: &str, input: &str) -> CorpusEntry {
    let text = String::new();
    let (tier, format) = (CorpusTier::Trivial, CorpusFormat::Bash);
    CorpusEntry::new(id, text.clone(), text.clone(), format, tier, input, text)
}

fn of_corpus(id: &str) -> &'static CorpusEntry {
    let mut entries = corpus_entries().iter().map(|stored| &stored.entry);
    entries.find(|entry| entry.id == id).unwrap()
}

#[test]
fn test_1388_the_outcome_belongs_to_the_program_of_the_corpus() {
    let usage = rust_outcome(of_corpus("B-17096"));
    assert_eq!(usage, Some(outcome(2, "usage: ...\n", "")));
    assert_eq!(rust_outcome(of_corpus("B-001")), Some(Outcome::default()));
    // It declares `echo`.
    assert_eq!(rust_outcome(of_corpus("B-002")), None);
    assert_eq!(rust_outcome(&entry("B-17096", "fn main() {}")), None);
    assert_eq!(rust_outcome(&entry("no-such-id", "fn main() {}")), None);
}

#[test]
fn test_1388_a_script_has_to_do_what_its_program_does() {
    let runner = CorpusRunner::new(crate::Config::default());
    let usage = of_corpus("B-17096");
    assert!(runner.behaves(usage, "echo 'usage: ...'; exit 2"));
    assert!(!runner.behaves(usage, "echo 'usage: ...'"), "exit status");
    assert!(!runner.behaves(usage, "echo usage; exit 2"), "stdout");
    assert!(
        !runner.behaves(usage, "echo 'usage: ...'; echo a >&2; exit 2"),
        "stderr"
    );
    // Without a recorded outcome, only the shell can object.
    let other = entry("no-such-id", "");
    assert!(runner.behaves(&other, "echo a; exit 3"));
    for wrong in [
        "echo a; no_such_command; :",
        "if",
        "set -u; echo $a",
        "[ a -eq 1 ]; :",
    ] {
        assert!(!runner.behaves(&other, wrong), "{wrong}");
    }
}

/// A hash of all programs, for the first line of the record.
fn programs_hash() -> String {
    let mut hasher = blake3::Hasher::new();
    for stored in corpus_entries().iter().filter(|s| is_bash(&s.entry)) {
        for part in [&stored.entry.id, &stored.entry.input] {
            hasher.update(part.as_bytes());
            hasher.update(b"\0");
        }
    }
    hasher.finalize().to_hex().to_string()
}

#[test]
fn test_1388_the_record_is_for_the_programs_of_today() {
    let first: serde_json::Value = serde_json::from_str(RECORDED.lines().next().unwrap()).unwrap();
    assert_eq!(
        first["programs"],
        programs_hash(),
        "the corpus has changed: run `cargo test -p bashrs --release --lib corpus::behavior -- --ignored`"
    );
}

/// What `rustc` and the program say. `None` as in the record.
fn compile_and_run(sandbox: &Sandbox, name: &str, source: &str) -> Option<Outcome> {
    let ast = crate::services::parse(source);
    if ast.is_ok_and(|ast| crate::ir::declares_commands(&ast)) {
        return None;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.rs");
    std::fs::write(&file, source).unwrap();
    // The sandbox sees this folder and no other one below `/tmp`.
    let program = sandbox.dir().join(name);
    let mut rustc = std::process::Command::new("rustc");
    rustc.args(["--edition", "2021", "-Awarnings", "-Cdebuginfo=0", "-o"]);
    let compiled = rustc.arg(&program).arg(&file).output().unwrap();
    if !compiled.status.success() {
        return None;
    }
    let script = format!("exec '{}'", program.display());
    let mut outcome = sandbox.outcome(PATIENCE, "sh", &script).unwrap();
    std::fs::remove_file(&program).unwrap();
    if outcome.code == 101 {
        // The text of a panic has the path of the source in it. No script ends with 101.
        outcome.stderr = String::new();
    }
    (outcome.code != 124).then_some(outcome)
}

/// The outcomes of `entries`, in their order.
fn outcomes(entries: &[&CorpusEntry]) -> Vec<Option<Outcome>> {
    let sandbox = Sandbox::new();
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(entry) = entries.get(i) else { break };
                let outcome = compile_and_run(&sandbox, &format!("program-{i}"), &entry.input);
                found.lock().unwrap().push((i, outcome));
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by_key(|(i, _)| *i);
    found.into_iter().map(|(_, outcome)| outcome).collect()
}

fn programs() -> Vec<&'static CorpusEntry> {
    let entries = corpus_entries().iter().map(|stored| &stored.entry);
    entries.filter(|entry| is_bash(entry)).collect()
}

#[test]
fn test_1388_rustc_agrees_with_a_sample_of_the_record() {
    let sample: Vec<_> = programs().into_iter().step_by(211).collect();
    assert!(sample.len() > 70);
    for (entry, outcome) in sample.iter().zip(outcomes(&sample)) {
        assert_eq!(
            rust_outcome(entry),
            outcome,
            "{}\n{}",
            entry.id,
            entry.input
        );
    }
}

#[test]
#[ignore = "writes registry/rust_outcomes.jsonl, and takes twenty minutes"]
fn record_the_outcomes() {
    let programs = programs();
    let mut lines = vec![serde_json::json!({ "programs": programs_hash() }).to_string()];
    for (entry, outcome) in programs.iter().zip(outcomes(&programs)) {
        if outcome != Some(Outcome::default()) {
            let id = entry.id.clone();
            lines.push(serde_json::to_string(&Record { id, outcome }).unwrap());
        }
    }
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/corpus/registry/rust_outcomes.jsonl"
    );
    std::fs::write(file, lines.join("\n") + "\n").unwrap();
}
