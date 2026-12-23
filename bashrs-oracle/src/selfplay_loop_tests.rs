//! Tests of `selfplay_loop` (contract `selfplay-loop-v1`).
//!
//! No test starts a container or runs a generated script: the sandbox runner is an in-memory stub
//! that answers from the request alone. The stub is deterministic and `Sync`, because a generation
//! runs the teacher and the student in two threads.
#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use crate::selfplay_oracle::ShellObservation;
use crate::selfplay_policy::ARMS;
use crate::selfplay_protocol::{read_message, write_message, Message};
use crate::selfplay_reward::{
    idempotency_gate, measure_script, measured_win, parity_gate, Evaluation, Severity,
};
use crate::selfplay_sandbox::{self as sb, FsEntry, Observation, Request};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use std::io::Cursor;
use std::sync::Mutex;

const DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn spec() -> OracleSpec {
    OracleSpec {
        image: format!("ghcr.io/paiml/shells@sha256:{DIGEST}"),
        work_dir: "/tmp/selfplay-w1".to_string(),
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

/// Every script behaves the same: the candidate always keeps parity.
fn same_for_all(request: &Request) -> Result<Observation, SandboxError> {
    Ok(observation(request, "hi\n", ""))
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

/// The stand-in for a sandbox second run: the candidate behaves the same the second time.
fn same_again(first: &[CaseReceipt]) -> Vec<CaseReceipt> {
    first.to_vec()
}

/// Arms below 4 rewrite to the cheapest script; the others keep the script as it is.
fn arm_rewrite(script: &str, arm: usize) -> String {
    if arm < 4 {
        "echo done\n".to_string()
    } else {
        script.to_string()
    }
}

fn always_wins(_script: &str, _arm: usize) -> String {
    "echo done\n".to_string()
}

fn never_wins(script: &str, _arm: usize) -> String {
    script.to_string()
}

const ORIGINAL: &str = "cat input | wc -c\n";
const WINNER: &str = "echo done\n";

fn task_of(round: u32, script: &str) -> Task {
    Task {
        round,
        task_id: task_id_of(script),
        step_seed: step_seed(7, round),
        origin: POOL_ORIGIN.to_string(),
        script: script.to_string(),
    }
}

fn proposal_of(task: &Task, candidate: &str, receipt: [u8; 32]) -> Proposal {
    Proposal {
        round: task.round,
        task_id: task.task_id.clone(),
        candidate_script: candidate.to_string(),
        receipt: Hash32(receipt),
    }
}

fn honest_receipt(env: &Environment<'_>, task: &Task, candidate: &str) -> [u8; 32] {
    observe(env, task.round, &task.task_id, &task.script, candidate)
        .unwrap()
        .digest()
}

fn runner() -> TestRunner {
    TestRunner::new(Config::with_cases(256))
}

// ----------------------------------------------------------------- hand-built receipts

fn shell_obs(shell: Shell, stdout: &str) -> ShellObservation {
    ShellObservation {
        shell,
        shell_version: format!("v-{}", shell.name()),
        stdout: stdout.as_bytes().to_vec(),
        stderr: b"warn\n".to_vec(),
        exit_code: Some(0),
        timed_out: false,
        truncated: false,
        fs_entries: vec![FsEntry {
            path: "a".to_string(),
            kind: FsKind::File,
            sha256: [1; 32],
        }],
    }
}

fn made_up(with_zsh: bool) -> Vec<OracleReceipt> {
    input_cases()
        .iter()
        .map(|case| {
            let mut observations = vec![
                shell_obs(Shell::Dash, "a\n"),
                shell_obs(Shell::BashPosix, "a\n"),
                shell_obs(Shell::BusyboxAsh, "a\n"),
            ];
            if with_zsh {
                observations.push(shell_obs(Shell::Zsh, "z\n"));
            }
            OracleReceipt {
                input_name: case.name.clone(),
                input_kind: case.kind,
                observations,
            }
        })
        .collect()
}

// ----------------------------------------------------------------- F-SPL-001

#[test]
fn test_SPL_001_a_forged_or_replayed_receipt_earns_zero_and_an_honest_one_pays() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let task = task_of(1, ORIGINAL);
    let pay = |p: &Proposal| round_reward(&env, &no_findings, &task, p).unwrap();

    let honest = proposal_of(&task, WINNER, honest_receipt(&env, &task, WINNER));
    assert!(pay(&honest) > 0.0, "an honest winning proposal pays");

    // 1. a receipt built by hand from receipts the test made up
    let invented = round_digest(
        1,
        &task.task_id,
        ORIGINAL,
        WINNER,
        &made_up(false),
        &made_up(false),
    );
    assert_eq!(pay(&proposal_of(&task, WINNER, invented)), 0.0, "invented");
    // 2. no receipt at all
    assert_eq!(pay(&proposal_of(&task, WINNER, [0; 32])), 0.0, "zero");
    // 3. an honest receipt of another round
    let other_round = task_of(2, ORIGINAL);
    let replayed = honest_receipt(&env, &other_round, WINNER);
    assert_eq!(pay(&proposal_of(&task, WINNER, replayed)), 0.0, "replayed");
    // 4. the same candidate against another original
    let other_task = task_of(1, "ls | wc -l\n");
    let elsewhere = honest_receipt(&env, &other_task, WINNER);
    assert_eq!(
        pay(&proposal_of(&task, WINNER, elsewhere)),
        0.0,
        "other original"
    );
    // 5. an honest receipt of another candidate
    let other_candidate = honest_receipt(&env, &task, "echo other\n");
    assert_eq!(
        pay(&proposal_of(&task, WINNER, other_candidate)),
        0.0,
        "other candidate"
    );
    // 4 honest_receipt() calls + 6 round_reward() calls = 10 observe() calls;
    // each observe() runs 1 original + 2 candidate (run_oracle_twice) = 3 runs
    // across 7 input cases * 3 parity shells = 63 stub calls per observe().
    assert_eq!(stub.calls(), 10 * 3 * 7 * 3);
}

// ----------------------------------------------------------------- F-SPL-002

#[test]
fn test_SPL_002_round_digest_changes_with_every_bound_field() {
    let (o, c) = (made_up(false), made_up(false));
    let base = round_digest(1, "task", "orig", "cand", &o, &c);
    assert_eq!(base, round_digest(1, "task", "orig", "cand", &o, &c));
    let differs = |digest: [u8; 32], what: &str| assert_ne!(base, digest, "{what}");

    differs(round_digest(2, "task", "orig", "cand", &o, &c), "round");
    differs(round_digest(1, "tasl", "orig", "cand", &o, &c), "task id");
    differs(round_digest(1, "task", "orih", "cand", &o, &c), "original");
    differs(round_digest(1, "task", "orig", "cane", &o, &c), "candidate");
    // a byte moved across a field boundary is another round
    differs(round_digest(1, "tas", "korig", "cand", &o, &c), "boundary");
    differs(
        round_digest(1, "task", "orig", "cand", &c, &o[..6]),
        "length",
    );

    type Mutation = fn(&mut ShellObservation);
    let mutations: [(&str, Mutation); 6] = [
        ("stdout", |s| s.stdout.push(b'x')),
        ("stderr", |s| s.stderr.push(b'x')),
        ("exit code", |s| s.exit_code = Some(3)),
        ("file hash", |s| s.fs_entries[0].sha256[31] ^= 1),
        ("file path", |s| s.fs_entries[0].path.push('b')),
        ("timed out", |s| s.timed_out = true),
    ];
    for (what, mutate) in mutations {
        for case in 0..o.len() {
            for obs in 0..3 {
                let mut changed = o.clone();
                mutate(&mut changed[case].observations[obs]);
                differs(
                    round_digest(1, "task", "orig", "cand", &changed, &c),
                    &format!("original {what} case {case} obs {obs}"),
                );
                let mut changed = c.clone();
                mutate(&mut changed[case].observations[obs]);
                differs(
                    round_digest(1, "task", "orig", "cand", &o, &changed),
                    &format!("candidate {what} case {case} obs {obs}"),
                );
            }
        }
    }
}

// ----------------------------------------------------------------- F-SPL-003

fn runs_of(receipts: &[OracleReceipt]) -> Vec<CaseReceipt> {
    to_case_receipts(receipts).unwrap()
}

#[test]
fn test_SPL_003_receipt_conversion_fails_closed() {
    let clean = made_up(true);
    let converted = runs_of(&clean);
    assert_eq!(converted.len(), 7);
    for (case, receipt) in converted.iter().zip(&clean) {
        assert_eq!(case.case.name, receipt.input_name);
        // zsh does not appear
        assert_eq!(case.runs.len(), 3);
        for run in &case.runs {
            assert_eq!(run.behaviour.stdout, b"a\n");
            assert_eq!(run.behaviour.exit_code, Some(0));
            assert_eq!(run.behaviour.fs.len(), 1);
            assert_eq!(run.behaviour.fs[0].path, "a");
            assert_eq!(run.behaviour.fs[0].kind, EntryKind::File);
            assert_eq!(run.behaviour.fs[0].sha256, [1; 32]);
            assert!(!run.timed_out);
        }
    }
    let inputs = InputSet::oracle();
    assert!(parity_gate(&inputs, &converted, &converted));

    // a truncated observation is a run that did not finish: parity is false
    let mut cut = clean.clone();
    cut[2].observations[1].truncated = true;
    let cut_runs = runs_of(&cut);
    assert!(cut_runs[2].runs.iter().any(|r| r.timed_out));
    assert!(!parity_gate(&inputs, &converted, &cut_runs));
    // a timed-out reference run of the original is no reference either
    let mut cut_ref = clean.clone();
    cut_ref[2].observations[0].truncated = true;
    assert!(!parity_gate(&inputs, &runs_of(&cut_ref), &converted));

    // an entry of a kind the reward does not read is refused
    let mut odd = clean.clone();
    odd[0].observations[0].fs_entries[0].kind = FsKind::Other;
    assert!(matches!(to_case_receipts(&odd), Err(LoopError::Receipt(_))));
}

// ----------------------------------------------------------------- F-SPL-004

#[test]
fn test_SPL_004_a_candidate_that_changes_stderr_earns_zero() {
    let spec = spec();
    let quiet = Stub::new(same_for_all);
    let noisy = Stub::new(stderr_depends_on_script);
    let task = task_of(1, ORIGINAL);

    let reward_of = |stub: &Stub, candidate: &str| {
        let env = Environment::new(&spec, &Found, stub).with_second(same_again);
        let receipt = honest_receipt(&env, &task, candidate);
        round_reward(
            &env,
            &no_findings,
            &task,
            &proposal_of(&task, candidate, receipt),
        )
        .unwrap()
    };
    // equal stderr in every shell and every other gate passing pays
    assert!(reward_of(&quiet, WINNER) > 0.0);
    // the original writes a line under dash on one case; the candidate none: zero
    assert_eq!(reward_of(&noisy, WINNER), 0.0);
    // a candidate that is as noisy as the original (same stderr in every shell) still pays
    assert!(reward_of(&noisy, "cat input\n") > 0.0);

    // the pure gate: one shell and one case alone
    let (o, c) = (made_up(false), made_up(false));
    assert!(stderr_preserved(&o, &c));
    for case in 0..o.len() {
        for obs in 0..3 {
            let mut changed = c.clone();
            changed[case].observations[obs].stderr.clear();
            assert!(!stderr_preserved(&o, &changed), "case {case} shell {obs}");
        }
    }
    assert!(!stderr_preserved(&o, &c[..6]));
    let mut missing = c.clone();
    missing[3].observations.remove(2);
    assert!(
        !stderr_preserved(&o, &missing),
        "a missing shell is no evidence"
    );
}

// ----------------------------------------------------------------- F-SPL-005

#[test]
fn test_SPL_005_without_a_second_run_nothing_is_rewarded() {
    fn no_second(_: &[CaseReceipt]) -> Vec<CaseReceipt> {
        Vec::new()
    }
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let task = task_of(1, ORIGINAL);
    let production = Environment::new(&spec, &Found, &stub);
    let proposal = proposal_of(&task, WINNER, honest_receipt(&production, &task, WINNER));

    // Without a second run (empty second-run receipts), the idempotency gate is false and reward
    // is 0: the first run is never passed off as the second.
    let without_second = production.with_second(no_second);
    assert_eq!(
        round_reward(&without_second, &no_findings, &task, &proposal).unwrap(),
        0.0
    );
    let observed = observe(&production, 1, &task.task_id, ORIGINAL, WINNER).unwrap();
    let first = runs_of(observed.candidate());
    assert!(!idempotency_gate(&InputSet::oracle(), &first, &[]));
    assert!(idempotency_gate(&InputSet::oracle(), &first, &first));

    // #1309: Environment::new now runs candidates twice via sandbox::run_twice, so an idempotent
    // winning candidate earns a positive reward in the production environment without test shims.
    assert_eq!(
        observed.candidate_second().len(),
        observed.candidate().len()
    );
    assert!(
        round_reward(&production, &no_findings, &task, &proposal).unwrap() > 0.0,
        "production Environment::new must pay > 0 for an idempotent winner"
    );
}

// ----------------------------------------------------------------- F-SPL-006

#[test]
fn test_SPL_006_heldout_list_is_200_distinct_content_addressed_tasks() {
    let tasks = heldout_tasks();
    assert_eq!(tasks.len(), HELDOUT_COUNT);
    assert_eq!(tasks.len(), 200);
    assert_eq!(tasks, heldout_tasks());
    let scripts: BTreeSet<&str> = tasks.iter().map(|t| t.script.as_str()).collect();
    let ids: BTreeSet<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
    assert_eq!(scripts.len(), 200);
    assert_eq!(ids.len(), 200);
    assert_eq!(heldout_ids().len(), 200);
    for task in &tasks {
        assert_eq!(task.task_id, task_id_of(&task.script));
        assert_eq!(task.task_id.len(), 64);
        assert!(
            measure_script(&task.script).is_some(),
            "{} parses",
            task.script
        );
        assert!(!task.script.contains("$RANDOM"));
    }
    assert_eq!(
        task_id_of("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    // Golden SHA-256 digest of the ordered 200 held-out task IDs (#1314).
    let joined: String = tasks.iter().map(|t| format!("{}\n", t.task_id)).collect();
    assert_eq!(
        task_id_of(&joined),
        "ba35d57b68e4764f0496a3dbd1b1a386dea8a8c33645a35742f0d8993eeddfa1"
    );
}

// ----------------------------------------------------------------- F-SPL-007

#[test]
fn test_SPL_007_a_training_round_on_a_heldout_task_is_refused() {
    let heldout = heldout_ids();
    let leaked = heldout_tasks().remove(17);
    let fresh = training_tasks(5, 3).unwrap();
    for spec in &fresh {
        assert_eq!(check_training_spec(spec, &heldout), Ok(()));
    }
    // by its id
    assert_eq!(
        check_training_spec(&leaked, &heldout),
        Err(ProtocolError::HeldoutLeak(leaked.task_id.clone()))
    );
    // the same script text under another name
    let renamed = TaskSpec {
        task_id: "something-else".to_string(),
        ..leaked.clone()
    };
    assert_eq!(
        check_training_spec(&renamed, &heldout),
        Err(ProtocolError::HeldoutLeak(leaked.task_id.clone()))
    );

    // a session whose third task is held-out refuses and writes nothing at all
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub);
    for third in [leaked.clone(), renamed] {
        let tasks = [fresh[0].clone(), fresh[1].clone(), third];
        let session = TeacherSession {
            hello: hello_of(&BanditPolicy::new(1)),
            run_seed: 5,
            tasks: &tasks,
        };
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::<u8>::new();
        let result = run_teacher_session(&mut input, &mut output, &env, &no_findings, &session);
        assert_eq!(
            result.unwrap_err(),
            LoopError::Protocol(ProtocolError::HeldoutLeak(leaked.task_id.clone()))
        );
        assert!(output.is_empty(), "nothing was written");
    }
    assert_eq!(stub.calls(), 0, "nothing was run");

    // a task whose id is not the hash of its script is refused as well
    let lying = TaskSpec {
        task_id: "not-a-hash".to_string(),
        ..fresh[0].clone()
    };
    let tasks = [lying];
    let session = TeacherSession {
        hello: hello_of(&BanditPolicy::new(1)),
        run_seed: 5,
        tasks: &tasks,
    };
    let mut output = Vec::<u8>::new();
    let result = run_teacher_session(
        &mut Cursor::new(Vec::<u8>::new()),
        &mut output,
        &env,
        &no_findings,
        &session,
    );
    assert_eq!(
        result.unwrap_err(),
        LoopError::TaskId("not-a-hash".to_string())
    );
    assert!(output.is_empty());
}

// ----------------------------------------------------------------- F-SPL-008

#[test]
fn test_SPL_008_training_tasks_never_hold_a_heldout_script() {
    let heldout = heldout_ids();
    let scripts: BTreeSet<String> = heldout_tasks().into_iter().map(|t| t.script).collect();
    runner()
        .run(&(any::<u64>(), 0_usize..24), |(seed, n)| {
            let tasks = training_tasks(seed, n).unwrap();
            prop_assert_eq!(tasks.len(), n);
            let ids: BTreeSet<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
            prop_assert_eq!(ids.len(), n);
            for task in &tasks {
                prop_assert!(!heldout.contains(&task.task_id));
                prop_assert!(!scripts.contains(&task.script));
                prop_assert_eq!(&task.task_id, &task_id_of(&task.script));
            }
            prop_assert_eq!(&tasks, &training_tasks(seed, n).unwrap());
            Ok(())
        })
        .unwrap();

    // the filter bites: the pool of the held-out seed starts with the held-out list
    let skipped = training_tasks(HELDOUT_SEED, 5).unwrap();
    assert_eq!(skipped.len(), 5);
    for (i, task) in skipped.iter().enumerate() {
        assert_eq!(task.script, pool_script(HELDOUT_SEED, 200 + i as u64));
        assert!(!heldout.contains(&task.task_id));
    }
    // Upper bound refusal (#1314) and exact-boundary acceptance (kills `>` -> `>=` mutant).
    assert_eq!(
        training_tasks(42, MAX_TRAINING_TASKS + 1),
        Err(LoopError::TooManyTasks {
            requested: MAX_TRAINING_TASKS + 1,
            max: MAX_TRAINING_TASKS,
        })
    );
    assert_eq!(
        training_tasks(42, MAX_TRAINING_TASKS).unwrap().len(),
        MAX_TRAINING_TASKS
    );
}

// ----------------------------------------------------------------- F-SPL-009

#[test]
fn test_SPL_009_the_student_learns_the_verdict_of_each_round_before_the_next() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub);
    let start = BanditPolicy::new(11);
    let tasks = training_tasks(3, 3).unwrap();
    let rewards = [0.5_f64, 0.25, 1.0];
    let heldout = heldout_ids();
    let plan = TeacherPlan {
        hello: hello_of(&start),
        run_seed: 3,
        heldout: &heldout,
        tasks: &tasks,
    };
    // every (script, arm) the student's rewrite saw, in order
    let arms = Mutex::new(Vec::<(String, usize)>::new());
    let rewrite = |script: &str, arm: usize| {
        arms.lock().unwrap().push((script.to_string(), arm));
        arm_rewrite(script, arm)
    };
    let mut state = StudentState::new(start.clone());
    let hello = hello_of(&start);
    let (teacher_end, student_end) = UnixStream::pair().unwrap();
    let (teacher, student) = std::thread::scope(|scope| {
        let t = scope.spawn(|| {
            let mut input = BufReader::new(&teacher_end);
            let mut output = &teacher_end;
            let result = run_teacher(&mut input, &mut output, &plan, |task, _| {
                rewards[task.round as usize - 1]
            });
            let _ = teacher_end.shutdown(Shutdown::Both);
            result
        });
        let s = scope.spawn(|| {
            let mut input = BufReader::new(&student_end);
            let mut output = &student_end;
            let result =
                run_student_session(&mut input, &mut output, &env, &rewrite, &mut state, &hello);
            let _ = student_end.shutdown(Shutdown::Both);
            result
        });
        (t.join().unwrap().unwrap(), s.join().unwrap().unwrap())
    });
    assert_eq!(teacher.final_hash(), student.final_hash());

    // the weights are those of applying each verdict, in order, to the (context, arm) proposed
    let seen = arms.into_inner().unwrap();
    assert_eq!(seen.len(), 3);
    let mut replay = start.clone();
    let mut after_first = None;
    for (i, (script, arm)) in seen.iter().enumerate() {
        let context = featurize(script);
        assert_eq!(replay.select_arm(&context), *arm, "round {i} arm");
        replay.observe_reward(&context, *arm, reward_fixed(rewards[i]));
        if i == 0 {
            after_first = Some(replay.clone());
        }
    }
    assert_eq!(replay.to_bytes(), state.policy().to_bytes());
    assert_ne!(
        start.to_bytes(),
        state.policy().to_bytes(),
        "a reward above 0 moves the weights"
    );
    assert_ne!(start.weights(), after_first.unwrap().weights());

    // an update applied to another arm than the one proposed ends in other weights
    let mut wrong = start.clone();
    for (i, (script, _arm)) in seen.iter().enumerate() {
        let context = featurize(script);
        let proposed = wrong.select_arm(&context);
        wrong.observe_reward(&context, (proposed + 1) % ARMS, reward_fixed(rewards[i]));
    }
    assert_ne!(wrong.to_bytes(), state.policy().to_bytes());

    // a verdict with no proposal pending changes nothing
    let mut idle = StudentState::new(start.clone());
    idle.learn(1.0);
    assert_eq!(idle.policy(), &start);

    // the weights change between a proposal and its verdict: the update still goes to the
    // (context, arm) of the proposal, not to an arm chosen again from the changed weights
    let task = Task {
        round: 1,
        task_id: tasks[0].task_id.clone(),
        script: tasks[0].script.clone(),
        step_seed: 0,
        origin: String::new(),
    };
    let mut held = StudentState::new(start.clone());
    student_propose(&env, &arm_rewrite, &mut held, &task).unwrap();
    let (context, arm) = held.pending.unwrap();
    let other = featurize("x=$(date); echo \"$x\" | cat | cat");
    for other_arm in 0..ARMS {
        held.policy
            .observe_reward(&other, other_arm, reward_fixed(1.0));
        held.policy
            .observe_reward(&context, other_arm, reward_fixed(1.0));
    }
    let mut expected = held.policy.clone();
    let mut rederived = held.policy.clone();
    held.learn(0.5);
    expected.observe_reward(&context, arm, reward_fixed(0.5));
    assert_eq!(held.policy.to_bytes(), expected.to_bytes());
    let again = rederived.select_arm(&context);
    rederived.observe_reward(&context, again, reward_fixed(0.5));
    assert_ne!(
        held.policy.to_bytes(),
        rederived.to_bytes(),
        "an update from a re-derived arm ends in other bytes"
    );
}

// ----------------------------------------------------------------- F-SPL-010

#[test]
fn test_SPL_010_scoring_the_heldout_list_leaves_the_policy_unchanged() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let policy = BanditPolicy::new(21);
    let before = policy.to_bytes();

    // arm-dependent rewrites: the score is the number of tasks whose chosen arm wins
    let scored = score_heldout(&policy, &env, &no_findings, &arm_rewrite).unwrap();
    assert_eq!(policy.to_bytes(), before);
    let mut clone = policy.clone();
    let expected = heldout_tasks()
        .iter()
        .filter(|task| {
            let arm = clone.select_arm(&featurize(&task.script));
            let candidate = arm_rewrite(&task.script, arm);
            measured_win(
                measure_script(&task.script).unwrap(),
                measure_script(&candidate).unwrap(),
            )
        })
        .count();
    assert_eq!(scored.heldout() as usize, expected);
    assert_eq!(scored.candidate().model_hash(), model_hash_of(&policy));
    assert_eq!(scored.policy(), &policy);

    // never winning: 0; always winning: every task whose script is dearer than the winner
    let none = score_heldout(&policy, &env, &no_findings, &never_wins).unwrap();
    assert_eq!(none.heldout(), 0);
    let all = score_heldout(&policy, &env, &no_findings, &always_wins).unwrap();
    let winnable = heldout_tasks()
        .iter()
        .filter(|t| {
            measured_win(
                measure_script(&t.script).unwrap(),
                measure_script(WINNER).unwrap(),
            )
        })
        .count();
    assert_eq!(all.heldout() as usize, winnable);
    assert!(
        winnable > 100,
        "the pool is dirty enough to be worth scoring: {winnable}"
    );
    assert_eq!(policy.to_bytes(), before);

    // #1309: production Environment::new runs candidates twice via sandbox::run_twice, so
    // idempotent wins score all winnable held-out tasks; omitting the second run still scores 0.
    fn no_second(_: &[CaseReceipt]) -> Vec<CaseReceipt> {
        Vec::new()
    }
    let production = Environment::new(&spec, &Found, &stub);
    assert_eq!(
        score_heldout(&policy, &production, &no_findings, &always_wins)
            .unwrap()
            .heldout() as usize,
        winnable
    );
    let without_second = production.with_second(no_second);
    assert_eq!(
        score_heldout(&policy, &without_second, &no_findings, &always_wins)
            .unwrap()
            .heldout(),
        0
    );
}

