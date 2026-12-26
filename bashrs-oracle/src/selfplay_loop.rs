//! The self-play loop: a teacher and a student over the stdio protocol (GH-1273,
//! `contracts/selfplay-loop-v1.yaml`).
//!
//! A round is one task, one proposal, one oracle observation, one reward and one policy update:
//!
//! 1. the teacher sends a [`Task`] (a dirty script) over the protocol of `selfplay_protocol`;
//! 2. the student featurizes it, its [`BanditPolicy`] chooses an arm, the arm's passes rewrite the
//!    script, the oracle runs the original and the candidate on the seven input cases, and the
//!    student sends the candidate with the [`round_digest`] of what it observed;
//! 3. the teacher runs the oracle itself on the same two scripts. It pays a reward above 0 only
//!    when its own digest equals the one in the proposal and every gate of `selfplay_reward` and
//!    the stderr gate of this module hold;
//! 4. the student reads the verdict and applies the reward to the (context, arm) of that proposal
//!    before it proposes the next round.
//!
//! After the training rounds the student and the teacher are scored on the held-out list of the
//! loop (200 fixed tasks no training round may use), and the student replaces the teacher only on a
//! strictly higher score: [`next_generation`] is `selfplay_protocol::next_teacher`, the rule
//! `Promotion.lean` proves.
//!
//! # No host run
//!
//! This module starts no process. Every run goes through `selfplay_oracle::run_oracle` and so
//! through `selfplay_sandbox::run`, which refuses without a container runtime. The runner is
//! sealed: this crate's tests use an in-memory stub, production uses `ProductionRunner`.
//!
//! # A receipt is bound to what the oracle saw
//!
//! The loop pays only for what it observed itself. [`Observed`] has private fields and [`observe`]
//! is the only function that builds one, from receipts [`run_oracle`](crate::selfplay_oracle::run_oracle)
//! returned in that call; a hand-built [`OracleReceipt`] list cannot be made into one:
//!
//! ```compile_fail,E0451
//! use bashrs_oracle::selfplay_loop::Observed;
//! let _forged = Observed {
//!     original: Vec::new(),
//!     candidate: Vec::new(),
//!     digest: [0; 32],
//! };
//! ```
//!
//! The digest of a round binds the round, the task id, both scripts and every observed byte
//! ([`round_digest`]); the teacher recomputes it from its own observation.
//!
//! # Idempotency via second sandbox run (#1309)
//!
//! `selfplay-reward-v1` evaluates idempotency by running the candidate a second time in the same
//! kept work directory via [`crate::selfplay_oracle::run_oracle_twice`] (`sandbox::run_twice`).
//! The first run is never passed off as the second.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

use sha2::{Digest, Sha256};

use crate::selfplay_oracle::{
    input_cases, receipt_hash, run_oracle, run_oracle_twice, OracleReceipt, OracleSpec, Shell,
};
use crate::selfplay_policy::{featurize, BanditPolicy, Context, FixedReward};
use crate::selfplay_protocol::{
    answers, canonical, check_training_task, heldout_score, mix, next_teacher, promote,
    run_student_observing, run_teacher, step_seed, Candidate, Field, Hash32, Hello, Outcome,
    Proposal, ProtocolError, Task, TaskSpec, TeacherPlan, CONTRACT_VERSION, HELDOUT_COUNT,
    PROTOCOL_VERSION,
};
use crate::selfplay_reward::{
    clamp01, evaluate_candidate, measure, Behaviour, CaseId, CaseKind, CaseReceipt, EntryKind,
    FsEntry as RewardEntry, InputSet, LintFinding, Linted, ParityShell, Runs, ShellRun,
};
use crate::selfplay_sandbox::{command, select_runtime, FsKind, InputKind, Runner, RuntimeLookup};

pub use crate::selfplay_sandbox::SandboxError;

/// The linter of a round: script text to findings. Injected, so this crate does not depend on the
/// linter of the `bashrs` crate.
pub type Lint<'a> = &'a (dyn Fn(&str) -> Vec<LintFinding> + Sync);

/// The rewriter of a round: the script and an arm of the policy to the script with the passes of
/// that arm applied (`selfplay_policy::arm_passes`). Injected for the same reason.
pub type Rewrite<'a> = &'a (dyn Fn(&str, usize) -> String + Sync);

/// Seed of the held-out list. A constant of the loop: every run and every generation scores on
/// the same 200 tasks, and neither a teacher plan nor a student can choose them.
pub const HELDOUT_SEED: u64 = 0x6865_6C64_6F75_7421;

/// Domain tag of [`round_digest`].
pub const DIGEST_TAG: &str = "bashrs-selfplay-loop-round-v1";

/// Origin written in the tasks the loop generates.
pub const POOL_ORIGIN: &str = "selfplay-pool";

