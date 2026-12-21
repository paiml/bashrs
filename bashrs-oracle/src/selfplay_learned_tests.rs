//! Tests of `selfplay_learned` (contract `selfplay-learned-v1`).
//!
//! No test starts a container or runs a script: the sandbox runner is an in-memory stub that answers
//! from the request alone, as in `selfplay_loop_tests`. The stand-in for a sandbox second run is the
//! loop's own test environment (`Environment::with_second`).
#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use super::*;
use crate::selfplay_oracle::{OracleSpec, Shell};
use crate::selfplay_policy::{FixedReward, POLICY_BYTE_LEN, POLICY_FORMAT_VERSION};
use crate::selfplay_reward::{CaseReceipt, LintFinding, Severity};
use crate::selfplay_sandbox::SandboxError;
use crate::selfplay_sandbox::{self as sb, Observation, Request, Runner, RuntimeLookup};
use std::collections::BTreeSet;
use std::sync::Mutex;

const DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// Costs two forks and some bytes: the rules-only output of most tests.
const RULES: &str = "cat input | wc -c\n";
/// Cheaper than [`RULES`] with the same behaviour under the stubs.
const WINNER: &str = "echo done\n";

fn spec() -> OracleSpec {
    OracleSpec {
        image: format!("ghcr.io/paiml/shells@sha256:{DIGEST}"),
        work_dir: "/tmp/selfplay-learned-test".to_string(),
        timeout_secs: 5,
        memory_mb: 256,
        pids_limit: 64,
        include_zsh: false,
    }
}

struct Found;

impl RuntimeLookup for Found {
    fn find(&self, binary: &str) -> Option<String> {
        (binary == "podman").then(|| "/usr/bin/podman".to_string())
    }
}

struct Nothing;

impl RuntimeLookup for Nothing {
    fn find(&self, _binary: &str) -> Option<String> {
        None
    }
}

type Answer = fn(&Request) -> Result<Observation, SandboxError>;
type Second = fn(&[CaseReceipt]) -> Vec<CaseReceipt>;

/// A runner that records every request and answers from the request alone.
struct Stub {
    seen: Mutex<Vec<Request>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: Answer) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            answer,
        }
    }

    fn calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn scripts(&self) -> BTreeSet<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.stdin.clone())
            .collect()
    }
}

impl sb::sealed::Sealed for Stub {}

impl Runner for Stub {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        self.seen.lock().unwrap().push(request.clone());
        (self.answer)(request)
    }
}

fn shell_of(request: &Request) -> Shell {
    [Shell::Dash, Shell::BashPosix, Shell::BusyboxAsh, Shell::Zsh]
        .into_iter()
        .find(|s| request.args[15] == s.image_path())
        .expect("a known shell path")
}

fn version_of(shell: Shell) -> &'static str {
    match shell {
        Shell::Dash => "0.5.12",
        Shell::BashPosix => "5.2.21",
        Shell::BusyboxAsh => "1.36.1",
        Shell::Zsh => "5.9",
    }
}

fn observation(request: &Request, stdout: &str, stderr: &str) -> Observation {
    Observation {
        shell_version: version_of(shell_of(request)).to_string(),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
        exit_code: Some(0),
        timed_out: false,
        truncated: false,
        fs_entries: Vec::new(),
    }
}

/// A script that mentions `CHANGED` prints something else; every other script prints `hi`.
fn stdout_depends_on_script(request: &Request) -> Result<Observation, SandboxError> {
    let out = if request.stdin.contains("CHANGED") {
        "other\n"
    } else {
        "hi\n"
    };
    Ok(observation(request, out, ""))
}

/// A script that calls `cat input` writes a line to stderr under dash on the case `adv-newline`.
fn stderr_depends_on_script(request: &Request) -> Result<Observation, SandboxError> {
    let noisy = request.stdin.contains("cat input")
        && shell_of(request) == Shell::Dash
        && request.input.name == "adv-newline";
    Ok(observation(
        request,
        "hi\n",
        if noisy { "cat: error\n" } else { "" },
    ))
}

