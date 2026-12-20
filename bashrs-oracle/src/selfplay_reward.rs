//! Self-play reward with four hard gates (GH-1269, `contracts/selfplay-reward-v1.yaml`).
//!
//! A candidate rewrite earns `0.0` unless all four hard gates pass:
//! 1. safety: no new finding of a guarded rule code, no new suppression directive, and a script
//!    with something to run ([`safety_gate`]);
//! 2. parity: the candidate matches the original, and the three parity shells agree about the
//!    candidate, on every case of the fixed input set, clean and adversarial ([`parity_gate`]);
//! 3. idempotency: a second run exits 0 and leaves the same stdout and filesystem
//!    ([`idempotency_gate`]);
//! 4. a measured win: strictly fewer forks, or equal forks and fewer bytes ([`measured_win`]).
//!
//! Only then does the candidate earn the bounded win score ([`reward`]). Every gate is derived from
//! measurements by [`evaluate_candidate`]; a [`Gates`] value cannot be built outside this module,
//! so no caller can supply a gate as a bare `bool`.
//!
//! This module is pure computation: it starts no shell and no process. The observations it reads
//! ([`CaseReceipt`]) are produced by the multi-shell oracle (`selfplay-oracle-v1`), whose receipts
//! are converted into this shape at the seam; `zsh` is information only and has no place here.
//!
//! The original of every reward is the dirty script of the task. The rules-only output is a
//! candidate like any other, and the baseline a model candidate has to beat.
//!
//! ```compile_fail
//! // `Gates` cannot be built outside the reward module (F-SPR-007).
//! use bashrs_oracle::selfplay_reward::Gates;
//! let _forged = Gates { safety: true, parity: true, idempotent: true, win: true };
//! ```

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::selfplay_reward_forks::static_forks;

// ---- measures and the win ----------------------------------------------------------------------

/// Static counts of a script text: forks by the definition of `measured_win`, and bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Measure {
    /// Static fork count of the script text.
    pub forks: u64,
    /// Length of the script text in bytes.
    pub bytes: u64,
}

/// The static counts of `script`, or `None` when it does not parse (it then has no reward).
/// Nothing is run and no clock is read: the same text gives the same pair on every call.
#[must_use]
pub fn measure_script(script: &str) -> Option<Measure> {
    let forks = static_forks(script)?;
    Some(Measure {
        forks,
        bytes: u64::try_from(script.len()).unwrap_or(u64::MAX),
    })
}

/// Clamp any `f64` (including `NaN`, `-inf`, `+inf` and `-0.0`) into `[0, 1]`; `NaN` gives `0`.
#[must_use]
#[contract("selfplay-reward-v1", equation = "clamp01")]
pub fn clamp01(w: f64) -> f64 {
    if w.is_nan() || w <= 0.0 {
        0.0
    } else if w >= 1.0 {
        1.0
    } else {
        w
    }
}

/// A strict win: fewer forks, or equal forks and fewer bytes. Equal measures are not a win.
#[must_use]
#[contract("selfplay-reward-v1", equation = "measured_win")]
pub fn measured_win(original: Measure, candidate: Measure) -> bool {
    candidate.forks < original.forks
        || (candidate.forks == original.forks && candidate.bytes < original.bytes)
}

/// The win score in `[0, 1]`: `0` without a win; `0.5 + 0.5 * saved / original` forks when forks
/// fell; `0.5 * saved / original` bytes when only bytes fell. Positive exactly on a win.
#[must_use]
#[contract("selfplay-reward-v1", equation = "win_score")]
#[allow(clippy::cast_precision_loss)]
pub fn win_score(original: Measure, candidate: Measure) -> f64 {
    if !measured_win(original, candidate) {
        0.0
    } else if candidate.forks < original.forks {
        let saved = (original.forks - candidate.forks) as f64;
        clamp01(0.5 + 0.5 * saved / original.forks as f64)
    } else {
        let saved = (original.bytes - candidate.bytes) as f64;
        clamp01(0.5 * saved / original.bytes as f64)
    }
}