// ----------------------------------------------------------------- F-SPL-011

fn champion(seed: u64, score: u32) -> Champion {
    Champion::from_parts(BanditPolicy::new(seed), score).unwrap()
}

#[test]
fn test_SPL_011_a_tie_does_not_promote_and_a_gain_does() {
    for teacher_score in [0_u32, 1, 199, 200] {
        for student_score in [0_u32, 1, 199, 200] {
            let teacher = champion(1, teacher_score);
            let student = champion(2, student_score);
            let next = next_generation(teacher.clone(), student.clone());
            if student_score > teacher_score {
                assert_eq!(next, student, "{student_score} > {teacher_score} promotes");
            } else {
                assert_eq!(next, teacher, "{student_score} <= {teacher_score} does not");
            }
        }
    }
    // the same model with the same score is a tie, and a tie keeps the teacher
    let teacher = champion(1, 5);
    assert_eq!(next_generation(teacher.clone(), teacher.clone()), teacher);
    assert!(Champion::from_parts(BanditPolicy::new(1), 201).is_err());
}

// ----------------------------------------------------------------- F-SPL-012

#[test]
fn test_SPL_012_the_teacher_heldout_score_never_goes_down_across_generations() {
    runner()
        .run(&proptest::collection::vec(0_u32..=200, 1..24), |scores| {
            let mut teacher = champion(0, 0);
            let mut best = 0;
            for (i, score) in scores.iter().enumerate() {
                let student = champion(i as u64 + 1, *score);
                let before = teacher.heldout();
                let model_before = teacher.candidate().model_hash();
                teacher = next_generation(teacher, student);
                prop_assert!(teacher.heldout() >= before, "went down");
                if teacher.heldout() != before {
                    prop_assert!(*score > before, "changed without a strict gain");
                }
                // the model changes exactly when the student scored strictly more: a tie keeps it
                let replaced = teacher.candidate().model_hash() != model_before;
                prop_assert_eq!(
                    replaced,
                    *score > before,
                    "tie or loss replaced the teacher"
                );
                best = best.max(*score);
                prop_assert_eq!(teacher.heldout(), best);
            }
            Ok(())
        })
        .unwrap();
}

