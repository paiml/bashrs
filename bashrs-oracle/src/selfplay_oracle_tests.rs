//! Tests of `selfplay_oracle` (contract `selfplay-oracle-v1`).
//!
//! No unit test starts a container or runs a generated script: the sandbox runner is a recording
//! fake. The one test that needs a real container is `#[ignore]`.
#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use super::*;
use crate::selfplay_sandbox::{self as sb, FsKind, Request, Runtime};
use proptest::prelude::*;
use std::cell::RefCell;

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

fn entry(path: &str, byte: u8) -> FsEntry {
    FsEntry {
        path: path.to_string(),
        kind: FsKind::File,
        sha256: [byte; 32],
    }
}

fn obs(shell: Shell, out: &str) -> ShellObservation {
    ShellObservation {
        shell,
        shell_version: format!("v-{}", shell.name()),
        stdout: out.as_bytes().to_vec(),
        stderr: Vec::new(),
        exit_code: Some(0),
        timed_out: false,
        truncated: false,
        fs_entries: vec![entry("a", 1), entry("b", 2)],
    }
}

fn receipt_of(observations: Vec<ShellObservation>) -> OracleReceipt {
    OracleReceipt {
        input_name: "clean-plain".to_string(),
        input_kind: InputKind::Clean,
        observations,
    }
}

fn agreeing() -> OracleReceipt {
    receipt_of(vec![
        obs(Shell::Dash, "a\n"),
        obs(Shell::BashPosix, "a\n"),
        obs(Shell::BusyboxAsh, "a\n"),
    ])
}

fn change(r: &OracleReceipt, shell: Shell, f: impl Fn(&mut ShellObservation)) -> OracleReceipt {
    let mut r = r.clone();
    r.observations
        .iter_mut()
        .filter(|o| o.shell == shell)
        .for_each(f);
    r
}

fn suite(all_agree: bool) -> Vec<OracleReceipt> {
    input_cases()
        .iter()
        .map(|i| {
            let mut r = agreeing();
            r.input_name = i.name.clone();
            r.input_kind = i.kind;
            if !all_agree && i.name == "adv-single-quote" {
                r = change(&r, Shell::BusyboxAsh, |o| o.stdout.push(b'!'));
            }
            r
        })
        .collect()
}

// ----------------------------------------------------------------- F-SPO-001

#[test]
fn test_SPO_001_parity_needs_all_three_shells_to_agree() {
    let base = agreeing();
    assert!(parity(&base));
    for shell in Shell::PARITY {
        assert!(
            !parity(&change(&base, shell, |o| o.stdout.push(b'x'))),
            "stdout {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.exit_code = Some(1))),
            "exit {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.exit_code = None)),
            "signal {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.fs_entries[1].sha256[31] ^= 1)),
            "file hash {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.fs_entries.push(entry("c", 3)))),
            "extra file {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.fs_entries[0].kind = FsKind::Dir)),
            "kind {shell:?}"
        );
        assert!(
            !parity(&change(&base, shell, |o| o.timed_out = true)),
            "timeout {shell:?}"
        );
        let mut absent = base.clone();
        absent.observations.retain(|o| o.shell != shell);
        assert!(!parity(&absent), "absent {shell:?}");
        let mut twice = base.clone();
        twice.observations.push(obs(shell, "a\n"));
        assert!(!parity(&twice), "present twice {shell:?}");
    }
    assert!(!parity(&receipt_of(Vec::new())));
    // The last clause of the prediction, asserted by this bound test: a zsh observation, even a
    // different or timed-out one, leaves parity true, and so do stderr, versions and file order.
    test_SPO_001_parity_ignores_stderr_versions_file_order_and_zsh();
}

#[test]
fn test_SPO_001_parity_ignores_stderr_versions_file_order_and_zsh() {
    let base = agreeing();
    let noisy = change(&base, Shell::Dash, |o| o.stderr = b"warning".to_vec());
    assert!(parity(&noisy));
    let renamed = change(&base, Shell::BashPosix, |o| o.shell_version = "9.9".into());
    assert!(parity(&renamed));
    let shuffled = change(&base, Shell::BusyboxAsh, |o| o.fs_entries.reverse());
    assert!(parity(&shuffled));
    // zsh differs, or timed out: parity is unchanged.
    let mut with_zsh = base.clone();
    with_zsh.observations.push(obs(Shell::Zsh, "different\n"));
    assert!(parity(&with_zsh));
    let mut zsh_late = base;
    let mut z = obs(Shell::Zsh, "a\n");
    z.timed_out = true;
    z.exit_code = Some(9);
    zsh_late.observations.push(z);
    assert!(parity(&zsh_late));
}