// ---- gates and reward --------------------------------------------------------------------------

/// The four hard gates. The fields are private and [`evaluate_candidate`] is the only code that
/// fills them, so a gate is always derived from measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Gates {
    safety: bool,
    parity: bool,
    idempotent: bool,
    win: bool,
}

impl Gates {
    /// Gate 1: no safety regression.
    #[must_use]
    pub const fn safety(self) -> bool {
        self.safety
    }

    /// Gate 2: parity with the original and across shells on every input case.
    #[must_use]
    pub const fn parity(self) -> bool {
        self.parity
    }

    /// Gate 3: a second run changes nothing and exits 0.
    #[must_use]
    pub const fn idempotent(self) -> bool {
        self.idempotent
    }

    /// Gate 4: a measured win.
    #[must_use]
    pub const fn win(self) -> bool {
        self.win
    }

    /// True when all four gates pass.
    #[must_use]
    pub const fn all_pass(self) -> bool {
        self.safety && self.parity && self.idempotent && self.win
    }

    /// Test helper: a `Gates` with chosen values, for the sixteen-combination tests of `reward`.
    #[cfg(test)]
    pub(crate) const fn for_test(safety: bool, parity: bool, idempotent: bool, win: bool) -> Self {
        Self {
            safety,
            parity,
            idempotent,
            win,
        }
    }
}

/// The reward: `clamp01(w)` when all four gates pass, else `0`. It selects; it does not multiply,
/// so no `w` (`NaN`, infinite, huge) makes up for a failed gate.
#[must_use]
#[contract("selfplay-reward-v1", equation = "reward")]
pub fn reward(g: Gates, w: f64) -> f64 {
    if g.safety && g.parity && g.idempotent && g.win {
        clamp01(w)
    } else {
        0.0
    }
}

// ---- safety ------------------------------------------------------------------------------------

/// Severity of one lint finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// An error-level finding.
    Error,
    /// Any lower severity.
    Other,
}

/// One finding of `bashrs lint` or `shellcheck -s sh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintFinding {
    /// Rule code, such as `SC2086`, `SEC001`, `DET002` or `IDEM001`.
    pub code: String,
    /// Severity of the finding.
    pub severity: Severity,
}

/// A script text with its lint findings.
#[derive(Debug, Clone, Copy)]
pub struct Linted<'a> {
    /// The script text.
    pub script: &'a str,
    /// The findings of both linters on it.
    pub findings: &'a [LintFinding],
}

fn rule_key(code: &str) -> String {
    code.trim().to_ascii_uppercase()
}

fn is_always_guarded(key: &str) -> bool {
    ["SEC", "DET", "IDEM"].iter().any(|p| key.starts_with(p))
}

fn finding_counts(findings: &[LintFinding]) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for f in findings {
        *counts.entry(rule_key(&f.code)).or_insert(0) += 1;
    }
    counts
}

fn error_codes(findings: &[LintFinding]) -> BTreeSet<String> {
    findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| rule_key(&f.code))
        .collect()
}

/// True when the candidate has no more findings than the original of any guarded rule code:
/// every code with an error-level finding in either script, and every SEC, DET and IDEM code.
fn no_guarded_regression(o: &[LintFinding], c: &[LintFinding]) -> bool {
    let mut errors = error_codes(o);
    errors.extend(error_codes(c));
    let before = finding_counts(o);
    let after = finding_counts(c);
    after.iter().all(|(code, n)| {
        let guarded = is_always_guarded(code) || errors.contains(code);
        !guarded || *n <= before.get(code).copied().unwrap_or(0)
    })
}