/// Why a loop call failed. An oracle error is the error of the call: it is never read as a reward
/// of 0 for the proposal.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LoopError {
    /// The protocol refused: a hello mismatch, a held-out task, a bad chain hash, a closed stream.
    #[error("protocol: {0}")]
    Protocol(#[from] ProtocolError),
    /// The sandbox refused or failed: no container runtime, an image that is not digest-pinned, a
    /// failed run.
    #[error("sandbox: {0}")]
    Sandbox(#[from] SandboxError),
    /// A receipt cannot be read as evidence.
    #[error("receipt: {0}")]
    Receipt(String),
    /// A task whose id is not the sha256 of its script.
    #[error("task id {0} is not the sha256 of the task script")]
    TaskId(String),
    /// The two sides of a generation ended in different states.
    #[error("the two sessions of a generation disagree on the run")]
    Diverged,
    /// A socket or a thread of the in-process pair failed.
    #[error("in-process session: {0}")]
    Session(String),
    /// Requested more training tasks or rounds than [`MAX_TRAINING_TASKS`].
    #[error("requested {requested} training tasks, which exceeds the limit of {max}")]
    TooManyTasks {
        /// Count requested by the caller.
        requested: usize,
        /// Hard upper bound ([`MAX_TRAINING_TASKS`]).
        max: usize,
    },
}

/// Hard upper bound on `training_tasks(seed, n)` and CLI `--rounds` (#1314).
pub const MAX_TRAINING_TASKS: usize = 10_000;

// ------------------------------------------------------------------------------ tasks

/// `lower_hex(sha256(utf8(script)))`: the only name a task has in the loop.
#[must_use]
#[contract("selfplay-loop-v1", equation = "task_id")]
pub fn task_id_of(script: &str) -> String {
    Hash32(Sha256::digest(script.as_bytes()).into()).to_hex()
}

/// Number of script templates of the pool.
const TEMPLATES: u64 = 8;

/// The `k`-th script of the pool of `seed`: one of eight dirty templates, with `k` in a name so no
/// two scripts of one pool are equal. Every template reads the file `input` of the work directory.
fn pool_script(seed: u64, k: u64) -> String {
    match mix(seed ^ mix(k)) % TEMPLATES {
        0 => format!("v{k}=`cat input`\necho $v{k}\n"),
        1 => format!("echo job{k}\ncat input | wc -c\n"),
        2 => format!("mkdir out{k}\nls out{k}\n"),
        3 => format!("for w in $(cat input); do echo $w; done\necho n{k}\n"),
        4 => format!("[ -f input ] && echo yes{k}\n"),
        5 => format!("n{k}=`wc -c < input`\necho $n{k}\n"),
        6 => format!("x{k}=$(cat input | head -n 1)\necho $x{k}\n"),
        _ => format!("cat input | grep -c a\necho end{k}\n"),
    }
}

fn task_spec(script: String) -> TaskSpec {
    TaskSpec {
        task_id: task_id_of(&script),
        origin: POOL_ORIGIN.to_string(),
        script,
    }
}

/// The held-out list: the first [`HELDOUT_COUNT`] scripts of the pool of [`HELDOUT_SEED`].
#[must_use]
#[contract("selfplay-loop-v1", equation = "heldout_list")]
pub fn heldout_tasks() -> Vec<TaskSpec> {
    (0..HELDOUT_COUNT as u64)
        .map(|k| task_spec(pool_script(HELDOUT_SEED, k)))
        .collect()
}

/// The ids of [`heldout_tasks`].
#[must_use]
pub fn heldout_ids() -> BTreeSet<String> {
    heldout_tasks().into_iter().map(|t| t.task_id).collect()
}

/// The first `n` scripts of the pool of `seed` whose id is not on the held-out list.
///
/// # Errors
/// [`LoopError::TooManyTasks`] when `n > MAX_TRAINING_TASKS`.
#[contract("selfplay-loop-v1", equation = "training_tasks")]
pub fn training_tasks(seed: u64, n: usize) -> Result<Vec<TaskSpec>, LoopError> {
    if n > MAX_TRAINING_TASKS {
        return Err(LoopError::TooManyTasks {
            requested: n,
            max: MAX_TRAINING_TASKS,
        });
    }
    let heldout = heldout_ids();
    Ok((0_u64..)
        .map(|k| task_spec(pool_script(seed, k)))
        .filter(|spec| !heldout.contains(&spec.task_id))
        .take(n)
        .collect())
}

/// Refuse a training task that is on the held-out list: by its id, and by the id recomputed from
/// its script text, so a held-out script under another name is refused too.
///
/// # Errors
/// [`ProtocolError::HeldoutLeak`] with the offending id.
#[contract("selfplay-loop-v1", equation = "isolation")]
pub fn check_training_spec(
    spec: &TaskSpec,
    heldout: &BTreeSet<String>,
) -> Result<(), ProtocolError> {
    check_training_task(&spec.task_id, heldout)?;
    check_training_task(&task_id_of(&spec.script), heldout)
}

// ------------------------------------------------------------------------------ environment

type SecondRunFn = fn(&[CaseReceipt]) -> Vec<CaseReceipt>;

/// What the loop runs scripts with: the oracle spec, the runtime lookup and the sealed runner.
///
/// There is no public way to give it a second run (see the module docs): its only constructor,
/// [`Environment::new`], has none.
#[derive(Clone, Copy)]
pub struct Environment<'a> {
    spec: &'a OracleSpec,
    lookup: &'a (dyn RuntimeLookup + Sync),
    runner: &'a (dyn Runner + Sync),
    second: Option<SecondRunFn>,
}

impl<'a> Environment<'a> {
    /// Production environment: candidates are run twice in the same kept work directory via
    /// `run_oracle_twice` (`sandbox::run_twice`, #1309).
    #[must_use]
    pub fn new(
        spec: &'a OracleSpec,
        lookup: &'a (dyn RuntimeLookup + Sync),
        runner: &'a (dyn Runner + Sync),
    ) -> Self {
        Self {
            spec,
            lookup,
            runner,
            second: None,
        }
    }

