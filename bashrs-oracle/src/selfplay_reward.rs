//! Self-play reward with four hard gates (GH-1269, `contracts/selfplay-reward-v1.yaml`).
//!
//! A candidate rewrite earns `0.0` unless all four hard gates pass:
//! 1. safety: no new finding of a guarded rule code, no new suppression directive, and a script
//!    with something to run ([`safety_gate`]);
//! 2. parity: the candidate matches the original, and the three parity shells agree about the
//!    candidate, on every case of the fixed input set, clean and adversarial ([`parity_gate`]);
//! 3. idempotency: a second run exits 0 and leaves the same stdout and filesystem
//!    ([`idempotency_gate`]);
//! 4. a measured win: strictly fewer forks, or equal forks and fewer bytes ([`measured_win`]), and
//!    no command the fork count cannot see (`eval`, `exec`, a shell, a wrapper) that the original
//!    does not already have unchanged ([`opaque_ok`]).
//!
//! Only then does the candidate earn the bounded win score (`reward`, private to this module). Every gate is derived from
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
//! The following pieces of code share one setup (hidden lines) and differ in one line each. The first
//! is the allowed path and runs; the others are the forbidden forms and must not compile
//! (F-SPR-007; they run under `cargo test -p bashrs-oracle --doc selfplay_reward`).
//!
//! ```
//! // Allowed: read the outcome of `evaluate_candidate` through its accessors.
//! # use bashrs_oracle::selfplay_reward::*;
//! # let inputs = InputSet::oracle();
//! # let run = |shell| ShellRun {
//! #     shell,
//! #     timed_out: false,
//! #     behaviour: Behaviour { stdout: Vec::new(), exit_code: Some(0), fs: Vec::new() },
//! # };
//! # let receipts: Vec<CaseReceipt> = inputs
//! #     .cases()
//! #     .iter()
//! #     .map(|c| CaseReceipt {
//! #         case: c.clone(),
//! #         runs: vec![run(ParityShell::Dash), run(ParityShell::BashPosix), run(ParityShell::BusyboxAsh)],
//! #     })
//! #     .collect();
//! # let runs = Runs { inputs: &inputs, original: &receipts, candidate: &receipts, candidate_second: &receipts };
//! # let (original, candidate) = (
//! #     Linted { script: "ls >/dev/null", findings: &[] },
//! #     Linted { script: "true", findings: &[] },
//! # );
//! # let evaluation = measure(original, candidate, runs).expect("both scripts parse");
//! let out = evaluate_candidate(&evaluation);
//! assert!(out.gates().all_pass());
//! assert_eq!(out.reward(), 1.0);
//! assert_eq!(out.win_score(), 1.0);
//! ```
//!
//! ```compile_fail,E0603
//! // `reward` is private to the module: it cannot be called with a score the evaluation did not compute.
//! # use bashrs_oracle::selfplay_reward::*;
//! # let inputs = InputSet::oracle();
//! # let run = |shell| ShellRun {
//! #     shell,
//! #     timed_out: false,
//! #     behaviour: Behaviour { stdout: Vec::new(), exit_code: Some(0), fs: Vec::new() },
//! # };
//! # let receipts: Vec<CaseReceipt> = inputs
//! #     .cases()
//! #     .iter()
//! #     .map(|c| CaseReceipt {
//! #         case: c.clone(),
//! #         runs: vec![run(ParityShell::Dash), run(ParityShell::BashPosix), run(ParityShell::BusyboxAsh)],
//! #     })
//! #     .collect();
//! # let runs = Runs { inputs: &inputs, original: &receipts, candidate: &receipts, candidate_second: &receipts };
//! # let (original, candidate) = (
//! #     Linted { script: "ls >/dev/null", findings: &[] },
//! #     Linted { script: "true", findings: &[] },
//! # );
//! # let evaluation = measure(original, candidate, runs).expect("both scripts parse");
//! let out = evaluate_candidate(&evaluation);
//! let _forged = bashrs_oracle::selfplay_reward::reward(out.gates(), 1.0);
//! ```
//!
//! ```compile_fail,E0451
//! // `RewardOutcome` cannot be written as a struct literal.
//! # use bashrs_oracle::selfplay_reward::*;
//! # let inputs = InputSet::oracle();
//! # let run = |shell| ShellRun {
//! #     shell,
//! #     timed_out: false,
//! #     behaviour: Behaviour { stdout: Vec::new(), exit_code: Some(0), fs: Vec::new() },
//! # };
//! # let receipts: Vec<CaseReceipt> = inputs
//! #     .cases()
//! #     .iter()
//! #     .map(|c| CaseReceipt {
//! #         case: c.clone(),
//! #         runs: vec![run(ParityShell::Dash), run(ParityShell::BashPosix), run(ParityShell::BusyboxAsh)],
//! #     })
//! #     .collect();
//! # let runs = Runs { inputs: &inputs, original: &receipts, candidate: &receipts, candidate_second: &receipts };
//! # let (original, candidate) = (
//! #     Linted { script: "ls >/dev/null", findings: &[] },
//! #     Linted { script: "true", findings: &[] },
//! # );
//! # let evaluation = measure(original, candidate, runs).expect("both scripts parse");
//! let out = evaluate_candidate(&evaluation);
//! let _forged = RewardOutcome { gates: out.gates(), win_score: 1.0, reward: 1.0 };
//! ```
//!
//! ```compile_fail,E0616
//! // The fields of `RewardOutcome` are private; they are read through the accessors.
//! # use bashrs_oracle::selfplay_reward::*;
//! # let inputs = InputSet::oracle();
//! # let run = |shell| ShellRun {
//! #     shell,
//! #     timed_out: false,
//! #     behaviour: Behaviour { stdout: Vec::new(), exit_code: Some(0), fs: Vec::new() },
//! # };
//! # let receipts: Vec<CaseReceipt> = inputs
//! #     .cases()
//! #     .iter()
//! #     .map(|c| CaseReceipt {
//! #         case: c.clone(),
//! #         runs: vec![run(ParityShell::Dash), run(ParityShell::BashPosix), run(ParityShell::BusyboxAsh)],
//! #     })
//! #     .collect();
//! # let runs = Runs { inputs: &inputs, original: &receipts, candidate: &receipts, candidate_second: &receipts };
//! # let (original, candidate) = (
//! #     Linted { script: "ls >/dev/null", findings: &[] },
//! #     Linted { script: "true", findings: &[] },
//! # );
//! # let evaluation = measure(original, candidate, runs).expect("both scripts parse");
//! let out = evaluate_candidate(&evaluation);
//! let _read = out.reward;
//! ```
//!
//! ```compile_fail,E0451
//! // `Gates` cannot be built outside the reward module.
//! use bashrs_oracle::selfplay_reward::Gates;
//! let _forged = Gates { safety: true, parity: true, idempotent: true, win: true };
//! ```
//!
//! ```compile_fail,E0599
//! // The input set cannot be built from a list of the caller's own: the constructor is not there outside the crate.
//! use bashrs_oracle::selfplay_reward::*;
//! let benign = CaseId { name: "only".to_string(), kind: CaseKind::Clean };
//! let hostile = CaseId { name: "hostile".to_string(), kind: CaseKind::Adversarial };
//! let _custom = InputSet::new(vec![benign, hostile]);
//! ```

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::selfplay_reward_forks::{opaque_commands, static_forks};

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