fn arb_observation(shell: Shell) -> impl Strategy<Value = ShellObservation> {
    (
        prop::collection::vec(any::<u8>(), 0..6),
        prop::option::of(0_i32..3),
        any::<bool>(),
        prop::collection::vec(("[a-c]{1,2}", 0_u8..3), 0..4),
    )
        .prop_map(
            move |(stdout, exit_code, timed_out, files)| ShellObservation {
                shell,
                shell_version: "1".to_string(),
                stdout,
                stderr: Vec::new(),
                exit_code,
                timed_out,
                truncated: false,
                fs_entries: files.iter().map(|(p, b)| entry(p, *b)).collect(),
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn prop_SPO_001_parity_is_equality_of_stdout_exit_and_files(
        a in arb_observation(Shell::Dash),
        b in arb_observation(Shell::BashPosix),
        c in arb_observation(Shell::BusyboxAsh),
    ) {
        let view = |o: &ShellObservation| {
            let mut fs = o.fs_entries.clone();
            fs.sort();
            (o.stdout.clone(), o.exit_code, fs)
        };
        let expected = !a.timed_out && !b.timed_out && !c.timed_out
            && view(&a) == view(&b) && view(&b) == view(&c);
        prop_assert_eq!(parity(&receipt_of(vec![a, b, c])), expected);
    }

    #[test]
    fn prop_SPO_002_hash_is_order_free_and_sensitive(
        a in arb_observation(Shell::Dash),
        b in arb_observation(Shell::BashPosix),
        c in arb_observation(Shell::BusyboxAsh),
        d in arb_observation(Shell::Zsh),
        rotate in 0_usize..4,
        flip in 0_usize..4,
        bit in 0_u8..8,
    ) {
        let r = receipt_of(vec![a, b, c, d]);
        let mut rotated = r.clone();
        rotated.observations.rotate_left(rotate);
        rotated.observations.iter_mut().for_each(|o| o.fs_entries.reverse());
        prop_assert_eq!(receipt_hash(&r), receipt_hash(&rotated));
        let mut other = r.clone();
        let obs = &mut other.observations[flip];
        match bit % 4 {
            0 => obs.stdout.push(1),
            1 => obs.stderr.push(1),
            2 => obs.shell_version.push('x'),
            _ => obs.timed_out = !obs.timed_out,
        }
        prop_assert_ne!(receipt_hash(&r), receipt_hash(&other));
    }
}

// ----------------------------------------------------------------- F-SPO-002

#[test]
fn test_SPO_002_receipt_hash_is_order_free_and_one_byte_changes_it() {
    let r = agreeing();
    let h = receipt_hash(&r);
    assert_eq!(h, receipt_hash(&r.clone()));
    // Every order of the observations.
    let o = &r.observations;
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let permuted = receipt_of(order.iter().map(|i| o[*i].clone()).collect());
        assert_eq!(receipt_hash(&permuted), h, "{order:?}");
    }
    // File order.
    let reversed = change(&r, Shell::Dash, |o| o.fs_entries.reverse());
    assert_eq!(receipt_hash(&reversed), h);
    // One changed byte in each canonical field.
    let mut variants = Vec::new();
    for shell in Shell::PARITY {
        variants.push(change(&r, shell, |o| o.stdout[0] ^= 1));
        variants.push(change(&r, shell, |o| o.stderr.push(b'e')));
        variants.push(change(&r, shell, |o| o.exit_code = Some(7)));
        variants.push(change(&r, shell, |o| o.timed_out = true));
        variants.push(change(&r, shell, |o| o.truncated = true));
        variants.push(change(&r, shell, |o| o.shell_version.push('0')));
        variants.push(change(&r, shell, |o| o.fs_entries[0].sha256[0] ^= 1));
        variants.push(change(&r, shell, |o| o.fs_entries[0].path = "z".into()));
        variants.push(change(&r, shell, |o| {
            o.fs_entries[0].kind = FsKind::Symlink
        }));
    }
    let mut renamed = r.clone();
    renamed.input_name.push('x');
    variants.push(renamed);
    let mut kind = r.clone();
    kind.input_kind = InputKind::Adversarial;
    variants.push(kind);
    for (i, v) in variants.iter().enumerate() {
        assert_ne!(receipt_hash(v), h, "variant {i}");
    }
    // Moving a byte from stdout to stderr is a different receipt.
    let a = change(&r, Shell::Dash, |o| {
        o.stdout = b"ab".to_vec();
        o.stderr = Vec::new();
    });
    let b = change(&r, Shell::Dash, |o| {
        o.stdout = b"a".to_vec();
        o.stderr = b"b".to_vec();
    });
    assert_ne!(receipt_hash(&a), receipt_hash(&b));
}

// ----------------------------------------------------------------- F-SPO-004

#[test]
fn test_SPO_004_suite_parity_needs_every_case_including_adversarial() {
    assert!(suite_parity(&suite(true)));
    // One adversarial case where busybox ash prints one different byte.
    assert!(!suite_parity(&suite(false)));
    // Every receipt agrees, but the leading-dash case is missing.
    let mut no_dash = suite(true);
    no_dash.retain(|r| r.input_name != "adv-leading-dash-filename");
    assert!(no_dash.iter().all(parity));
    assert!(!suite_parity(&no_dash));
    // Clean receipts only.
    let mut clean = suite(true);
    clean.retain(|r| r.input_kind == InputKind::Clean);
    assert!(!suite_parity(&clean));
    // Repeated, unknown, renamed, re-kinded, reordered and empty lists.
    let mut repeated = suite(true);
    repeated.push(repeated[0].clone());
    assert!(!suite_parity(&repeated));
    let mut replaced = suite(true);
    replaced[1] = replaced[0].clone();
    assert!(!suite_parity(&replaced));
    let mut unknown = suite(true);
    unknown[3].input_name = "adv-other".to_string();
    assert!(!suite_parity(&unknown));
    let mut kind = suite(true);
    kind[0].input_kind = InputKind::Adversarial;
    assert!(!suite_parity(&kind));
    let mut reordered = suite(true);
    reordered.swap(1, 2);
    assert!(!suite_parity(&reordered));
    assert!(!suite_parity(&[]));
}

// ----------------------------------------------------------------- F-SPO-005

#[test]
fn test_SPO_005_input_set_is_fixed_and_covers_every_named_class() {
    let cases = input_cases();
    assert_eq!(cases, input_cases());
    let mut names: Vec<&str> = cases.iter().map(|c| c.name.as_str()).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "unique names");
    assert!(cases.iter().any(|c| c.kind == InputKind::Clean));
    for class in Class::ALL {
        assert!(
            cases
                .iter()
                .any(|c| c.kind == InputKind::Adversarial && covers(c, class)),
            "{class:?}"
        );
    }
    // The clean case holds none of the hostile classes.
    for c in cases.iter().filter(|c| c.kind == InputKind::Clean) {
        assert!(Class::ALL.iter().all(|k| !covers(c, *k)), "{}", c.name);
    }
    // Every file name can be written as a plain name in a work directory.
    for c in &cases {
        for f in &c.files {
            assert!(!f.contains('/') && f != "input" && f != sb::VERSION_FILE);
        }
    }
}