    /// Test-only override for the second-run receipts (e.g., to force an empty or failing second
    /// run when using an in-memory stub runner).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_second(mut self, second: SecondRunFn) -> Self {
        self.second = Some(second);
        self
    }
}

/// Check what a session needs before it starts: a container runtime and a valid, digest-pinned
/// spec. Nothing is run.
///
/// # Errors
/// [`SandboxError::NoRuntime`] or the error of `selfplay_sandbox::command`.
pub fn preflight(env: &Environment<'_>) -> Result<(), LoopError> {
    select_runtime(env.lookup)?;
    command(&env.spec.sandbox_spec(Shell::Dash))?;
    Ok(())
}

// ------------------------------------------------------------------------------ observation

/// What the oracle saw of one round: the receipts of the original and of the candidate on the
/// seven cases, and their [`round_digest`]. The fields are private and [`observe`] is the only
/// constructor, so every `Observed` holds receipts that `run_oracle` returned in that call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    original: Vec<OracleReceipt>,
    candidate: Vec<OracleReceipt>,
    candidate_second: Vec<OracleReceipt>,
    digest: [u8; 32],
}

impl Observed {
    /// The digest of the round that was observed.
    #[must_use]
    pub const fn digest(&self) -> [u8; 32] {
        self.digest
    }

    /// The receipts of the original script, one per input case.
    #[must_use]
    pub fn original(&self) -> &[OracleReceipt] {
        &self.original
    }

    /// The receipts of the candidate script (first run), one per input case.
    #[must_use]
    pub fn candidate(&self) -> &[OracleReceipt] {
        &self.candidate
    }

    /// The receipts of the candidate script's second run in the same work directory (#1309).
    #[must_use]
    pub fn candidate_second(&self) -> &[OracleReceipt] {
        &self.candidate_second
    }
}