fn failing(_request: &Request) -> Result<Observation, SandboxError> {
    Err(SandboxError::Refused("the stub refuses".to_string()))
}

fn no_findings(_script: &str) -> Vec<LintFinding> {
    Vec::new()
}

/// A guarded finding on every script that is not the rules-only output.
fn unsafe_unless_rules(script: &str) -> Vec<LintFinding> {
    if script == RULES {
        Vec::new()
    } else {
        vec![LintFinding {
            code: "SEC001".to_string(),
            severity: Severity::Error,
        }]
    }
}

/// The stand-in for a sandbox second run: the candidate behaves the same the second time.
fn same_again(first: &[CaseReceipt]) -> Vec<CaseReceipt> {
    first.to_vec()
}

/// A second run that does not leave what the first run left.
fn drifting(first: &[CaseReceipt]) -> Vec<CaseReceipt> {
    let mut second = first.to_vec();
    for case in &mut second {
        for run in &mut case.runs {
            run.behaviour.stdout = b"drift\n".to_vec();
        }
    }
    second
}

fn to_winner(_script: &str, _arm: usize) -> String {
    WINNER.to_string()
}

fn to_changed(_script: &str, _arm: usize) -> String {
    "echo CHANGED\n".to_string()
}

fn to_padded(script: &str, _arm: usize) -> String {
    format!("{script}# padding\n")
}

fn unchanged(script: &str, _arm: usize) -> String {
    script.to_string()
}

fn never_called(_script: &str, _arm: usize) -> String {
    panic!("the rewriter must not be called")
}

const ALL_TRUE: Verdict = Verdict {
    learned: true,
    safety: true,
    parity: true,
    idempotent: true,
    win: true,
    stderr_ok: true,
};

fn fresh_policy() -> BanditPolicy {
    BanditPolicy::new(0)
}

// ----------------------------------------------------------------- F-SPLN-001

#[test]
fn test_SPLN_001_flag_off_returns_rules_only_and_calls_nothing() {
    let (spec, stub) = (spec(), Stub::new(failing));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let policy = fresh_policy();
    let result = learned_purify(false, RULES, &policy, &env, &no_findings, &never_called);
    assert_eq!(result.output, RULES);
    assert!(!result.accepted);
    assert_eq!(result.reason, LearnedReason::FlagOff);
    assert_eq!(result.verdict, Verdict::unverified(false));
    assert!(!result.verdict.learned);
    assert_eq!(stub.calls(), 0);
    // not even the lookup of a runtime: the flag off works where no runtime exists
    let bare = Environment::new(&spec, &Nothing, &stub);
    let off = learned_purify(false, RULES, &policy, &bare, &no_findings, &never_called);
    assert_eq!(
        (off.output.as_str(), off.reason),
        (RULES, LearnedReason::FlagOff)
    );
    assert_eq!(policy, fresh_policy());
}

// ----------------------------------------------------------------- F-SPLN-002..006

/// Run the candidate `rewrite` makes against the rules-only output `RULES` and return the result.
fn run_with(
    answer: Answer,
    second: Option<Second>,
    lint: &(dyn Fn(&str) -> Vec<LintFinding> + Sync),
    rewrite: &(dyn Fn(&str, usize) -> String + Sync),
) -> (LearnedResult, usize) {
    let (spec, stub) = (spec(), Stub::new(answer));
    let mut env = Environment::new(&spec, &Found, &stub);
    if let Some(second) = second {
        env = env.with_second(second);
    }
    let result = learned_purify(true, RULES, &fresh_policy(), &env, lint, rewrite);
    (result, stub.calls())
}