#[test]
fn test_SPO_005_covers_reads_the_payload_and_the_file_names() {
    let case = |payload: &str, files: &[&str]| InputCase {
        name: "x".into(),
        kind: InputKind::Adversarial,
        payload: payload.into(),
        files: files.iter().map(|f| (*f).to_string()).collect(),
    };
    assert!(covers(&case("a b", &[]), Class::Space));
    assert!(covers(&case("a'b", &[]), Class::SingleQuote));
    assert!(covers(&case("a\"b", &[]), Class::DoubleQuote));
    assert!(covers(&case("a\nb", &[]), Class::Newline));
    assert!(covers(&case("$(x)", &[]), Class::CommandSubstitution));
    assert!(covers(&case("", &["-n"]), Class::LeadingDashFilename));
    assert!(!covers(&case("-n", &["n"]), Class::LeadingDashFilename));
    assert!(!covers(&case("plain", &[]), Class::Space));
}

// ------------------------------------------- the sandbox seam: fakes, F-SPO-006/007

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

type Answer = Box<dyn Fn(&Request) -> Result<Observation, SandboxError>>;

struct Recording {
    seen: RefCell<Vec<Request>>,
    answer: Answer,
}

impl Recording {
    fn new(answer: impl Fn(&Request) -> Result<Observation, SandboxError> + 'static) -> Self {
        Self {
            seen: RefCell::new(Vec::new()),
            answer: Box::new(answer),
        }
    }
}