fn sha256_of(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn count_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// `sha256(TAG 0x00 enc(round, task_id, sha256(original), sha256(candidate), n, receipt_hash of
/// each original receipt, m, receipt_hash of each candidate receipt))`.
#[must_use]
#[contract("selfplay-loop-v1", equation = "round_digest")]
pub fn round_digest(
    round: u32,
    task_id: &str,
    original: &str,
    candidate: &str,
    original_receipts: &[OracleReceipt],
    candidate_receipts: &[OracleReceipt],
) -> [u8; 32] {
    let (so, sc) = (sha256_of(original), sha256_of(candidate));
    let ho: Vec<[u8; 32]> = original_receipts.iter().map(receipt_hash).collect();
    let hc: Vec<[u8; 32]> = candidate_receipts.iter().map(receipt_hash).collect();
    let mut fields = vec![
        Field::U32(round),
        Field::Str(task_id),
        Field::Hash(&so),
        Field::Hash(&sc),
        Field::U32(count_u32(ho.len())),
    ];
    fields.extend(ho.iter().map(Field::Hash));
    fields.push(Field::U32(count_u32(hc.len())));
    fields.extend(hc.iter().map(Field::Hash));
    let mut hasher = Sha256::new();
    hasher.update(DIGEST_TAG.as_bytes());
    hasher.update([0_u8]);
    hasher.update(canonical(&fields));
    hasher.finalize().into()
}

/// Run `script` on every input case through the oracle; the first error ends the suite.
fn suite(env: &Environment<'_>, script: &str) -> Result<Vec<OracleReceipt>, LoopError> {
    input_cases()
        .iter()
        .map(|input| {
            run_oracle(env.spec, script, input, env.lookup, env.runner).map_err(LoopError::from)
        })
        .collect()
}

/// Run `script` twice on every input case through `run_oracle_twice` (#1309).
fn suite_twice(
    env: &Environment<'_>,
    script: &str,
) -> Result<(Vec<OracleReceipt>, Vec<OracleReceipt>), LoopError> {
    let mut first = Vec::new();
    let mut second = Vec::new();
    for input in &input_cases() {
        let (r1, r2) = run_oracle_twice(env.spec, script, input, env.lookup, env.runner)
            .map_err(LoopError::from)?;
        first.push(r1);
        second.push(r2);
    }
    Ok((first, second))
}

/// Run the original and the candidate (twice, in the same work directory per shell) on the seven
/// input cases through the oracle and seal what was seen with its [`round_digest`]. The first
/// error of `run_oracle`/`run_oracle_twice` (no runtime included) is the error of the call and no
/// later case is run.
///
/// # Errors
/// The first [`SandboxError`] of the oracle.
#[contract("selfplay-loop-v1", equation = "observe")]
pub fn observe(
    env: &Environment<'_>,
    round: u32,
    task_id: &str,
    original: &str,
    candidate: &str,
) -> Result<Observed, LoopError> {
    let original_receipts = suite(env, original)?;
    let (candidate_receipts, candidate_second) = suite_twice(env, candidate)?;
    let digest = round_digest(
        round,
        task_id,
        original,
        candidate,
        &original_receipts,
        &candidate_receipts,
    );
    Ok(Observed {
        original: original_receipts,
        candidate: candidate_receipts,
        candidate_second,
        digest,
    })
}

// ------------------------------------------------------------------------------ conversion

const fn case_kind(kind: InputKind) -> CaseKind {
    match kind {
        InputKind::Clean => CaseKind::Clean,
        InputKind::Adversarial => CaseKind::Adversarial,
    }
}

const fn parity_shell(shell: Shell) -> Option<ParityShell> {
    match shell {
        Shell::Dash => Some(ParityShell::Dash),
        Shell::BashPosix => Some(ParityShell::BashPosix),
        Shell::BusyboxAsh => Some(ParityShell::BusyboxAsh),
        Shell::Zsh => None,
    }
}

fn entry_kind(kind: FsKind) -> Option<EntryKind> {
    match kind {
        FsKind::File => Some(EntryKind::File),
        FsKind::Dir => Some(EntryKind::Dir),
        FsKind::Symlink => Some(EntryKind::Symlink),
        FsKind::Other => None,
    }
}

fn convert_run(
    case: &str,
    shell: ParityShell,
    obs: &crate::selfplay_oracle::ShellObservation,
) -> Result<ShellRun, LoopError> {
    let mut fs = Vec::with_capacity(obs.fs_entries.len());
    for entry in &obs.fs_entries {
        let kind = entry_kind(entry.kind).ok_or_else(|| {
            LoopError::Receipt(format!(
                "{case}: {} has a kind the reward does not read",
                entry.path
            ))
        })?;
        fs.push(RewardEntry {
            path: entry.path.clone(),
            kind,
            sha256: entry.sha256,
        });
    }
    Ok(ShellRun {
        shell,
        // What was cut is not complete evidence: it reads as a run that did not finish.
        timed_out: obs.timed_out || obs.truncated,
        behaviour: Behaviour {
            stdout: obs.stdout.clone(),
            exit_code: obs.exit_code,
            fs,
        },
    })
}

/// The reward module's reading of oracle receipts. A truncated parity observation becomes a run
/// that timed out; the `zsh` observation is dropped; an entry of kind `Other` is refused.
///
/// # Errors
/// [`LoopError::Receipt`] for a filesystem entry of kind `Other`.
#[contract("selfplay-loop-v1", equation = "convert")]
pub fn to_case_receipts(receipts: &[OracleReceipt]) -> Result<Vec<CaseReceipt>, LoopError> {
    receipts
        .iter()
        .map(|receipt| {
            let runs = receipt
                .observations
                .iter()
                .filter_map(|obs| parity_shell(obs.shell).map(|shell| (shell, obs)))
                .map(|(shell, obs)| convert_run(&receipt.input_name, shell, obs))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(CaseReceipt {
                case: CaseId {
                    name: receipt.input_name.clone(),
                    kind: case_kind(receipt.input_kind),
                },
                runs,
            })
        })
        .collect()
}

/// Whether the candidate wrote to stderr what the original wrote, on every case and under every
/// parity shell. Per shell: error messages carry the name of the shell.
#[must_use]
#[contract("selfplay-loop-v1", equation = "stderr_gate")]
pub fn stderr_preserved(original: &[OracleReceipt], candidate: &[OracleReceipt]) -> bool {
    let stderr_of = |receipt: &OracleReceipt, shell: Shell| {
        receipt
            .observations
            .iter()
            .find(|obs| obs.shell == shell)
            .map(|obs| obs.stderr.clone())
    };
    original.len() == candidate.len()
        && original.iter().zip(candidate).all(|(o, c)| {
            o.input_name == c.input_name
                && Shell::PARITY.iter().all(|&shell| {
                    matches!((stderr_of(o, shell), stderr_of(c, shell)), (Some(a), Some(b)) if a == b)
                })
        })
}

// ------------------------------------------------------------------------------ reward

/// The reward of a proposal given the teacher's own observation of it. Pure: no oracle call.
fn grade(
    env: &Environment<'_>,
    lint: Lint<'_>,
    task: &Task,
    candidate: &str,
    claimed: &Hash32,
    observed: &Observed,
) -> f64 {
    if Hash32(observed.digest) != *claimed {
        return 0.0;
    }
    let (Ok(original_runs), Ok(candidate_runs)) = (
        to_case_receipts(&observed.original),
        to_case_receipts(&observed.candidate),
    ) else {
        return 0.0;
    };
    if !stderr_preserved(&observed.original, &observed.candidate) {
        return 0.0;
    }
    let second_runs = if let Some(override_second) = env.second {
        override_second(&candidate_runs)
    } else {
        let Ok(real_second) = to_case_receipts(&observed.candidate_second) else {
            return 0.0;
        };
        real_second
    };
    let inputs = InputSet::oracle();
    let (original_findings, candidate_findings) = (lint(&task.script), lint(candidate));
    measure(
        Linted {
            script: &task.script,
            findings: &original_findings,
        },
        Linted {
            script: candidate,
            findings: &candidate_findings,
        },
        Runs {
            inputs: &inputs,
            original: &original_runs,
            candidate: &candidate_runs,
            candidate_second: &second_runs,
        },
    )
    .map_or(0.0, |evaluation| evaluate_candidate(&evaluation).reward())
}

/// The reward of `proposal` for `task`: the teacher runs the oracle itself on the original and
/// the candidate (twice in the same work directory for idempotency), and pays the reward of
/// `selfplay_reward::evaluate_candidate` only when its own [`round_digest`] equals the receipt of
/// the proposal, the receipts convert, and the stderr gate holds. Otherwise 0.
///
/// # Errors
/// An error of the oracle: it is the error of the call, never a reward.
#[contract("selfplay-loop-v1", equation = "round_reward")]
pub fn round_reward(
    env: &Environment<'_>,
    lint: Lint<'_>,
    task: &Task,
    proposal: &Proposal,
) -> Result<f64, LoopError> {
    if !answers(task, proposal) {
        return Ok(0.0);
    }
    let observed = observe(
        env,
        task.round,
        &task.task_id,
        &task.script,
        &proposal.candidate_script,
    )?;
    Ok(grade(
        env,
        lint,
        task,
        &proposal.candidate_script,
        &proposal.receipt,
        &observed,
    ))
}

/// Outcome of verifying a learned candidate rewrite for `bashrs purify --learned` (#1275).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearnedDecision {
    /// Candidate passed all four reward gates (safety, parity, idempotent, win) and stderr check.
    Accepted(String),
    /// Candidate failed a gate or the oracle could not run; fall back to `rules_only` with reason.
    Fallback {
        /// Rules-only purified output, unchanged.
        output: String,
        /// Human-readable reason the learned rewrite was not used.
        reason: String,
    },
}

