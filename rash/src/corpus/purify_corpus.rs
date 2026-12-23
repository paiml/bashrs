//! The bash corpus of `bashrs purify` (#1362).
//!
//! The scored corpus in [`super::registry`] starts from Rust and build files, so it says nothing
//! about `purify`. This one holds bash scripts. Each is run under `bash` as written and under
//! `sh` after `purify`, and gets one of three verdicts: [`Verdict::Same`], [`Verdict::Refused`]
//! or [`Verdict::Wrong`]. The old score is not touched.
//!
//! The scripts are our own and only use an empty directory. Do not add one from elsewhere: they
//! are run with a clean environment, but not in a container.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::purify_real;
use crate::equivalence_verdict::{equivalence_findings, observe_script, Observed};

const WRITTEN: &str = include_str!("purify_corpus.yaml");
const GENERATED: &str = include_str!("purify_corpus_generated.yaml");

/// Who may see a script
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Set {
    /// A learner may use it
    Train,
    /// Only for measuring a learner
    Heldout,
}

/// What `purify` has to do with a script
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Expect {
    Same,
    Refused,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub set: Set,
    pub expect: Expect,
    /// What the refusal has to contain
    #[serde(default)]
    pub names: Option<String>,
    /// The issue whose bug this script shows
    #[serde(default)]
    pub from: Option<u32>,
    /// The bashrs version that added the script. A version's score is comparable
    /// with an older one only over the scripts that both have.
    pub since: String,
    pub script: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scripts {
    scripts: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "verdict", content = "detail")]
pub enum Verdict {
    /// The purified script does the same
    Same,
    /// `purify` stopped, with this message
    Refused(String),
    /// The purified script does something else; what differs
    Wrong(Vec<String>),
}

/// What the original script does under `bash`
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recorded {
    pub stdout: String,
    pub exit_code: i32,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scored {
    pub id: String,
    pub set: Set,
    #[serde(flatten)]
    pub verdict: Verdict,
    /// The verdict is the one the entry asks for
    pub as_expected: bool,
    /// Left out for a refused script, which is not run
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bash: Option<Recorded>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Score {
    pub same: usize,
    pub refused: usize,
    pub wrong: usize,
    /// Scripts with another verdict than the entry asks for, wrong ones included
    pub unexpected: usize,
    pub scripts: Vec<Scored>,
}

/// What `bashrs corpus purify` reports, each kind of script apart
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Results {
    /// The scripts written for the corpus
    pub written: Score,
    /// Random scripts from the shell grammar
    pub generated: Score,
    /// Real scripts, if any were given
    #[serde(skip_serializing_if = "Option::is_none")]
    pub real: Option<purify_real::Score>,
}

/// The scripts written for the corpus, all or those of one set.
pub fn written(set: Option<Set>) -> Result<Vec<Entry>, String> {
    read(WRITTEN, set)
}

/// The random scripts, all or those of one set.
pub fn generated(set: Option<Set>) -> Result<Vec<Entry>, String> {
    read(GENERATED, set)
}

fn read(yaml: &str, set: Option<Set>) -> Result<Vec<Entry>, String> {
    let all: Scripts = serde_saphyr::from_str(yaml).map_err(|e| e.to_string())?;
    let wanted = |e: &Entry| set.is_none_or(|s| s == e.set);
    Ok(all.scripts.into_iter().filter(wanted).collect())
}

/// Scores the scripts of the corpus, all or those of one set, and `real` ones, which are
/// given as path and text and are not run.
pub fn score_all(
    set: Option<Set>,
    real: Option<&[(String, String)]>,
    purify: impl Fn(&str) -> Result<String, String>,
) -> std::io::Result<Results> {
    let scored = |entries: Result<Vec<Entry>, String>| {
        score(&entries.map_err(std::io::Error::other)?, &purify)
    };
    Ok(Results {
        written: scored(written(set))?,
        generated: scored(generated(set))?,
        real: real.map(|r| purify_real::score(r, &purify)).transpose()?,
    })
}

/// Purifies and runs every script. `purify` is an argument so that a test can plant a wrong one.
#[contract("purify-corpus-v1", equation = "verdict")]
pub fn score(
    entries: &[Entry],
    purify: impl Fn(&str) -> Result<String, String>,
) -> std::io::Result<Score> {
    let mut score = Score::default();
    for entry in entries {
        let scored = score_one(entry, &purify)?;
        match scored.verdict {
            Verdict::Same => score.same += 1,
            Verdict::Refused(_) => score.refused += 1,
            Verdict::Wrong(_) => score.wrong += 1,
        }
        score.unexpected += usize::from(!scored.as_expected);
        score.scripts.push(scored);
    }
    Ok(score)
}

fn score_one(
    entry: &Entry,
    purify: &impl Fn(&str) -> Result<String, String>,
) -> std::io::Result<Scored> {
    let (verdict, bash) = match purify(&entry.script) {
        Err(message) => (Verdict::Refused(message), None),
        Ok(purified) => {
            let before = run("bash", &entry.script)?;
            let after = run("sh", &purified)?;
            (compare(&before, &after), Some(recorded(before)))
        }
    };
    Ok(Scored {
        id: entry.id.clone(),
        set: entry.set,
        as_expected: is_expected(entry, &verdict),
        verdict,
        bash,
    })
}

fn compare(before: &Observed, after: &Observed) -> Verdict {
    let findings = equivalence_findings(before, after);
    if findings.is_empty() {
        Verdict::Same
    } else {
        Verdict::Wrong(findings.into_iter().map(str::to_owned).collect())
    }
}

fn is_expected(entry: &Entry, verdict: &Verdict) -> bool {
    match (entry.expect, verdict) {
        (Expect::Same, Verdict::Same) => true,
        (Expect::Refused, Verdict::Refused(message)) => {
            entry.names.as_ref().is_none_or(|n| message.contains(n))
        }
        _ => false,
    }
}

fn recorded(run: Observed) -> Recorded {
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Recorded {
        stdout: run.stdout,
        exit_code: run.exit_code,
        files: run.files.into_iter().map(|(p, b)| (p, text(b))).collect(),
    }
}

/// Runs a script in a new empty directory, for 10 seconds at most where `timeout` exists. The
/// script is a file in the private home directory, so that it can read itself from `$0`, and
/// what it writes next to itself is compared too.
fn run(shell: &str, script: &str) -> std::io::Result<Observed> {
    let quoted = format!("'{}'", script.replace('\'', r"'\''"));
    let limited = format!(
        "printf %s {quoted} >\"$HOME/script\"\n\
         limit=\n\
         command -v timeout >/dev/null 2>&1 && limit='timeout 10'\n\
         exec $limit {shell} \"$HOME/script\" </dev/null"
    );
    let dir = EmptyDir::new()?;
    let mut seen = observe_script(&limited, &dir.0)?;
    seen.files.retain(|(path, _)| path != "//HOME/script");
    Ok(seen)
}

/// A new directory in the temporary directory, removed when dropped.
struct EmptyDir(PathBuf);

impl EmptyDir {
    fn new() -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("bashrs-purify-corpus-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        // `create_dir` fails if the name exists, so nobody else's directory is used or removed.
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
#[path = "purify_corpus_tests.rs"]
mod tests;