impl sb::sealed::Sealed for Recording {}

impl Runner for Recording {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        self.seen.borrow_mut().push(request.clone());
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

fn canned(request: &Request) -> Result<Observation, SandboxError> {
    Ok(Observation {
        shell_version: version_of(shell_of(request)).to_string(),
        stdout: b"hi\n".to_vec(),
        stderr: Vec::new(),
        exit_code: Some(0),
        timed_out: false,
        truncated: false,
        fs_entries: Vec::new(),
    })
}

fn clean() -> InputCase {
    input_cases().remove(0)
}

#[test]
fn test_SPO_006_a_receipt_names_each_shell_version_and_refuses_an_empty_one() {
    let runner = Recording::new(canned);
    let r = run_oracle(&spec(), "echo hi", &clean(), &Found, &runner).unwrap();
    let versions: Vec<(Shell, &str)> = r
        .observations
        .iter()
        .map(|o| (o.shell, o.shell_version.as_str()))
        .collect();
    assert_eq!(
        versions,
        vec![
            (Shell::Dash, "0.5.12"),
            (Shell::BashPosix, "5.2.21"),
            (Shell::BusyboxAsh, "1.36.1")
        ]
    );
    // An empty version for one shell is an error, for each shell in turn.
    for empty in Shell::PARITY {
        let runner = Recording::new(move |req| {
            let mut o = canned(req)?;
            if shell_of(req) == empty {
                o.shell_version = String::new();
            }
            Ok(o)
        });
        let got = run_oracle(&spec(), "echo hi", &clean(), &Found, &runner);
        assert_eq!(
            got,
            Err(SandboxError::EmptyShellVersion(empty.name().to_string()))
        );
    }
    // A version of blanks is empty too.
    let runner = Recording::new(|req| {
        let mut o = canned(req)?;
        o.shell_version = " \n".to_string();
        Ok(o)
    });
    assert!(run_oracle(&spec(), "echo hi", &clean(), &Found, &runner).is_err());
    // 5.2.21 -> 5.2.22: the hash changes and parity does not.
    let moved = change(&r, Shell::BashPosix, |o| o.shell_version = "5.2.22".into());
    assert_ne!(receipt_hash(&moved), receipt_hash(&r));
    assert!(parity(&r) && parity(&moved));
}

#[test]
fn test_SPO_007_the_oracle_runs_shells_only_through_the_sandbox() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("selfplay-oracle-marker");
    let script = format!("touch {}", marker.display());
    let runner = Recording::new(canned);
    let r = run_oracle(&spec(), &script, &clean(), &Found, &runner).unwrap();
    // One request per observation, paired by shell, with the confined arguments.
    let seen = runner.seen.borrow();
    assert_eq!(seen.len(), r.observations.len());
    for o in &r.observations {
        let mine: Vec<&Request> = seen.iter().filter(|q| shell_of(q) == o.shell).collect();
        assert_eq!(mine.len(), 1, "{:?}", o.shell);
        let q = mine[0];
        assert_eq!(q.args, sb::command(&spec().sandbox_spec(o.shell)).unwrap());
        assert_eq!(q.stdin, script);
        assert_eq!(q.input, clean());
        assert_eq!(q.runtime, Runtime::Podman);
        assert_eq!(q.runtime_path, "/usr/bin/podman");
        assert!(!q.args.iter().any(|a| a.contains(&script)));
    }
    assert!(!marker.exists());
    drop(seen);

    // A runner that refuses everything: Err, no receipt, nothing run.
    let refusing = Recording::new(|_| Err(SandboxError::Refused("no".into())));
    let got = run_oracle(&spec(), &script, &clean(), &Found, &refusing);
    assert_eq!(got, Err(SandboxError::Refused("no".into())));
    assert!(!marker.exists());
    // A runner that refuses only busybox ash: Err, not a two-shell receipt.
    let partial = Recording::new(|req| {
        if shell_of(req) == Shell::BusyboxAsh {
            Err(SandboxError::RunnerFailed("ash".into()))
        } else {
            canned(req)
        }
    });
    let got = run_oracle(&spec(), &script, &clean(), &Found, &partial);
    assert_eq!(got, Err(SandboxError::RunnerFailed("ash".into())));
    // No runtime: Err(NoRuntime) and no request at all.
    let idle = Recording::new(canned);
    assert_eq!(
        run_oracle(&spec(), &script, &clean(), &Nothing, &idle),
        Err(SandboxError::NoRuntime)
    );
    assert!(idle.seen.borrow().is_empty());
    // A spec the sandbox refuses starts nothing.
    let mut bad = spec();
    bad.timeout_secs = 0;
    let none = Recording::new(canned);
    assert_eq!(
        run_oracle(&bad, &script, &clean(), &Found, &none),
        Err(SandboxError::InvalidTimeout(0))
    );
    assert!(none.seen.borrow().is_empty());
}