/// Verify `candidate` against `original` in the container oracle (`env`, `lint`), accepting it
/// only when all four hard reward gates pass (`reward > 0.0`); otherwise return `rules_only` with
/// a stated reason (#1275, `selfplay-loop-v1` `learned_select`).
#[must_use]
#[contract("selfplay-loop-v1", equation = "learned_select")]
pub fn select_verified_rewrite(
    original: &str,
    rules_only: &str,
    candidate: &str,
    env: &Environment<'_>,
    lint: Lint<'_>,
) -> LearnedDecision {
    let fallback = |reason: String| LearnedDecision::Fallback {
        output: rules_only.to_string(),
        reason,
    };
    if let Err(err) = preflight(env) {
        return fallback(format!("oracle unavailable ({err})"));
    }
    if candidate == rules_only {
        return fallback("learned policy proposed no change over rules-only output".to_string());
    }
    let task_id = task_id_of(original);
    let observed = match observe(env, 1, &task_id, original, candidate) {
        Ok(obs) => obs,
        Err(err) => return fallback(format!("oracle run failed ({err})")),
    };
    let task = Task {
        round: 1,
        task_id,
        script: original.to_string(),
        step_seed: 0,
        origin: "purify-learned".to_string(),
    };
    let reward = grade(
        env,
        lint,
        &task,
        candidate,
        &Hash32(observed.digest),
        &observed,
    );
    if reward > 0.0 {
        LearnedDecision::Accepted(candidate.to_string())
    } else {
        fallback("learned candidate failed one or more oracle reward gates".to_string())
    }
}

/// What the oracle says about the rules-only output of `bashrs purify --learned` (#1357).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesOnlyCheck {
    /// On every input case the output behaves as the original does under bash.
    Same,
    /// On the named input case it behaves differently: it must not be returned.
    Differs(String),
    /// The original timed out or behaved differently in its own two runs on the named input case,
    /// so nothing was learned about the output.
    NotComparable(String),
}

/// Compare `rules_only` with `original` in the container oracle: the original runs twice under
/// bash, the output runs under dash (it is a `sh` script), and stdout, exit code and files are
/// compared on every input case. A difference wins over a case that cannot be compared.
///
/// # Errors
/// An error of the oracle: the comparison did not happen.
#[contract("selfplay-loop-v1", equation = "rules_only_check")]
pub fn check_rules_only(
    original: &str,
    rules_only: &str,
    env: &Environment<'_>,
) -> Result<RulesOnlyCheck, LoopError> {
    preflight(env)?;
    let first = to_case_receipts(&suite(env, original)?)?;
    let again = to_case_receipts(&suite(env, original)?)?;
    let output = to_case_receipts(&suite(env, rules_only)?)?;
    let mut verdict = RulesOnlyCheck::Same;
    for ((first, again), output) in first.iter().zip(&again).zip(&output) {
        match compare_case(first, again, output) {
            RulesOnlyCheck::Same => {}
            differs @ RulesOnlyCheck::Differs(_) => return Ok(differs),
            unknown => verdict = unknown,
        }
    }
    Ok(verdict)
}

/// The verdict of one input case.
fn compare_case(first: &CaseReceipt, again: &CaseReceipt, output: &CaseReceipt) -> RulesOnlyCheck {
    let run = |receipt: &CaseReceipt, shell: ParityShell| {
        receipt.runs.iter().find(|r| r.shell == shell).cloned()
    };
    let bash = ParityShell::BashPosix;
    let name = || first.case.name.clone();
    match (
        run(first, bash),
        run(again, bash),
        run(output, ParityShell::Dash),
    ) {
        (Some(a), Some(b), Some(out)) if !a.timed_out && !b.timed_out => {
            if !a.behaviour.same_as(&b.behaviour) {
                RulesOnlyCheck::NotComparable(name())
            } else if out.timed_out || !a.behaviour.same_as(&out.behaviour) {
                RulesOnlyCheck::Differs(name())
            } else {
                RulesOnlyCheck::Same
            }
        }
        _ => RulesOnlyCheck::NotComparable(name()),
    }
}

/// The reward as the policy sees it: `clamp01` and then parts per million, truncated. NaN and
/// negative rewards give 0, values above 1 give 1.0.
#[must_use]
#[contract("selfplay-loop-v1", equation = "reward_fixed")]
#[allow(clippy::cast_possible_truncation)]
pub fn reward_fixed(reward: f64) -> FixedReward {
    FixedReward::from_ppm((clamp01(reward) * 1_000_000.0) as i64)
}

// ------------------------------------------------------------------------------ student

/// The student's learning state: its policy and the (context, arm) of the proposal whose verdict
/// it has not read yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudentState {
    policy: BanditPolicy,
    pending: Option<(Context, usize)>,
}