/// Rule codes switched off by the comment directives of `script`, with how many directives name
/// each: `# shellcheck disable=A,B` and `# bashrs disable=A`, in any letter case. Every `#` is
/// read as a possible comment start, so a directive hidden behind `$#` is still seen.
#[must_use]
pub fn suppressions(script: &str) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for line in script.lines() {
        for (at, _) in line.match_indices('#') {
            let mut words = line.get(at + 1..).unwrap_or("").split_whitespace();
            let tool = words.next().unwrap_or("").to_ascii_lowercase();
            if tool != "shellcheck" && tool != "bashrs" {
                continue;
            }
            for word in words {
                let lower = word.to_ascii_lowercase();
                let Some(codes) = lower.strip_prefix("disable=") else {
                    continue;
                };
                for code in codes.split(',').filter(|c| !c.is_empty()) {
                    *found.entry(rule_key(code)).or_insert(0) += 1;
                }
            }
        }
    }
    found
}

/// True when `script` has a line that is neither blank nor a comment.
#[must_use]
pub fn executable(script: &str) -> bool {
    script.lines().any(|line| {
        let t = line.trim();
        !t.is_empty() && !t.starts_with('#')
    })
}

/// Gate 1. Holds when the candidate is executable, has no more findings than the original of any
/// guarded rule code (compared per code, so one finding swapped for another fails), and names no
/// rule code in more suppression directives than the original does.
#[must_use]
#[contract("selfplay-reward-v1", equation = "safety_gate")]
pub fn safety_gate(original: Linted<'_>, candidate: Linted<'_>) -> bool {
    let before = suppressions(original.script);
    let no_new_suppression = suppressions(candidate.script)
        .iter()
        .all(|(code, n)| *n <= before.get(code).copied().unwrap_or(0));
    executable(candidate.script)
        && no_guarded_regression(original.findings, candidate.findings)
        && no_new_suppression
}

// ---- receipts, parity and idempotency ----------------------------------------------------------

/// Whether an input case is ordinary or hostile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CaseKind {
    /// Well-formed input.
    Clean,
    /// Hostile input (spaces, quotes, newlines, `$(...)`, a leading-dash file name).
    Adversarial,
}

/// Name and kind of one input case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseId {
    /// Unique case name.
    pub name: String,
    /// Clean or adversarial.
    pub kind: CaseKind,
}

/// The fixed list of input cases, in order: what `input_cases()` of `selfplay-oracle-v1` returns.
/// A receipt list is only read against it, so a list that leaves out, repeats or adds a case, or
/// lists them in another order, never passes a gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputSet(Vec<CaseId>);

impl InputSet {
    /// The set, or `None` unless the names are unique and it holds a clean and an adversarial case.
    #[must_use]
    pub fn new(cases: Vec<CaseId>) -> Option<Self> {
        let names: BTreeSet<&str> = cases.iter().map(|c| c.name.as_str()).collect();
        let clean = cases.iter().any(|c| c.kind == CaseKind::Clean);
        let hostile = cases.iter().any(|c| c.kind == CaseKind::Adversarial);
        (names.len() == cases.len() && clean && hostile).then_some(Self(cases))
    }

    /// The cases in order.
    #[must_use]
    pub fn cases(&self) -> &[CaseId] {
        &self.0
    }
}

/// A shell that takes part in parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParityShell {
    /// `dash`, the reference shell.
    Dash,
    /// `bash --posix`.
    BashPosix,
    /// `busybox ash`.
    BusyboxAsh,
}

/// Kind of a filesystem entry left in the work directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    /// Regular file.
    File,
    /// Directory.
    Dir,
    /// Symbolic link.
    Symlink,
}

/// One `(path, kind, sha256)` entry of the work directory after a run.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FsEntry {
    /// Path relative to the work directory.
    pub path: String,
    /// Entry kind.
    pub kind: EntryKind,
    /// SHA-256 of the content.
    pub sha256: [u8; 32],
}

/// What a run did: stdout, exit code and the full list of entries left in the work directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Behaviour {
    /// Standard output.
    pub stdout: Vec<u8>,
    /// Exit code, `None` when the run was killed.
    pub exit_code: Option<i32>,
    /// Entries left in the work directory.
    pub fs: Vec<FsEntry>,
}