/// The baseline of every single-gate test: with the second run and a winner, all five gates hold.
#[test]
fn test_SPLN_002_a_candidate_failing_the_safety_gate_is_not_used() {
    let (result, calls) = run_with(
        stdout_depends_on_script,
        Some(same_again),
        &unsafe_unless_rules,
        &to_winner,
    );
    assert!(calls > 0, "the candidate was verified, not skipped");
    assert_eq!(result.output, RULES);
    assert!(!result.accepted);
    assert_eq!(
        result.verdict,
        Verdict {
            safety: false,
            ..ALL_TRUE
        }
    );
    assert_eq!(result.reason, LearnedReason::GateFailed(result.verdict));
}

#[test]
fn test_SPLN_003_a_candidate_failing_the_parity_gate_is_not_used() {
    let (result, _) = run_with(
        stdout_depends_on_script,
        Some(same_again),
        &no_findings,
        &to_changed,
    );
    assert_eq!(result.output, RULES);
    assert!(!result.accepted);
    assert_eq!(
        result.verdict,
        Verdict {
            parity: false,
            ..ALL_TRUE
        }
    );
}

#[test]
fn test_SPLN_004_a_candidate_failing_the_idempotency_gate_is_not_used() {
    let drift = run_with(
        stdout_depends_on_script,
        Some(drifting),
        &no_findings,
        &to_winner,
    )
    .0;
    assert_eq!(drift.output, RULES);
    assert!(!drift.accepted);
    assert_eq!(
        drift.verdict,
        Verdict {
            idempotent: false,
            ..ALL_TRUE
        }
    );
    // no second run at all is the same verdict (the production environment)
    let none = run_with(stdout_depends_on_script, None, &no_findings, &to_winner).0;
    assert_eq!(none.output, RULES);
    assert_eq!(
        none.verdict,
        Verdict {
            idempotent: false,
            ..ALL_TRUE
        }
    );
}

#[test]
fn test_SPLN_005_a_candidate_that_is_not_a_win_is_not_used() {
    let (result, _) = run_with(
        stdout_depends_on_script,
        Some(same_again),
        &no_findings,
        &to_padded,
    );
    assert_eq!(result.output, RULES);
    assert!(!result.accepted);
    assert_eq!(
        result.verdict,
        Verdict {
            win: false,
            ..ALL_TRUE
        }
    );
}

#[test]
fn test_SPLN_006_a_candidate_failing_the_stderr_gate_is_not_used() {
    let (result, _) = run_with(
        stderr_depends_on_script,
        Some(same_again),
        &no_findings,
        &to_winner,
    );
    assert_eq!(result.output, RULES);
    assert!(!result.accepted);
    assert_eq!(
        result.verdict,
        Verdict {
            stderr_ok: false,
            ..ALL_TRUE
        }
    );
}

// ----------------------------------------------------------------- F-SPLN-007

#[test]
fn test_SPLN_007_choose_output_returns_the_candidate_for_one_verdict_of_64() {
    let mut candidates = 0;
    for bits in 0_u8..64 {
        let bit = |n: u8| bits & (1 << n) != 0;
        let verdict = Verdict {
            learned: bit(0),
            safety: bit(1),
            parity: bit(2),
            idempotent: bit(3),
            win: bit(4),
            stderr_ok: bit(5),
        };
        let chosen = choose_output("rules", "candidate", verdict);
        if bits == 63 {
            assert_eq!(chosen, "candidate");
        } else {
            assert_eq!(chosen, "rules", "verdict {verdict:?}");
        }
        candidates += usize::from(chosen == "candidate");
    }
    assert_eq!(candidates, 1);
    assert_eq!(choose_output("rules", "candidate", ALL_TRUE), "candidate");
    assert_eq!(
        choose_output("rules", "candidate", Verdict::unverified(true)),
        "rules"
    );
    assert!(!Verdict::unverified(true).all_gates());
    assert!(ALL_TRUE.all_gates());
}

// ----------------------------------------------------------------- F-SPLN-008