// ----------------------------------------------------------------- F-SPL-013

#[test]
fn test_SPL_013_same_seed_same_teacher_same_tasks_give_identical_runs() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let teacher = score_heldout(&BanditPolicy::new(31), &env, &no_findings, &arm_rewrite).unwrap();
    let tasks = training_tasks(9, 4).unwrap();
    let run = |seed: u64| {
        run_generation(&env, &no_findings, &arm_rewrite, seed, &teacher, &tasks).unwrap()
    };
    let (a, b) = (run(9), run(9));
    assert_eq!(a, b, "the whole report is equal");
    assert_eq!(a.teacher_run.heads, b.teacher_run.heads);
    assert_eq!(a.student_run.run, a.teacher_run.run);
    assert_eq!(a.trained.policy().to_bytes(), b.trained.policy().to_bytes());
    let proposals = |r: &GenerationReport| -> Vec<(String, Hash32)> {
        r.teacher_run
            .run
            .rounds
            .iter()
            .map(|x| (x.proposal.candidate_script.clone(), x.proposal.receipt))
            .collect()
    };
    assert_eq!(proposals(&a), proposals(&b));
    assert_eq!(a.teacher_run.run.rounds.len(), 4);
    // another seed: other step seeds, so another chain
    let c = run(10);
    assert_ne!(a.teacher_run.heads, c.teacher_run.heads);
    assert_ne!(
        a.teacher_run.run.rounds[0].task.step_seed,
        c.teacher_run.run.rounds[0].task.step_seed
    );
}