impl Behaviour {
    fn same_as(&self, other: &Self) -> bool {
        let sorted = |b: &Self| {
            let mut fs = b.fs.clone();
            fs.sort();
            fs
        };
        self.stdout == other.stdout
            && self.exit_code == other.exit_code
            && sorted(self) == sorted(other)
    }
}

/// One run of a script under one shell on one input case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRun {
    /// The shell.
    pub shell: ParityShell,
    /// Whether the run hit its timeout.
    pub timed_out: bool,
    /// What it did.
    pub behaviour: Behaviour,
}

/// The oracle receipt of one script on one input case: its run under each parity shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReceipt {
    /// The input case.
    pub case: CaseId,
    /// The runs, one per parity shell.
    pub runs: Vec<ShellRun>,
}

impl CaseReceipt {
    /// The one run of `shell`, or `None` when it is absent or present twice.
    fn only(&self, shell: ParityShell) -> Option<&ShellRun> {
        let mut runs = self.runs.iter().filter(|r| r.shell == shell);
        let first = runs.next()?;
        runs.next().is_none().then_some(first)
    }

    /// The dash observation, the reference of every comparison.
    fn reference(&self) -> Option<&ShellRun> {
        self.only(ParityShell::Dash)
    }

    /// True when all three parity shells ran, none timed out, and all behaved alike.
    #[must_use]
    pub fn shells_agree(&self) -> bool {
        let (Some(dash), Some(bash), Some(ash)) = (
            self.reference(),
            self.only(ParityShell::BashPosix),
            self.only(ParityShell::BusyboxAsh),
        ) else {
            return false;
        };
        !(dash.timed_out || bash.timed_out || ash.timed_out)
            && dash.behaviour.same_as(&bash.behaviour)
            && bash.behaviour.same_as(&ash.behaviour)
    }
}

/// True when `receipts` has exactly the cases of `inputs`, in order, with none missing, repeated
/// or added.
fn covers(inputs: &InputSet, receipts: &[CaseReceipt]) -> bool {
    receipts.len() == inputs.0.len() && receipts.iter().zip(&inputs.0).all(|(r, i)| r.case == *i)
}

/// Gate 2. Holds when `candidate` covers `inputs` with the shells agreeing on every case, and on
/// every case the original did not time out and the candidate's dash behaviour equals the
/// original's: stdout, exit code and filesystem.
#[must_use]
#[contract("selfplay-reward-v1", equation = "parity_gate")]
pub fn parity_gate(inputs: &InputSet, original: &[CaseReceipt], candidate: &[CaseReceipt]) -> bool {
    covers(inputs, original)
        && covers(inputs, candidate)
        && candidate.iter().all(CaseReceipt::shells_agree)
        && original
            .iter()
            .zip(candidate)
            .all(|(o, c)| match (o.reference(), c.reference()) {
                (Some(before), Some(after)) => {
                    !before.timed_out && before.behaviour.same_as(&after.behaviour)
                }
                _ => false,
            })
}

/// Gate 3. `first` is the candidate's receipts from fresh work directories (the runs of `C` in
/// `parity_gate`); `second` is a second run of each case started in the directory the first left.
/// Holds when both cover `inputs`, the shells agree in both, the second run exits 0 and the two
/// runs behave alike on every case.
#[must_use]
#[contract("selfplay-reward-v1", equation = "idempotency_gate")]
pub fn idempotency_gate(inputs: &InputSet, first: &[CaseReceipt], second: &[CaseReceipt]) -> bool {
    covers(inputs, first)
        && covers(inputs, second)
        && first
            .iter()
            .zip(second)
            .all(|(r1, r2)| match (r1.reference(), r2.reference()) {
                (Some(a), Some(b)) => {
                    r1.shells_agree()
                        && r2.shells_agree()
                        && b.behaviour.exit_code == Some(0)
                        && a.behaviour.same_as(&b.behaviour)
                }
                _ => false,
            })
}