impl StudentState {
    /// A student that starts from `policy`.
    #[must_use]
    pub const fn new(policy: BanditPolicy) -> Self {
        Self {
            policy,
            pending: None,
        }
    }

    /// The policy as it is now.
    #[must_use]
    pub const fn policy(&self) -> &BanditPolicy {
        &self.policy
    }

    /// The policy, consuming the state.
    #[must_use]
    pub fn into_policy(self) -> BanditPolicy {
        self.policy
    }

    /// Apply the reward of the last proposal to the context and arm that proposal used, not to an
    /// arm chosen again from weights that may have changed. A verdict with no proposal pending
    /// changes nothing.
    pub fn learn(&mut self, reward: f64) {
        if let Some((context, arm)) = self.pending.take() {
            self.policy
                .observe_reward(&context, arm, reward_fixed(reward));
        }
    }
}

/// One student proposal: featurize the task, choose an arm, rewrite by its passes, run the oracle
/// on the original and the candidate, and answer with the candidate and the digest of what was
/// observed. The (context, arm) used is kept for [`StudentState::learn`].
///
/// # Errors
/// An error of the oracle.
#[contract("selfplay-loop-v1", equation = "student_round")]
pub fn student_propose(
    env: &Environment<'_>,
    rewrite: Rewrite<'_>,
    state: &mut StudentState,
    task: &Task,
) -> Result<(String, Hash32), LoopError> {
    let context = featurize(&task.script);
    let arm = state.policy.select_arm(&context);
    let candidate = rewrite(&task.script, arm);
    let observed = observe(env, task.round, &task.task_id, &task.script, &candidate)?;
    state.pending = Some((context, arm));
    Ok((candidate, Hash32(observed.digest)))
}

// ------------------------------------------------------------------------------ sessions

/// What a teacher session needs. The held-out ids are not here: the loop owns them.
#[derive(Debug, Clone)]
pub struct TeacherSession<'a> {
    /// The teacher's hello (its model hash is the hash of its policy bytes).
    pub hello: Hello,
    /// Seed of the run; every step seed is derived from it.
    pub run_seed: u64,
    /// The training tasks, in order.
    pub tasks: &'a [TaskSpec],
}

/// A hello for a policy: current protocol, current contract, `sha256(policy bytes)`.
#[must_use]
pub fn hello_of(policy: &BanditPolicy) -> Hello {
    Hello {
        protocol: PROTOCOL_VERSION,
        contract: CONTRACT_VERSION.to_string(),
        model_hash: model_hash_of(policy),
    }
}

/// `sha256` of the bytes of `policy`.
#[must_use]
pub fn model_hash_of(policy: &BanditPolicy) -> Hash32 {
    Hash32(Sha256::digest(policy.to_bytes()).into())
}

fn check_session_tasks(tasks: &[TaskSpec]) -> Result<(), LoopError> {
    let heldout = heldout_ids();
    for spec in tasks {
        check_training_spec(spec, &heldout)?;
        if task_id_of(&spec.script) != spec.task_id {
            return Err(LoopError::TaskId(spec.task_id.clone()));
        }
    }
    Ok(())
}

/// Drive the teacher side of a session. Nothing is written until the runtime is found and every
/// task is checked, so a held-out task (under any name) is refused before the first message. An
/// oracle error ends the session with that error.
///
/// # Errors
/// [`LoopError::Sandbox`] without a runtime or on an oracle failure; [`LoopError::Protocol`]
/// for a held-out task, a hello mismatch or a broken stream; [`LoopError::TaskId`].
#[contract("selfplay-loop-v1", equation = "round")]
pub fn run_teacher_session<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    env: &Environment<'_>,
    lint: Lint<'_>,
    session: &TeacherSession<'_>,
) -> Result<Outcome, LoopError> {
    preflight(env)?;
    check_session_tasks(session.tasks)?;
    let heldout = heldout_ids();
    let plan = TeacherPlan {
        hello: session.hello.clone(),
        run_seed: session.run_seed,
        heldout: &heldout,
        tasks: session.tasks,
    };
    let mut failure: Option<LoopError> = None;
    let result = run_teacher(input, output, &plan, |task, proposal| {
        if failure.is_some() {
            return 0.0;
        }
        match round_reward(env, lint, task, proposal) {
            Ok(reward) => reward,
            Err(error) => {
                failure = Some(error);
                0.0
            }
        }
    });
    failure.map_or_else(|| result.map_err(LoopError::from), Err)
}

/// Drive the student side of a session. The teacher's hello is read and checked first: a version
/// or model-hash mismatch is an error and nothing is run and nothing is written. The verdict of
/// each round is applied to the policy before the next proposal.
///
/// # Errors
/// [`LoopError::Sandbox`] without a runtime or on an oracle failure; [`LoopError::Protocol`] for
/// a mismatch or a broken stream.
#[contract("selfplay-loop-v1", equation = "refuse_mismatch")]
pub fn run_student_session<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    env: &Environment<'_>,
    rewrite: Rewrite<'_>,
    state: &mut StudentState,
    hello: &Hello,
) -> Result<Outcome, LoopError> {
    preflight(env)?;
    let state = RefCell::new(state);
    let failure: RefCell<Option<LoopError>> = RefCell::new(None);
    let result = run_student_observing(
        input,
        output,
        hello,
        |task| {
            if failure.borrow().is_some() {
                return (task.script.clone(), Hash32([0; 32]));
            }
            match student_propose(env, rewrite, &mut state.borrow_mut(), task) {
                Ok(proposal) => proposal,
                Err(error) => {
                    *failure.borrow_mut() = Some(error);
                    (task.script.clone(), Hash32([0; 32]))
                }
            }
        },
        |_task, verdict| {
            if failure.borrow().is_none() {
                state
                    .borrow_mut()
                    .learn(f64::from_bits(verdict.reward_bits));
            }
        },
    );
    match failure.into_inner() {
        Some(error) => Err(error),
        None => result.map_err(LoopError::from),
    }
}