#[test]
fn test_SPO_007_zsh_is_run_only_when_asked_and_is_not_part_of_parity() {
    let mut with_zsh = spec();
    with_zsh.include_zsh = true;
    let runner = Recording::new(|req| {
        let mut o = canned(req)?;
        if shell_of(req) == Shell::Zsh {
            o.stdout = b"zsh differs\n".to_vec();
        }
        Ok(o)
    });
    let r = run_oracle(&with_zsh, "echo hi", &clean(), &Found, &runner).unwrap();
    assert_eq!(r.observations.len(), 4);
    assert_eq!(runner.seen.borrow().len(), 4);
    assert!(parity(&r));
    assert_eq!(with_zsh.shells().len(), 4);
    assert_eq!(spec().shells(), Shell::PARITY.to_vec());
}

#[test]
fn test_SPO_007_run_suite_runs_every_input_case_in_order() {
    let runner = Recording::new(canned);
    let receipts = run_suite(&spec(), "echo hi", &Found, &runner).unwrap();
    assert_eq!(receipts.len(), input_cases().len());
    assert!(suite_parity(&receipts));
    assert_eq!(runner.seen.borrow().len(), 3 * input_cases().len());
    let names: Vec<&str> = receipts.iter().map(|r| r.input_name.as_str()).collect();
    let expected: Vec<String> = input_cases().into_iter().map(|c| c.name).collect();
    assert_eq!(
        names,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
    // A refusal on any case is the error of the suite.
    let failing = Recording::new(|req| {
        if req.input.name == "adv-newline" {
            Err(SandboxError::RunnerFailed("x".into()))
        } else {
            canned(req)
        }
    });
    assert!(run_suite(&spec(), "echo hi", &Found, &failing).is_err());
}

#[test]
fn test_SPO_008_the_oracle_module_starts_no_process() {
    let source = include_str!("selfplay_oracle.rs");
    assert!(!source.contains(&["Command", "::new"].concat()));
    assert!(!source.contains(&["std::", "process"].concat()));
    assert!(!source.contains(&["std::", "fs"].concat()));
}

// ----------------------------------------------------- real container (not run in CI)

#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPO_003_real_container_tells_a_bashism_from_posix() {
    let image = std::env::var("SELFPLAY_IMAGE").expect("SELFPLAY_IMAGE=<name>@sha256:<digest>");
    let dir = tempfile::tempdir().unwrap();
    let mut s = spec();
    s.image = image;
    s.work_dir = dir.path().join("w1").to_str().unwrap().to_string();
    let go = |script: &str| {
        run_oracle(
            &s,
            script,
            &clean(),
            &sb::SystemLookup,
            &sb::ProductionRunner,
        )
        .unwrap()
    };
    let bashism = go("echo ${BASH_VERSION:-none}");
    assert!(!parity(&bashism));
    let said = |shell| String::from_utf8_lossy(&only(&bashism, shell).unwrap().stdout).into_owned();
    assert_eq!(said(Shell::Dash), "none\n");
    assert_eq!(said(Shell::BusyboxAsh), "none\n");
    assert_ne!(said(Shell::BashPosix), "none\n");
    assert!(parity(&go("printf 'a\\n'")));
}