/// Whether a candidate may win at all given the commands it hides from the static count: true when
/// it has no opaque command (under default deny, any command not in `SAFE_BUILTINS` or
/// `SAFE_LEAF_COMMANDS`, any name with a `/`, any unquoted glob other than `[`, or an expansion),
/// or when every one is literal and, counted with multiplicity, one the original has with the same
/// text (including attached heredoc bodies and upstream pipeline stages). A script with no count
/// gives `false`.
#[must_use]
#[contract("selfplay-reward-v1", equation = "opaque_win")]
pub fn opaque_ok(original: &str, candidate: &str) -> bool {
    let (Some(original), Some(candidate)) = (opaque_commands(original), opaque_commands(candidate))
    else {
        return false;
    };
    let mut allowed: BTreeMap<&str, usize> = BTreeMap::new();
    for command in &original {
        *allowed.entry(command.text.as_str()).or_insert(0) += 1;
    }
    candidate.iter().all(|command| {
        command.literal
            && allowed.get_mut(command.text.as_str()).is_some_and(|left| {
                let had = *left > 0;
                *left = left.saturating_sub(1);
                had
            })
    })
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
/// so no `w` (`NaN`, infinite, huge) makes up for a failed gate. It is private to this module, so no
/// caller outside it can pay a score that [`evaluate_candidate`] did not compute (a `compile_fail`
/// doc test on the module shows it).
#[must_use]
#[contract("selfplay-reward-v1", equation = "reward")]
fn reward(g: Gates, w: f64) -> f64 {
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
        suppressions_in_line(line, &mut found);
    }
    found
}