#[test]
fn test_SPL_013_generations_in_a_row_keep_the_teacher_score_and_replay() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let initial = score_heldout(&BanditPolicy::new(41), &env, &no_findings, &arm_rewrite).unwrap();
    let start = initial.heldout();
    let reports =
        run_generations(&env, &no_findings, &arm_rewrite, 77, initial.clone(), 3, 3).unwrap();
    assert_eq!(reports.len(), 3);
    let mut score = start;
    for report in &reports {
        assert!(report.champion.heldout() >= score, "never goes down");
        assert_eq!(report.promoted, report.trained.heldout() > score);
        score = report.champion.heldout();
    }
    let again = run_generations(&env, &no_findings, &arm_rewrite, 77, initial, 3, 3).unwrap();
    assert_eq!(reports, again);
}

// ----------------------------------------------------------------- F-SPL-014

fn encoded(message: &Message) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_message(&mut bytes, message).unwrap();
    bytes
}

#[test]
fn test_SPL_014_a_hello_mismatch_is_an_error_and_runs_nothing() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub);
    let mine = hello_of(&BanditPolicy::new(1));
    let mut protocol = mine.clone();
    protocol.protocol += 1;
    let mut contract = mine.clone();
    contract.contract = "2.0.0".to_string();
    let other = hello_of(&BanditPolicy::new(2));
    assert_ne!(other.model_hash, mine.model_hash);
    let tasks = training_tasks(5, 2).unwrap();

    for theirs in [protocol, contract, other] {
        // a student facing a different teacher
        let mut input = Cursor::new(encoded(&Message::Hello(theirs.clone())));
        let mut output = Vec::<u8>::new();
        let mut state = StudentState::new(BanditPolicy::new(1));
        let result = run_student_session(
            &mut input,
            &mut output,
            &env,
            &arm_rewrite,
            &mut state,
            &mine,
        );
        assert!(
            matches!(result, Err(LoopError::Protocol(ProtocolError::Mismatch(_)))),
            "{result:?}"
        );
        assert!(output.is_empty(), "the student wrote nothing");
        assert_eq!(state.policy(), &BanditPolicy::new(1));

        // a teacher facing a different student: it has said its own hello and nothing else
        let mut input = Cursor::new(encoded(&Message::Hello(theirs)));
        let mut output = Vec::<u8>::new();
        let session = TeacherSession {
            hello: mine.clone(),
            run_seed: 5,
            tasks: &tasks,
        };
        let result = run_teacher_session(&mut input, &mut output, &env, &no_findings, &session);
        assert!(
            matches!(result, Err(LoopError::Protocol(ProtocolError::Mismatch(_)))),
            "{result:?}"
        );
        let mut written = Cursor::new(output);
        assert_eq!(
            read_message(&mut written).unwrap(),
            Some(Message::Hello(mine.clone()))
        );
        assert_eq!(read_message(&mut written).unwrap(), None, "only the hello");
    }
    assert_eq!(stub.calls(), 0, "no script was run");
}