#[test]
fn test_SPLN_008_no_runtime_unpinned_image_or_oracle_error_gives_rules_only() {
    let policy = fresh_policy();
    // no podman and no docker
    let (spec, stub) = (spec(), Stub::new(stdout_depends_on_script));
    let env = Environment::new(&spec, &Nothing, &stub).with_second(same_again);
    let r = learned_purify(true, RULES, &policy, &env, &no_findings, &never_called);
    assert_eq!(r.output, RULES);
    assert!(!r.accepted);
    assert!(
        matches!(r.reason, LearnedReason::OracleUnavailable(_)),
        "{:?}",
        r.reason
    );
    assert!(r.reason.to_string().contains("unavailable"));
    assert_eq!(r.verdict, Verdict::unverified(true));
    assert_eq!(stub.calls(), 0);
    // (the rewriter is `never_called`: with no runtime nothing is computed)
    // an image that is not digest-pinned
    let loose = OracleSpec {
        image: "alpine:latest".to_string(),
        ..spec
    };
    let env = Environment::new(&loose, &Found, &stub).with_second(same_again);
    let r = learned_purify(true, RULES, &policy, &env, &no_findings, &to_winner);
    assert_eq!(r.output, RULES);
    assert!(
        matches!(r.reason, LearnedReason::OracleUnavailable(_)),
        "{:?}",
        r.reason
    );
    assert_eq!(stub.calls(), 0);
    // an oracle that fails every call
    let (spec, failing_stub) = (self::spec(), Stub::new(failing));
    let env = Environment::new(&spec, &Found, &failing_stub).with_second(same_again);
    let r = learned_purify(true, RULES, &policy, &env, &no_findings, &to_winner);
    assert_eq!(r.output, RULES);
    assert!(!r.accepted);
    assert!(
        matches!(r.reason, LearnedReason::OracleUnavailable(_)),
        "{:?}",
        r.reason
    );
    assert_eq!(r.verdict, Verdict::unverified(true));
    assert!(failing_stub.calls() > 0, "the failure came from the oracle");
}

// ----------------------------------------------------------------- F-SPLN-009

#[test]
fn test_SPLN_009_a_candidate_equal_to_the_rules_only_output_is_not_run() {
    let (spec, stub) = (spec(), Stub::new(failing));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let r = learned_purify(true, RULES, &fresh_policy(), &env, &no_findings, &unchanged);
    assert_eq!(r.output, RULES);
    assert!(!r.accepted);
    assert_eq!(r.reason, LearnedReason::NoChange);
    assert_eq!(r.verdict, Verdict::unverified(true));
    assert_eq!(stub.calls(), 0);
}

// ----------------------------------------------------------------- F-SPLN-010

#[test]
fn test_SPLN_010_a_candidate_passing_every_gate_is_used() {
    let (spec, stub) = (spec(), Stub::new(stdout_depends_on_script));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    // a policy that has learned arm 5 for the features of RULES, so the arm depends on them
    let mut policy = fresh_policy();
    for _ in 0..50 {
        policy.observe_reward(&featurize(RULES), 5, FixedReward::ONE);
        policy.observe_reward(&featurize(RULES), 2, FixedReward::ZERO);
        policy.observe_reward(&featurize(WINNER), 2, FixedReward::ONE);
        policy.observe_reward(&featurize(WINNER), 5, FixedReward::ZERO);
    }
    let before = policy.to_bytes();
    let expected_arm = policy.clone().select_arm(&featurize(RULES));
    assert_ne!(
        expected_arm,
        policy.clone().select_arm(&featurize(WINNER)),
        "the arm is a function of the features"
    );
    let seen_arm = Mutex::new(Vec::new());
    let rewrite = |script: &str, arm: usize| {
        seen_arm.lock().unwrap().push((script.to_string(), arm));
        WINNER.to_string()
    };
    let r = learned_purify(true, RULES, &policy, &env, &no_findings, &rewrite);
    assert_eq!(r.output, WINNER);
    assert!(r.accepted);
    assert_eq!(r.verdict, ALL_TRUE);
    assert_eq!(r.reason, LearnedReason::Accepted { arm: expected_arm });
    assert!(r.reason.to_string().contains("accepted"));
    assert_eq!(
        *seen_arm.lock().unwrap(),
        vec![(RULES.to_string(), expected_arm)]
    );
    assert_eq!(
        policy.to_bytes(),
        before,
        "the caller's policy is not changed"
    );
}