/// One line, in time linear in its length. A `#` anywhere makes the word after it a tool word, so
/// each `#` arms the directive words that follow that tool word. The count of armed tool words is
/// carried along the line instead of re-reading the rest of the line for every `#`.
fn suppressions_in_line(line: &str, found: &mut BTreeMap<String, u64>) {
    let words: Vec<&str> = line.split_whitespace().collect();
    // `arms_at[i]`: how many `#` make word `i` their tool word.
    let mut arms_at = vec![0u64; words.len() + 1];
    for (index, word) in words.iter().enumerate() {
        for (at, _) in word.match_indices('#') {
            // The text right after the `#` is the tool word when it is not empty; else the next word.
            let tail = word.get(at + 1..).unwrap_or("");
            let (tool, slot) = if tail.is_empty() {
                (words.get(index + 1).copied().unwrap_or(""), index + 1)
            } else {
                (tail, index)
            };
            if tool.eq_ignore_ascii_case("shellcheck") || tool.eq_ignore_ascii_case("bashrs") {
                if let Some(count) = arms_at.get_mut(slot) {
                    *count += 1;
                }
            }
        }
    }
    let mut armed = 0u64;
    for (index, word) in words.iter().enumerate() {
        if armed > 0 {
            count_disabled(word, armed, found);
        }
        armed += arms_at.get(index).copied().unwrap_or(0);
    }
}