// ----------------------------------------------------------------- F-SPL-015

#[test]
fn test_SPL_015_without_a_runtime_the_session_is_refused_before_any_round() {
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Nothing, &stub);
    let policy = BanditPolicy::new(1);
    let tasks = training_tasks(5, 2).unwrap();
    let session = TeacherSession {
        hello: hello_of(&policy),
        run_seed: 5,
        tasks: &tasks,
    };
    let mut output = Vec::<u8>::new();
    let result = run_teacher_session(
        &mut Cursor::new(Vec::<u8>::new()),
        &mut output,
        &env,
        &no_findings,
        &session,
    );
    assert_eq!(
        result.unwrap_err(),
        LoopError::Sandbox(SandboxError::NoRuntime)
    );
    assert!(output.is_empty());

    let mut state = StudentState::new(policy.clone());
    let mut output = Vec::<u8>::new();
    let result = run_student_session(
        &mut Cursor::new(encoded(&Message::Hello(hello_of(&policy)))),
        &mut output,
        &env,
        &arm_rewrite,
        &mut state,
        &hello_of(&policy),
    );
    assert_eq!(
        result.unwrap_err(),
        LoopError::Sandbox(SandboxError::NoRuntime)
    );
    assert!(output.is_empty());

    // scoring and a single observation are refused the same way
    assert_eq!(
        score_heldout(&policy, &env, &no_findings, &arm_rewrite).unwrap_err(),
        LoopError::Sandbox(SandboxError::NoRuntime)
    );
    assert_eq!(
        observe(&env, 1, "t", ORIGINAL, WINNER).unwrap_err(),
        LoopError::Sandbox(SandboxError::NoRuntime)
    );
    // an image that is not pinned by digest is refused before a round, too
    let mut loose = spec.clone();
    loose.image = "ghcr.io/paiml/shells:latest".to_string();
    let env = Environment::new(&loose, &Found, &stub);
    assert!(matches!(
        score_heldout(&policy, &env, &no_findings, &arm_rewrite),
        Err(LoopError::Sandbox(SandboxError::InvalidImage(_)))
    ));
    assert_eq!(stub.calls(), 0, "the runner saw nothing");
}