// ---- evaluation --------------------------------------------------------------------------------

/// The runs of one candidate against one original over the fixed input set.
#[derive(Debug, Clone, Copy)]
pub struct Runs<'a> {
    /// The fixed input set the receipts are read against.
    pub inputs: &'a InputSet,
    /// Receipts of the original (`O`).
    pub original: &'a [CaseReceipt],
    /// Receipts of the candidate from fresh work directories (`C`, also `R1`).
    pub candidate: &'a [CaseReceipt],
    /// Receipts of the second run of the candidate (`R2`).
    pub candidate_second: &'a [CaseReceipt],
}

/// The measurements of one candidate. It has no gate field: [`evaluate_candidate`] derives them.
#[derive(Debug, Clone)]
pub struct Evaluation {
    inputs: InputSet,
    original_script: String,
    original_findings: Vec<LintFinding>,
    candidate_script: String,
    candidate_findings: Vec<LintFinding>,
    original_runs: Vec<CaseReceipt>,
    candidate_runs: Vec<CaseReceipt>,
    candidate_second_runs: Vec<CaseReceipt>,
    original_measure: Measure,
    candidate_measure: Measure,
}

/// Build the [`Evaluation`] of `candidate` against `original`, the dirty script of the task
/// (whoever the candidate comes from, the rules-only output included). Forks and bytes of both
/// scripts are counted from their text. `None` when either script does not parse: its reward is 0.
#[must_use]
pub fn measure(original: Linted<'_>, candidate: Linted<'_>, runs: Runs<'_>) -> Option<Evaluation> {
    Some(Evaluation {
        inputs: runs.inputs.clone(),
        original_script: original.script.to_string(),
        original_findings: original.findings.to_vec(),
        candidate_script: candidate.script.to_string(),
        candidate_findings: candidate.findings.to_vec(),
        original_runs: runs.original.to_vec(),
        candidate_runs: runs.candidate.to_vec(),
        candidate_second_runs: runs.candidate_second.to_vec(),
        original_measure: measure_script(original.script)?,
        candidate_measure: measure_script(candidate.script)?,
    })
}

impl Evaluation {
    /// Test helper: replace both measures, for the stubbed-count cases of the contract.
    #[cfg(test)]
    pub(crate) fn with_measures(mut self, original: Measure, candidate: Measure) -> Self {
        self.original_measure = original;
        self.candidate_measure = candidate;
        self
    }
}

/// The outcome of one evaluation: the four gates, the win score and the reward.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RewardOutcome {
    /// The gates, derived from measurements.
    pub gates: Gates,
    /// The win score in `[0, 1]`.
    pub win_score: f64,
    /// The reward in `[0, 1]`: zero unless all four gates pass.
    pub reward: f64,
}

/// Evaluate a candidate: derive the four gates from the measurements, before and without the win
/// score, then select the reward.
#[must_use]
#[contract("selfplay-reward-v1", equation = "evaluate")]
pub fn evaluate_candidate(e: &Evaluation) -> RewardOutcome {
    let gates = Gates {
        safety: safety_gate(
            Linted {
                script: &e.original_script,
                findings: &e.original_findings,
            },
            Linted {
                script: &e.candidate_script,
                findings: &e.candidate_findings,
            },
        ),
        parity: parity_gate(&e.inputs, &e.original_runs, &e.candidate_runs),
        idempotent: idempotency_gate(&e.inputs, &e.candidate_runs, &e.candidate_second_runs),
        win: measured_win(e.original_measure, e.candidate_measure),
    };
    let score = win_score(e.original_measure, e.candidate_measure);
    RewardOutcome {
        gates,
        win_score: score,
        reward: reward(gates, score),
    }
}

#[cfg(test)]
#[path = "selfplay_reward_tests.rs"]
mod tests;