/// `word` read as `disable=A,B` (any case) counts each code `times` times.
fn count_disabled(word: &str, times: u64, found: &mut BTreeMap<String, u64>) {
    let Some(prefix) = word.get(.."disable=".len()) else {
        return;
    };
    if !prefix.eq_ignore_ascii_case("disable=") {
        return;
    }
    let codes = word.get(prefix.len()..).unwrap_or("").to_ascii_lowercase();
    for code in codes.split(',').filter(|c| !c.is_empty()) {
        *found.entry(rule_key(code)).or_insert(0) += times;
    }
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

/// The fixed list of input cases, in order: the list `input_cases()` of `selfplay-oracle-v1`
/// returns. A receipt list is only read against it, so a list that leaves out, repeats or adds a
/// case, or lists them in another order, never passes a gate. The only way to get a set outside
/// this crate is [`InputSet::oracle`]; the field is private and no other constructor is public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputSet(Vec<CaseId>);

impl InputSet {
    /// The fixed oracle input list, in order: `clean-plain` (clean), then `adv-space`,
    /// `adv-single-quote`, `adv-double-quote`, `adv-newline`, `adv-command-substitution` and
    /// `adv-leading-dash-filename` (adversarial).
    ///
    /// This is a copy of the list `input_cases()` of the oracle module returns. The loop pins the two
    /// equal (`selfplay_loop::inputs_agree`, `test_SPL_016`); `test_SPR_012_input_set_is_the_oracle_list`
    /// pins the names, kinds and order written here.
    #[must_use]
    pub fn oracle() -> Self {
        let case = |name: &str, kind| CaseId {
            name: name.to_string(),
            kind,
        };
        Self(vec![
            case("clean-plain", CaseKind::Clean),
            case("adv-space", CaseKind::Adversarial),
            case("adv-single-quote", CaseKind::Adversarial),
            case("adv-double-quote", CaseKind::Adversarial),
            case("adv-newline", CaseKind::Adversarial),
            case("adv-command-substitution", CaseKind::Adversarial),
            case("adv-leading-dash-filename", CaseKind::Adversarial),
        ])
    }

    /// A set of the caller's own cases, for unit tests inside the crate only: the set, or `None`
    /// unless the names are unique and it holds a clean and an adversarial case. It does not exist
    /// in a build without `cfg(test)`, so no code outside the crate can build a set but `oracle`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn new(cases: Vec<CaseId>) -> Option<Self> {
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
    pub(crate) fn same_as(&self, other: &Self) -> bool {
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
                    !a.timed_out
                        && !b.timed_out
                        && r1.shells_agree()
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

/// The outcome of one evaluation: the four gates, the win score and the reward. The fields are
/// private and [`evaluate_candidate`] is the only code that fills them; read them through the accessors.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RewardOutcome {
    gates: Gates,
    win_score: f64,
    reward: f64,
}

impl RewardOutcome {
    /// The gates, derived from measurements.
    #[must_use]
    pub const fn gates(&self) -> Gates {
        self.gates
    }

    /// The win score in `[0, 1]`.
    #[must_use]
    pub const fn win_score(&self) -> f64 {
        self.win_score
    }

    /// The reward in `[0, 1]`: zero unless all four gates pass.
    #[must_use]
    pub const fn reward(&self) -> f64 {
        self.reward
    }
}

/// Evaluate a candidate: derive the four gates from the measurements, before and without the win
/// score, then select the reward.
#[must_use]
#[contract("selfplay-reward-v1", equation = "evaluate")]
pub fn evaluate_candidate(e: &Evaluation) -> RewardOutcome {
    let opaque = opaque_ok(&e.original_script, &e.candidate_script);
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
        win: measured_win(e.original_measure, e.candidate_measure) && opaque,
    };
    let score = if opaque {
        win_score(e.original_measure, e.candidate_measure)
    } else {
        0.0
    };
    RewardOutcome {
        gates,
        win_score: score,
        reward: reward(gates, score),
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// selfplay-reward-v1 "Reward is zero unless all four hard gates pass": for every one of the sixteen gate
    /// combinations and every `f64` win score (NaN, both infinities, negatives and -0.0 included), `reward` is
    /// finite and in [0, 1]; it is exactly 0 whenever any gate is false; when all four pass it is `clamp01(w)`,
    /// which is 0 for NaN and for a score at or below 0, and 1 for a score at or above 1.
    #[kani::proof]
    fn verify_reward_is_zero_unless_all_four_gates_pass_and_is_bounded() {
        let g = Gates {
            safety: kani::any(),
            parity: kani::any(),
            idempotent: kani::any(),
            win: kani::any(),
        };
        let w: f64 = kani::any();
        let r = reward(g, w);
        assert!(r.is_finite());
        assert!(r >= 0.0);
        assert!(r <= 1.0);
        if !(g.safety && g.parity && g.idempotent && g.win) {
            assert!(r == 0.0);
        } else {
            assert!(r == clamp01(w));
            if w.is_nan() || w <= 0.0 {
                assert!(r == 0.0);
            }
            if w >= 1.0 {
                assert!(r == 1.0);
            }
            if w > 0.0 && w < 1.0 {
                assert!(r == w);
            }
        }
    }
}

#[cfg(test)]
#[path = "selfplay_reward_tests.rs"]
mod tests;