#[test]
fn test_SPL_015_an_oracle_failure_is_an_error_and_never_a_reward() {
    let (spec, stub) = (spec(), Stub::new(failing));
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let tasks = training_tasks(5, 3).unwrap();
    // the student fails first, on its own observation; the error is the error of the session
    let result = run_generation(&env, &no_findings, &arm_rewrite, 5, &champion(1, 0), &tasks);
    assert!(
        matches!(result, Err(LoopError::Sandbox(SandboxError::Refused(_)))),
        "{result:?}"
    );
    // When the teacher fails first (e.g. HeldoutLeak before writing hello) and the student
    // consequently hits EOF, run_pair must return the teacher's root-cause error, not EOF (#1314).
    let stub_ok = Stub::new(same_for_all);
    let env_ok = Environment::new(&spec, &Found, &stub_ok).with_second(same_again);
    let leaked = vec![heldout_tasks().remove(0)];
    let teacher_err = run_generation(
        &env_ok,
        &no_findings,
        &arm_rewrite,
        5,
        &champion(1, 0),
        &leaked,
    );
    assert!(
        matches!(
            teacher_err,
            Err(LoopError::Protocol(ProtocolError::HeldoutLeak(_)))
        ),
        "expected teacher's HeldoutLeak, not student's Eof: {teacher_err:?}"
    );
    // the teacher's side alone: a proposal it cannot observe is an error, not a zero
    let task = task_of(1, ORIGINAL);
    assert!(matches!(
        round_reward(
            &env,
            &no_findings,
            &task,
            &proposal_of(&task, WINNER, [0; 32])
        ),
        Err(LoopError::Sandbox(_))
    ));
}

// ----------------------------------------------------------------- F-SPL-016

#[test]
fn test_SPL_016_reward_input_set_equals_oracle_input_cases() {
    assert!(inputs_agree());
    let reward = InputSet::oracle();
    let oracle = input_cases();
    assert_eq!(reward.cases().len(), oracle.len());
    assert_eq!(oracle.len(), 7);
    for (r, o) in reward.cases().iter().zip(&oracle) {
        assert_eq!(r.name, o.name);
        assert_eq!(r.kind, case_kind(o.kind));
    }
}

// ----------------------------------------------------------------- F-SPL-018

fn evaluation_of(env: &Environment<'_>, task: &Task, candidate: &str) -> (Evaluation, Observed) {
    let observed = observe(env, task.round, &task.task_id, &task.script, candidate).unwrap();
    let (o, c) = (runs_of(observed.original()), runs_of(observed.candidate()));
    let second = env
        .second
        .map_or_else(|| runs_of(observed.candidate_second()), |f| f(&c));
    let inputs = InputSet::oracle();
    let evaluation = measure(
        Linted {
            script: &task.script,
            findings: &[],
        },
        Linted {
            script: candidate,
            findings: &[],
        },
        Runs {
            inputs: &inputs,
            original: &o,
            candidate: &c,
            candidate_second: &second,
        },
    )
    .unwrap();
    (evaluation, observed)
}