// F-SPO-009, the part that needs the real image: the script of review R2's finding, which
// rewrites the version file in every shell but bash --posix, is not parity, while a script that
// leaves the file alone is, although the shells' version strings differ.
#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPO_010_real_container_a_rewritten_version_file_fails_parity() {
    let image = std::env::var("SELFPLAY_IMAGE").expect("SELFPLAY_IMAGE=<name>@sha256:<digest>");
    let dir = tempfile::tempdir().unwrap();
    let mut s = spec();
    s.image = image;
    s.work_dir = dir.path().join("w1").to_str().unwrap().to_string();
    let go = |script: &str| {
        run_oracle(
            &s,
            script,
            &clean(),
            &sb::SystemLookup,
            &sb::ProductionRunner,
        )
        .unwrap()
    };
    let planted = go("[ -n \"$BASH_VERSION\" ] || printf x > /work/.selfplay-version");
    assert!(!parity(&planted));
    let untouched = go("true");
    assert!(parity(&untouched));
    let versions: std::collections::BTreeSet<&str> = untouched
        .observations
        .iter()
        .map(|o| o.shell_version.as_str())
        .collect();
    assert!(
        versions.len() > 1,
        "the shells report their own: {versions:?}"
    );
}

// F-SPO-003, the part that needs no container: the verdict on the observations a real run
// yields for a bashism (dash and busybox ash print `none`, bash --posix prints its version).
#[test]
fn test_SPO_003_recorded_bashism_run_is_not_parity_and_a_posix_run_is() {
    let bashism = Recording::new(|req| {
        let mut o = canned(req)?;
        o.stdout = if shell_of(req) == Shell::BashPosix {
            b"5.2.21\n".to_vec()
        } else {
            b"none\n".to_vec()
        };
        Ok(o)
    });
    let r = run_oracle(
        &spec(),
        "echo ${BASH_VERSION:-none}",
        &clean(),
        &Found,
        &bashism,
    )
    .unwrap();
    assert!(!parity(&r));
    let posix = Recording::new(|req| {
        let mut o = canned(req)?;
        o.stdout = b"a\n".to_vec();
        Ok(o)
    });
    let r = run_oracle(&spec(), "printf 'a\\n'", &clean(), &Found, &posix).unwrap();
    assert!(parity(&r));
}

// F-SPO-008: two runs whose captured prefixes are equal may differ after the cut, so a cut
// observation is not evidence of parity.
#[test]
fn test_SPO_009_a_truncated_observation_is_not_parity() {
    let base = agreeing();
    assert!(parity(&base));
    for shell in Shell::PARITY {
        assert!(
            !parity(&change(&base, shell, |o| o.truncated = true)),
            "one truncated {shell:?}"
        );
    }
    // All three cut, with equal captured prefixes: still not parity.
    let mut all = base.clone();
    all.observations.iter_mut().for_each(|o| o.truncated = true);
    assert!(!parity(&all));
    // zsh is never read, truncated or not.
    let mut with_zsh = base.clone();
    let mut z = obs(Shell::Zsh, "a\n");
    z.truncated = true;
    with_zsh.observations.push(z);
    assert!(parity(&with_zsh));
    // A suite with one truncated observation is not suite parity.
    let mut cut_suite = suite(true);
    assert!(suite_parity(&cut_suite));
    cut_suite[3].observations[1].truncated = true;
    assert!(!suite_parity(&cut_suite));
}

// F-SPO-010 (#1309): run_oracle_twice collects first and second run receipts per shell via
// sandbox::run_twice.
#[test]
fn test_SPO_011_run_oracle_twice_collects_both_runs_per_shell() {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let diverging = Recording::new(move |req| {
        let mut o = canned(req)?;
        let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        o.fs_entries.push(FsEntry {
            path: "log".to_string(),
            kind: crate::selfplay_sandbox::FsKind::File,
            sha256: [u8::try_from(n % 2).unwrap(); 32],
        });
        Ok(o)
    });
    let (r1, r2) =
        run_oracle_twice(&spec(), "echo x >> log", &clean(), &Found, &diverging).unwrap();
    assert_eq!(r1.observations.len(), 3);
    assert_eq!(r2.observations.len(), 3);
    assert!(r1.observations.iter().all(|o| !o.shell_version.is_empty()));
    assert!(r2.observations.iter().all(|o| !o.shell_version.is_empty()));
    assert_ne!(
        r1.observations[0].fs_entries, r2.observations[0].fs_entries,
        "non-idempotent second run must differ from first"
    );

    let idempotent = Recording::new(canned);
    let (i1, i2) = run_oracle_twice(&spec(), "mkdir -p d", &clean(), &Found, &idempotent).unwrap();
    assert_eq!(i1.observations.len(), 3);
    assert_eq!(i2.observations.len(), 3);
    assert_eq!(i1.observations[0].fs_entries, i2.observations[0].fs_entries);
}