// ----------------------------------------------------------------- F-SPLN-011

#[test]
fn test_SPLN_011_the_original_of_the_gates_is_the_rules_only_output() {
    // `cheap` is the rules-only output; the candidate beats a dirty `cat input | wc -c` but not `cheap`
    let cheap = "echo hi\n";
    let (spec, stub) = (spec(), Stub::new(stdout_depends_on_script));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let r = learned_purify(true, cheap, &fresh_policy(), &env, &no_findings, &to_winner);
    assert_eq!(r.output, cheap);
    assert!(!r.accepted);
    assert_eq!(
        r.verdict,
        Verdict {
            win: false,
            ..ALL_TRUE
        }
    );
    let want: BTreeSet<String> = [cheap.to_string(), WINNER.to_string()].into();
    assert_eq!(stub.scripts(), want);
}

// ----------------------------------------------------------------- F-SPLN-012

#[test]
fn test_SPLN_012_without_a_second_run_nothing_is_accepted_and_with_one_it_is() {
    let (spec, stub) = (spec(), Stub::new(stdout_depends_on_script));
    let production = Environment::new(&spec, &Found, &stub);
    assert!(production.second_runs(&[]).is_empty());
    let r = learned_purify(
        true,
        RULES,
        &fresh_policy(),
        &production,
        &no_findings,
        &to_winner,
    );
    assert_eq!(r.output, RULES);
    assert!(!r.accepted);
    assert_eq!(
        r.verdict,
        Verdict {
            idempotent: false,
            ..ALL_TRUE
        }
    );
    // the same call in an environment that supplies second runs accepts: only the environment differs
    let with_second = production.with_second(same_again);
    let r = learned_purify(
        true,
        RULES,
        &fresh_policy(),
        &with_second,
        &no_findings,
        &to_winner,
    );
    assert_eq!(r.output, WINNER);
    assert!(r.accepted);
    assert_eq!(r.verdict, ALL_TRUE);
}

// ----------------------------------------------------------------- F-SPLN-013

#[test]
fn test_SPLN_013_policy_bytes_are_read_or_refused() {
    assert_eq!(load_policy_bytes(None).unwrap(), BanditPolicy::new(0));
    let mut trained = BanditPolicy::new(5);
    let _ = trained.select_arm(&featurize(RULES));
    let bytes = trained.to_bytes();
    assert_eq!(load_policy_bytes(Some(&bytes)).unwrap(), trained);
    assert!(matches!(
        load_policy_bytes(Some(&[])),
        Err(PolicyError::Truncated { actual: 0, .. })
    ));
    assert!(matches!(
        load_policy_bytes(Some(&bytes[..POLICY_BYTE_LEN - 1])),
        Err(PolicyError::Truncated { .. })
    ));
    let mut long = bytes.clone();
    long.push(0);
    assert!(matches!(
        load_policy_bytes(Some(&long)),
        Err(PolicyError::Oversized { .. })
    ));
    let mut magic = bytes.clone();
    magic[0] ^= 1;
    assert!(matches!(
        load_policy_bytes(Some(&magic)),
        Err(PolicyError::InvalidMagic)
    ));
    let mut version = bytes;
    version[4..6].copy_from_slice(&(POLICY_FORMAT_VERSION + 1).to_le_bytes());
    assert!(matches!(
        load_policy_bytes(Some(&version)),
        Err(PolicyError::UnsupportedVersion { .. })
    ));
}