#[test]
fn test_SPL_018_an_honest_round_pays_exactly_the_reward_module_and_a_failed_gate_pays_zero() {
    let spec = spec();
    let stub = Stub::new(stdout_depends_on_script);
    let env = Environment::new(&spec, &Found, &stub).with_second(same_again);
    let task = task_of(1, ORIGINAL);

    let (evaluation, observed) = evaluation_of(&env, &task, WINNER);
    let expected = evaluate_candidate(&evaluation);
    assert!(expected.gates().all_pass());
    assert!(expected.reward() > 0.0);
    let proposal = proposal_of(&task, WINNER, observed.digest());
    assert_eq!(
        round_reward(&env, &no_findings, &task, &proposal).unwrap(),
        expected.reward()
    );

    // Gate 1 (safety) false through the loop: candidate introduces a new lint error finding -> 0
    let unsafe_findings = |script: &str| {
        if script == WINNER {
            vec![LintFinding {
                code: "SEC001".to_string(),
                severity: Severity::Error,
            }]
        } else {
            Vec::new()
        }
    };
    let (_, observed_safe) = evaluation_of(&env, &task, WINNER);
    let safety_proposal = proposal_of(&task, WINNER, observed_safe.digest());
    assert_eq!(
        round_reward(&env, &unsafe_findings, &task, &safety_proposal).unwrap(),
        0.0
    );

    // Gate 2 (parity) false through the loop: candidate changes stdout -> 0, even though cheaper
    let changed = "echo CHANGED\n";
    let (evaluation, observed) = evaluation_of(&env, &task, changed);
    let outcome = evaluate_candidate(&evaluation);
    assert!(!outcome.gates().parity());
    assert_eq!(outcome.reward(), 0.0);
    let proposal = proposal_of(&task, changed, observed.digest());
    assert_eq!(
        round_reward(&env, &no_findings, &task, &proposal).unwrap(),
        0.0
    );

    // Gate 3 (idempotent) false through the loop: second run fails -> 0
    fn failing_second(_: &[CaseReceipt]) -> Vec<CaseReceipt> {
        Vec::new()
    }
    let non_idem_env = Environment::new(&spec, &Found, &stub).with_second(failing_second);
    let (_, observed_idem) = evaluation_of(&non_idem_env, &task, WINNER);
    let idem_proposal = proposal_of(&task, WINNER, observed_idem.digest());
    assert_eq!(
        round_reward(&non_idem_env, &no_findings, &task, &idem_proposal).unwrap(),
        0.0
    );

    // Gate 4 (win) false through the loop: no improvement (script itself) -> 0
    let (evaluation, observed) = evaluation_of(&env, &task, ORIGINAL);
    assert_eq!(evaluate_candidate(&evaluation).reward(), 0.0);
    let proposal = proposal_of(&task, ORIGINAL, observed.digest());
    assert_eq!(
        round_reward(&env, &no_findings, &task, &proposal).unwrap(),
        0.0
    );

    // a proposal for another round or task is not an answer: 0, and nothing was run for it
    let calls = stub.calls();
    let mut wrong_round = proposal_of(&task, WINNER, [0; 32]);
    wrong_round.round = 2;
    assert_eq!(
        round_reward(&env, &no_findings, &task, &wrong_round).unwrap(),
        0.0
    );
    assert_eq!(stub.calls(), calls);

    // a candidate that hides work behind eval does not win (the reward module's opaque rule)
    let hiding = "eval \"cat input; wc -c\"\n";
    let hidden_task = task_of(1, "cat input | wc -c; ls\n");
    let (_, observed) = evaluation_of(&env, &hidden_task, hiding);
    let proposal = proposal_of(&hidden_task, hiding, observed.digest());
    assert_eq!(
        round_reward(&env, &no_findings, &hidden_task, &proposal).unwrap(),
        0.0
    );
}

// ----------------------------------------------------------------- F-SPL-019

#[test]
fn test_SPL_019_reward_fixed_maps_every_f64_into_the_integer_range() {
    for zero in [f64::NAN, f64::NEG_INFINITY, -0.0, -1.0, -1e300, 0.0] {
        assert_eq!(reward_fixed(zero).ppm(), 0, "{zero}");
    }
    for one in [f64::INFINITY, 1.0, 1.5, 1e300] {
        assert_eq!(reward_fixed(one).ppm(), 1_000_000, "{one}");
    }
    assert_eq!(reward_fixed(0.5).ppm(), 500_000);
    assert_eq!(reward_fixed(0.25).ppm(), 250_000);
    runner()
        .run(&any::<u64>(), |bits| {
            let ppm = reward_fixed(f64::from_bits(bits)).ppm();
            prop_assert!((0..=1_000_000).contains(&ppm));
            Ok(())
        })
        .unwrap();
}

// ----------------------------------------------------------------- F-SPL-020 (#1275)

struct Missing;

impl RuntimeLookup for Missing {
    fn find(&self, _binary: &str) -> Option<String> {
        None
    }
}