// ------------------------------------------------------------------------------ generations

/// A policy with its held-out score: what the teacher and the student are, for promotion. Only
/// [`score_heldout`] builds one outside this crate, so a score is always a measured one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Champion {
    policy: BanditPolicy,
    candidate: Candidate,
}

impl Champion {
    /// A champion from a policy and its measured score.
    pub(crate) fn from_parts(policy: BanditPolicy, heldout: u32) -> Result<Self, LoopError> {
        let candidate = Candidate::new(model_hash_of(&policy), heldout)?;
        Ok(Self { policy, candidate })
    }

    /// The policy.
    #[must_use]
    pub const fn policy(&self) -> &BanditPolicy {
        &self.policy
    }

    /// The model as promotion sees it.
    #[must_use]
    pub const fn candidate(&self) -> Candidate {
        self.candidate
    }

    /// The number of held-out tasks with a reward above 0.
    #[must_use]
    pub const fn heldout(&self) -> u32 {
        self.candidate.heldout()
    }

    /// The hello of a session that starts from this champion.
    #[must_use]
    pub fn hello(&self) -> Hello {
        hello_of(&self.policy)
    }
}

/// The score of `policy` on the held-out list: the teacher grades each of the 200 tasks with the
/// proposal a clone of the policy makes. The policy is not changed and no round of it is a
/// training round.
///
/// # Errors
/// An error of the oracle, or a score the protocol refuses.
#[contract("selfplay-loop-v1", equation = "score_heldout")]
pub fn score_heldout(
    policy: &BanditPolicy,
    env: &Environment<'_>,
    lint: Lint<'_>,
    rewrite: Rewrite<'_>,
) -> Result<Champion, LoopError> {
    preflight(env)?;
    let mut clone = policy.clone();
    let mut rewards = Vec::with_capacity(HELDOUT_COUNT);
    for (index, spec) in heldout_tasks().into_iter().enumerate() {
        let round = count_u32(index + 1);
        let task = Task {
            round,
            task_id: spec.task_id,
            step_seed: step_seed(HELDOUT_SEED, round),
            origin: spec.origin,
            script: spec.script,
        };
        let arm = clone.select_arm(&featurize(&task.script));
        let candidate = rewrite(&task.script, arm);
        let observed = observe(env, round, &task.task_id, &task.script, &candidate)?;
        let claimed = Hash32(observed.digest);
        rewards.push(grade(env, lint, &task, &candidate, &claimed, &observed));
    }
    Champion::from_parts(policy.clone(), heldout_score(&rewards)?)
}

/// The champion of the next generation: the student only when its held-out score is strictly
/// higher than the teacher's (`selfplay_protocol::next_teacher`, the rule of `promote` in
/// `Promotion.lean`); on a tie or a lower score, the teacher.
#[must_use]
#[contract("selfplay-loop-v1", equation = "generation")]
pub fn next_generation(teacher: Champion, student: Champion) -> Champion {
    let next = next_teacher(student.candidate, teacher.candidate);
    let (policy, candidate) = pick_champion(
        (teacher.policy, teacher.candidate),
        (student.policy, student.candidate),
    );
    debug_assert_eq!(candidate, next);
    Champion { policy, candidate }
}

/// The (policy, candidate) pair of the next generation's champion: the student's only when
/// [`promote`] holds (strictly higher held-out score), the teacher's otherwise. `P` is whatever
/// the champion carries beside its candidate, so the decision is proved apart from the policy.
fn pick_champion<P>(teacher: (P, Candidate), student: (P, Candidate)) -> (P, Candidate) {
    if promote(&student.1, &teacher.1) {
        student
    } else {
        teacher
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// Slice only: the champion decision of `next_generation` on symbolic held-out scores. The
    /// champion carried is the student's exactly when the student's score is strictly higher,
    /// and the teacher's on a tie or a lower score; the candidate is that of the champion.
    /// Not proved here: the policy, the scoring of the held-out list, the oracle, the sessions.
    #[kani::proof]
    fn verify_champion_changes_only_on_strictly_higher_heldout() {
        let teacher_score: u32 = kani::any();
        let student_score: u32 = kani::any();
        kani::assume(teacher_score <= 200 && student_score <= 200);
        let (Ok(teacher), Ok(student)) = (
            Candidate::new(Hash32([0; 32]), teacher_score),
            Candidate::new(Hash32([1; 32]), student_score),
        ) else {
            panic!("a score in 0..=200 is a candidate");
        };
        let (tag, chosen) = pick_champion((0_u8, teacher), (1_u8, student));
        if student_score > teacher_score {
            assert!(tag == 1 && chosen == student);
        } else {
            assert!(tag == 0 && chosen == teacher);
        }
        assert!(chosen.heldout() >= teacher_score);
    }
}

/// One generation: what the two sessions recorded, the student after training, and who teaches
/// next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationReport {
    /// The run as the teacher saw it.
    pub teacher_run: Outcome,
    /// The run as the student saw it.
    pub student_run: Outcome,
    /// The student after the training rounds, with its held-out score.
    pub trained: Champion,
    /// The champion after promotion.
    pub champion: Champion,
    /// The student replaced the teacher.
    pub promoted: bool,
}