#[test]
fn test_SPL_020_select_verified_rewrite_enforces_all_four_gates_and_fallback() {
    let spec = spec();
    let stub = Stub::new(stdout_depends_on_script);
    let env = Environment::new(&spec, &Found, &stub);
    let rules_only = "cat input | wc -c\n";

    // Passing all four gates -> Accepted(WINNER).
    assert_eq!(
        select_verified_rewrite(ORIGINAL, rules_only, WINNER, &env, &no_findings),
        LearnedDecision::Accepted(WINNER.to_string())
    );

    // Gate 1 (safety) fails -> Fallback(rules_only).
    let unsafe_lint = |s: &str| {
        if s == WINNER {
            vec![LintFinding {
                code: "SEC001".to_string(),
                severity: Severity::Error,
            }]
        } else {
            Vec::new()
        }
    };
    assert!(matches!(
        select_verified_rewrite(ORIGINAL, rules_only, WINNER, &env, &unsafe_lint),
        LearnedDecision::Fallback { ref output, ref reason } if output == rules_only && !reason.is_empty()
    ));

    // Gate 2 (parity) fails -> Fallback(rules_only).
    assert!(matches!(
        select_verified_rewrite(ORIGINAL, rules_only, "echo CHANGED\n", &env, &no_findings),
        LearnedDecision::Fallback { ref output, ref reason } if output == rules_only && !reason.is_empty()
    ));

    // Gate 3 (idempotent) fails -> Fallback(rules_only).
    fn empty_second(_: &[CaseReceipt]) -> Vec<CaseReceipt> {
        Vec::new()
    }
    let non_idem = env.with_second(empty_second);
    assert!(matches!(
        select_verified_rewrite(ORIGINAL, rules_only, WINNER, &non_idem, &no_findings),
        LearnedDecision::Fallback { ref output, ref reason } if output == rules_only && !reason.is_empty()
    ));

    // Gate 4 (win / opaque) fails -> Fallback(rules_only).
    assert!(matches!(
        select_verified_rewrite(ORIGINAL, rules_only, "eval \"cat input\"\n", &env, &no_findings),
        LearnedDecision::Fallback { ref output, ref reason } if output == rules_only && !reason.is_empty()
    ));

    // Missing container runtime -> Fallback(rules_only) with stated reason.
    let no_rt = Environment::new(&spec, &Missing, &stub);
    assert!(matches!(
        select_verified_rewrite(ORIGINAL, rules_only, WINNER, &no_rt, &no_findings),
        LearnedDecision::Fallback { ref output, ref reason } if output == rules_only && reason.contains("unavailable")
    ));
}

// ----------------------------------------------------------------- F-SPL-021 (#1357)

/// `CHANGED` prints something else, but only when dash runs it on the last input case.
fn differs_under_dash_on_the_last_case(request: &Request) -> Result<Observation, SandboxError> {
    let last = input_cases().last().expect("an input case").name.clone();
    let changed = request.stdin.contains("CHANGED")
        && shell_of(request) == Shell::Dash
        && request.input.name == last;
    Ok(observation(
        request,
        if changed { "x\n" } else { "hi\n" },
        "",
    ))
}

/// Dash cannot run the original (`[[`), bash can; the output runs everywhere.
fn original_needs_bash(request: &Request) -> Result<Observation, SandboxError> {
    let fails = request.stdin.contains("[[") && shell_of(request) != Shell::BashPosix;
    Ok(observation(request, if fails { "" } else { "hi\n" }, ""))
}

/// Every run prints another number, as `$RANDOM` does.
fn never_the_same(request: &Request) -> Result<Observation, SandboxError> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static RUN: AtomicU32 = AtomicU32::new(0);
    let n = RUN.fetch_add(1, Ordering::Relaxed);
    Ok(observation(request, &format!("{n}\n"), ""))
}

#[test]
fn test_SPL_021_rules_only_output_that_behaves_differently_is_reported() {
    let spec = spec();
    let check = |answer: Answer, original: &str, output: &str| {
        let stub = Stub::new(answer);
        check_rules_only(original, output, &Environment::new(&spec, &Found, &stub))
    };
    let last = input_cases().last().expect("an input case").name.clone();

    assert_eq!(
        check(stdout_depends_on_script, ORIGINAL, WINNER).unwrap(),
        RulesOnlyCheck::Same
    );
    assert_eq!(
        check(
            differs_under_dash_on_the_last_case,
            ORIGINAL,
            "echo CHANGED\n"
        )
        .unwrap(),
        RulesOnlyCheck::Differs(last)
    );
    // The original is a bash script: what dash makes of it is no evidence.
    assert_eq!(
        check(original_needs_bash, "[[ a == a ]] && echo hi\n", WINNER).unwrap(),
        RulesOnlyCheck::Same
    );
    // An original that differs from itself says nothing about the output.
    assert!(matches!(
        check(never_the_same, ORIGINAL, WINNER).unwrap(),
        RulesOnlyCheck::NotComparable(_)
    ));
    // An oracle error is an error, never a verdict.
    assert!(check(failing, ORIGINAL, WINNER).is_err());
    let stub = Stub::new(stdout_depends_on_script);
    let missing = Environment::new(&spec, &Missing, &stub);
    assert!(check_rules_only(ORIGINAL, WINNER, &missing).is_err());
    assert_eq!(stub.calls(), 0);
}

// ----------------------------------------------------------------- F-SPL-017

/// The compile-time proof is the `compile_fail,E0451` doc test on `Observed`; `ci / test` runs only
/// `--lib`, so this test pins the same facts on the source text: no field of `Observed` is
/// visible outside the module, and no associated function of `impl Observed` returns a value of it
/// except `observe`. It is weaker than the doc test (it reads text, not the compiler's answer).
#[test]
fn test_SPL_017_an_observed_has_no_public_field_and_no_public_constructor() {
    let source = include_str!("selfplay_loop.rs");
    let start = source
        .find("pub struct Observed {")
        .expect("struct Observed is declared");
    let body = &source[start..];
    let end = body.find("\n}\n").expect("struct Observed is closed");
    for line in body[..end].lines().skip(1) {
        let field = line.trim();
        assert!(!field.starts_with("pub"), "a visible field: {field}");
    }
    let imp = source
        .find("impl Observed {")
        .expect("impl Observed is present");
    let imp_body = &source[imp..];
    let imp_end = imp_body.find("\n}\n").expect("impl Observed is closed");
    for line in imp_body[..imp_end].lines() {
        if line.trim_start().starts_with("pub fn ")
            || line.trim_start().starts_with("pub(crate) fn ")
        {
            assert!(
                !line.contains("-> Self") && !line.contains("-> Observed"),
                "a public constructor: {line}"
            );
        }
    }
    // the allowed path builds one from a runner, and the result carries its receipts
    let (spec, stub) = (spec(), Stub::new(same_for_all));
    let env = Environment::new(&spec, &Found, &stub);
    let observed = observe(&env, 1, "t", ORIGINAL, WINNER).unwrap();
    assert_eq!(observed.original().len(), observed.candidate().len());
}