fn pair_error(error: &std::io::Error) -> LoopError {
    LoopError::Session(error.to_string())
}

/// Run the teacher and the student sessions of one generation against each other over a socket
/// pair, in two threads: the protocol of the two processes, in one.
fn run_pair(
    env: &Environment<'_>,
    lint: Lint<'_>,
    rewrite: Rewrite<'_>,
    session: &TeacherSession<'_>,
    state: &mut StudentState,
) -> Result<(Outcome, Outcome), LoopError> {
    let (teacher_end, student_end) = UnixStream::pair().map_err(|e| pair_error(&e))?;
    let hello = session.hello.clone();
    let (teacher, student) = std::thread::scope(|scope| {
        let teacher = scope.spawn(|| {
            let result = {
                let mut input = BufReader::new(&teacher_end);
                let mut output = &teacher_end;
                run_teacher_session(&mut input, &mut output, env, lint, session)
            };
            let _ = teacher_end.shutdown(Shutdown::Both);
            result
        });
        let student = scope.spawn(|| {
            let result = {
                let mut input = BufReader::new(&student_end);
                let mut output = &student_end;
                run_student_session(&mut input, &mut output, env, rewrite, state, &hello)
            };
            let _ = student_end.shutdown(Shutdown::Both);
            result
        });
        (teacher.join(), student.join())
    });
    let panicked = || LoopError::Session("a session thread panicked".to_string());
    match (
        teacher.map_err(|_| panicked())?,
        student.map_err(|_| panicked())?,
    ) {
        (Ok(t), Ok(s)) => Ok((t, s)),
        (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
        // When both sides fail, the side that failed second usually saw EOF or broken pipe
        // because the other side closed the stream. Prefer the teacher's error (root cause)
        // unless the teacher only saw a transport EOF/IO error while the student has a
        // non-transport root cause (#1314).
        (Err(t), Err(s)) => {
            let t_transport = matches!(
                t,
                LoopError::Protocol(ProtocolError::Eof(_) | ProtocolError::Io(_))
            );
            let s_transport = matches!(
                s,
                LoopError::Protocol(ProtocolError::Eof(_) | ProtocolError::Io(_))
            );
            Err(if t_transport && !s_transport { s } else { t })
        }
    }
}

/// One generation from `teacher`: a student that starts as a copy of the teacher's policy trains
/// on `tasks` against the teacher over the protocol, both are scored on the held-out list, and the
/// student replaces the teacher only on a strictly higher score. A function of `seed`, the
/// teacher and the tasks (and the oracle's answers): it reads no clock, no environment variable
/// and no random source.
///
/// # Errors
/// An error of the oracle or of the protocol; [`LoopError::Diverged`] when the two sides do not
/// end in the same run.
#[contract("selfplay-loop-v1", equation = "determinism")]
pub fn run_generation(
    env: &Environment<'_>,
    lint: Lint<'_>,
    rewrite: Rewrite<'_>,
    seed: u64,
    teacher: &Champion,
    tasks: &[TaskSpec],
) -> Result<GenerationReport, LoopError> {
    let session = TeacherSession {
        hello: teacher.hello(),
        run_seed: seed,
        tasks,
    };
    let mut state = StudentState::new(teacher.policy.clone());
    let (teacher_run, student_run) = run_pair(env, lint, rewrite, &session, &mut state)?;
    if teacher_run.run != student_run.run || teacher_run.heads != student_run.heads {
        return Err(LoopError::Diverged);
    }
    let trained = score_heldout(state.policy(), env, lint, rewrite)?;
    let promoted = promote(&trained.candidate, &teacher.candidate);
    let champion = next_generation(teacher.clone(), trained.clone());
    Ok(GenerationReport {
        teacher_run,
        student_run,
        trained,
        champion,
        promoted,
    })
}

/// `generations` generations in a row, each on `rounds` fresh training tasks of its own seed,
/// each teaching the next with the champion the last one left.
///
/// # Errors
/// The first error of [`run_generation`].
pub fn run_generations(
    env: &Environment<'_>,
    lint: Lint<'_>,
    rewrite: Rewrite<'_>,
    seed: u64,
    initial: Champion,
    generations: u32,
    rounds: usize,
) -> Result<Vec<GenerationReport>, LoopError> {
    let mut reports: Vec<GenerationReport> = Vec::new();
    let mut champion = initial;
    for generation in 0..generations {
        let run_seed = mix(seed ^ u64::from(generation));
        let tasks = training_tasks(run_seed, rounds)?;
        let report = run_generation(env, lint, rewrite, run_seed, &champion, &tasks)?;
        champion = report.champion.clone();
        reports.push(report);
    }
    Ok(reports)
}

// ------------------------------------------------------------------------------ input set

/// Whether the cases the reward gates are read against are the cases the oracle runs: the same
/// names and kinds, in the same order.
#[must_use]
#[contract("selfplay-loop-v1", equation = "input_set_pin")]
pub fn inputs_agree() -> bool {
    let reward = InputSet::oracle();
    let oracle = input_cases();
    reward.cases().len() == oracle.len()
        && reward
            .cases()
            .iter()
            .zip(&oracle)
            .all(|(r, o)| r.name == o.name && r.kind == case_kind(o.kind))
}

#[cfg(test)]
#[path = "selfplay_loop_tests.rs"]
mod tests;
