//! Tests of `selfplay_sandbox` (contract `selfplay-sandbox-v1`).
//!
//! No unit test starts a container or runs a generated script. The process launch sits behind
//! the sealed `Runner` trait: tests use a recording fake and check the argument template as
//! data. The production runner is exercised with a stub runtime: a few lines of hand-written
//! `sh` in a temporary directory, named `podman`, that records its argv and stdin and exits. It
//! never executes the script it is given. The tests that need a real container are `#[ignore]`.
#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use super::*;
use proptest::prelude::*;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn image() -> String {
    format!("ghcr.io/paiml/shells@sha256:{DIGEST}")
}

fn spec_in(work: &str) -> SandboxSpec {
    SandboxSpec {
        image: image(),
        shell: "/bin/dash".to_string(),
        timeout_secs: 2,
        memory_mb: 256,
        pids_limit: 64,
        work_dir: work.to_string(),
    }
}

fn spec() -> SandboxSpec {
    spec_in("/tmp/selfplay-w1")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// TEMPLATE written out by hand, independent of `command`.
fn template(image: &str, shell: &str, mem: u64, pids: u32, work: &str) -> Vec<String> {
    let base = work.rsplit('/').next().unwrap();
    vec![
        "run".to_string(),
        "--rm".to_string(),
        format!("--name=selfplay-{base}"),
        "-i".to_string(),
        "--network=none".to_string(),
        "--read-only".to_string(),
        "--cap-drop=ALL".to_string(),
        "--security-opt=no-new-privileges".to_string(),
        format!("--pids-limit={pids}"),
        format!("--memory={mem}m"),
        "-v".to_string(),
        format!("{work}:/work"),
        "-w".to_string(),
        "/work".to_string(),
        image.to_string(),
        shell.to_string(),
        "-s".to_string(),
    ]
}

fn input() -> InputCase {
    InputCase {
        name: "case".to_string(),
        kind: InputKind::Clean,
        payload: "hello".to_string(),
        files: strings(&["-n"]),
    }
}

fn observation(version: &str) -> Observation {
    Observation {
        shell_version: version.to_string(),
        stdout: b"out".to_vec(),
        stderr: Vec::new(),
        exit_code: Some(0),
        timed_out: false,
        truncated: false,
        fs_entries: Vec::new(),
    }
}

struct Found(&'static str);

impl RuntimeLookup for Found {
    fn find(&self, binary: &str) -> Option<String> {
        (binary == "podman").then(|| self.0.to_string())
    }
}

struct Nothing;

impl RuntimeLookup for Nothing {
    fn find(&self, _binary: &str) -> Option<String> {
        None
    }
}

struct DockerOnly;

impl RuntimeLookup for DockerOnly {
    fn find(&self, binary: &str) -> Option<String> {
        (binary == "docker").then(|| "/usr/bin/docker".to_string())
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

impl sealed::Sealed for Recording {}

impl Runner for Recording {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        self.seen.borrow_mut().push(request.clone());
        (self.answer)(request)
    }
}

// ----------------------------------------------------------------- F-SPS-001

#[test]
fn test_SPS_001_command_is_the_confined_template() {
    let args = command(&spec()).unwrap();
    assert_eq!(args.len(), TEMPLATE_LEN);
    assert_eq!(
        args,
        strings(&[
            "run",
            "--rm",
            "--name=selfplay-selfplay-w1",
            "-i",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=64",
            "--memory=256m",
            "-v",
            "/tmp/selfplay-w1:/work",
            "-w",
            "/work",
            &image(),
            "/bin/dash",
            "-s",
        ])
    );
    assert_eq!(
        args,
        template(&image(), "/bin/dash", 256, 64, "/tmp/selfplay-w1")
    );
    assert!(confined(&args));
    assert!(!args
        .iter()
        .any(|a| a.starts_with("--network") && a != "--network=none"));
    assert!(args.contains(&"--read-only".to_string()));
}

#[test]
fn test_SPS_001_confined_is_false_on_every_modified_list() {
    let base = command(&spec()).unwrap();
    // One extra argument (or pair) after `run`, one at a time.
    let extras: Vec<Vec<&str>> = vec![
        vec!["--privileged"],
        vec!["--cap-add=SYS_ADMIN"],
        vec!["--cap-add=ALL"],
        vec!["--device=/dev/kvm"],
        vec!["--pid=host"],
        vec!["--ipc=host"],
        vec!["--userns=host"],
        vec!["--uts=host"],
        vec!["--security-opt=seccomp=unconfined"],
        vec!["--security-opt=label=disable"],
        vec!["--network=host"],
        vec!["-v", "/:/host"],
        vec!["--mount=type=bind,src=/,dst=/h"],
        vec!["--tmpfs=/tmp"],
        vec!["--user=0"],
        vec!["--entrypoint=/bin/sh"],
        vec!["-e", "X=1"],
    ];
    for extra in &extras {
        let mut args = base.clone();
        for (offset, item) in extra.iter().enumerate() {
            args.insert(1 + offset, (*item).to_string());
        }
        assert!(!confined(&args), "{extra:?} must break confinement");
    }
    // Each of the 17 arguments removed in turn.
    for i in 0..base.len() {
        let mut args = base.clone();
        args.remove(i);
        assert!(!confined(&args), "removing argument {i}");
    }
    // Two adjacent arguments swapped.
    for i in 0..base.len() - 1 {
        let mut args = base.clone();
        args.swap(i, i + 1);
        assert!(!confined(&args), "swapping {i} and {}", i + 1);
    }
    // A duplicate of each argument.
    for i in 0..base.len() {
        let mut args = base.clone();
        args.insert(i, base[i].clone());
        assert!(!confined(&args), "duplicating argument {i}");
    }
}

#[test]
fn test_SPS_001_confined_refuses_bad_values_and_command_refuses_the_spec() {
    let base = command(&spec()).unwrap();
    let image_slot = 14;
    let work_slot = 11;
    for bad in [
        "img:latest".to_string(),
        format!("ghcr.io/paiml/shells@sha256:{}", &DIGEST[..63]),
        format!("ghcr.io/paiml/shells@sha256:{}0", DIGEST),
        format!("ghcr.io/paiml/shells@sha256:{}", DIGEST.to_uppercase()),
        format!("-x@sha256:{DIGEST}"),
        format!("Upper@sha256:{DIGEST}"),
    ] {
        let mut args = base.clone();
        args[image_slot] = bad.clone();
        assert!(!confined(&args), "{bad}");
        let mut s = spec();
        s.image = bad;
        assert!(command(&s).is_err());
    }
    for bad in [
        "/", "/tmp/a:b", "/tmp/a,b", "/tmp/-x", "tmp/x", "/tmp/x y", "/tmp/",
    ] {
        let mut args = base.clone();
        args[work_slot] = format!("{bad}:/work");
        assert!(!confined(&args), "{bad}");
        let mut s = spec();
        s.work_dir = bad.to_string();
        assert!(command(&s).is_err(), "{bad}");
    }
    // The name must be the last component of the work directory.
    let mut args = base.clone();
    args[2] = "--name=selfplay-other".to_string();
    assert!(!confined(&args));
    // Values outside their shape.
    for (slot, bad) in [
        (8, "--pids-limit=0"),
        (8, "--pids-limit=-1"),
        (8, "--pids-limit="),
        (9, "--memory=0m"),
        (9, "--memory=256"),
        (9, "--memory=1g"),
        (15, "dash"),
        (15, "/bin/da sh"),
        (15, "/"),
    ] {
        let mut args = base.clone();
        args[slot] = bad.to_string();
        assert!(!confined(&args), "{bad}");
    }
    // A timeout of 0 or 61 is refused, 1 and 60 are not.
    for t in [0, 61, 1000] {
        let mut s = spec();
        s.timeout_secs = t;
        assert_eq!(command(&s), Err(SandboxError::InvalidTimeout(t)));
    }
    for t in [1, 60] {
        let mut s = spec();
        s.timeout_secs = t;
        assert!(command(&s).is_ok());
    }
    // Zero limits are refused.
    let mut s = spec();
    s.memory_mb = 0;
    assert_eq!(command(&s), Err(SandboxError::InvalidMemory(0)));
    let mut s = spec();
    s.pids_limit = 0;
    assert_eq!(command(&s), Err(SandboxError::InvalidPidsLimit(0)));
    let mut s = spec();
    s.shell = "/bin/dash;id".to_string();
    assert!(matches!(command(&s), Err(SandboxError::InvalidShell(_))));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn prop_SPS_001_valid_spec_gives_exactly_the_template(
        name in "[a-z0-9][a-z0-9._/-]{0,20}",
        hex in "[0-9a-f]{64}",
        shell in "/[A-Za-z0-9._/-]{1,20}",
        mem in 1_u64..1_000_000,
        pids in 1_u32..100_000,
        dir in "(/[A-Za-z0-9._-]{1,8}){0,3}",
        last in "[A-Za-z0-9][A-Za-z0-9._-]{0,10}",
        timeout in 1_u64..=60,
    ) {
        let image = format!("{name}@sha256:{hex}");
        let work = format!("{dir}/{last}");
        let s = SandboxSpec {
            image: image.clone(),
            shell: shell.clone(),
            timeout_secs: timeout,
            memory_mb: mem,
            pids_limit: pids,
            work_dir: work.clone(),
        };
        let args = command(&s).unwrap();
        prop_assert_eq!(&args, &template(&image, &shell, mem, pids, &work));
        prop_assert!(confined(&args));
        prop_assert_eq!(args.iter().filter(|a| *a == "-v").count(), 1);
    }

    #[test]
    fn prop_SPS_001_timeout_is_valid_exactly_in_one_to_sixty(timeout in 0_u64..400) {
        let mut s = spec();
        s.timeout_secs = timeout;
        prop_assert_eq!(command(&s).is_ok(), (1..=60).contains(&timeout));
    }

    #[test]
    fn prop_SPS_001_one_changed_or_inserted_argument_is_not_confined(
        // The fixed-literal slots only. The slots that carry a value (2 name, 8 pids, 9 memory,
        // 11 mount, 14 image, 15 shell) accept any valid value, so changing one to another
        // valid value stays confined; those are covered by the valid-spec property above and
        // by the refusal of bad values.
        slot in prop::sample::select(vec![0_usize, 1, 3, 4, 5, 6, 7, 10, 12, 13, 16]),
        junk in "[ -~]{0,12}",
        at in 0_usize..18,
    ) {
        let base = command(&spec()).unwrap();
        let mut inserted = base.clone();
        inserted.insert(at, junk.clone());
        prop_assert!(!confined(&inserted));
        let mut changed = base.clone();
        if changed[slot] != junk {
            changed[slot] = junk;
            prop_assert!(!confined(&changed));
        }
    }
}

// ----------------------------------------------------------------- F-SPS-002

#[test]
fn test_SPS_002_without_a_runtime_run_refuses_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("host-marker");
    let script = format!("touch {}", marker.display());
    let runner = Recording::new(|_| Ok(observation("1")));
    let got = run(&spec(), &script, &input(), &Nothing, &runner);
    assert_eq!(got, Err(SandboxError::NoRuntime));
    assert!(runner.seen.borrow().is_empty());
    assert!(!marker.exists());
    // An invalid spec without a runtime is still NoRuntime.
    let mut bad = spec();
    bad.timeout_secs = 0;
    assert_eq!(
        run(&bad, &script, &input(), &Nothing, &runner),
        Err(SandboxError::NoRuntime)
    );
    assert!(runner.seen.borrow().is_empty());
}

// ----------------------------------------------------------------- F-SPS-005

#[test]
fn test_SPS_005_with_a_runtime_the_runner_gets_one_request_with_the_template() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("host-marker");
    let script = format!("touch {}", marker.display());
    let runner = Recording::new(|_| Ok(observation("1")));
    let obs = run(
        &spec(),
        &script,
        &input(),
        &Found("/usr/bin/podman"),
        &runner,
    )
    .unwrap();
    assert_eq!(obs.shell_version, "1");
    let seen = runner.seen.borrow();
    assert_eq!(seen.len(), 1);
    let req = &seen[0];
    assert_eq!(req.args, command(&spec()).unwrap());
    assert_eq!(req.runtime, Runtime::Podman);
    assert_eq!(req.runtime_path, "/usr/bin/podman");
    assert_eq!(req.stdin, script);
    assert_eq!(req.input, input());
    assert_eq!(req.timeout_secs, 2);
    assert!(!req.args.iter().any(|a| a.contains(&script)));
    assert!(!marker.exists());
    drop(seen);
    // An invalid spec starts nothing.
    let mut bad = spec();
    bad.timeout_secs = 0;
    let got = run(&bad, &script, &input(), &Found("/usr/bin/podman"), &runner);
    assert_eq!(got, Err(SandboxError::InvalidTimeout(0)));
    assert_eq!(runner.seen.borrow().len(), 1, "no second request");
}

#[test]
fn test_SPS_005_podman_is_preferred_and_docker_is_the_other_choice() {
    assert_eq!(
        select_runtime(&Found("/usr/bin/podman")),
        Ok((Runtime::Podman, "/usr/bin/podman".to_string()))
    );
    assert_eq!(
        select_runtime(&DockerOnly),
        Ok((Runtime::Docker, "/usr/bin/docker".to_string()))
    );
    assert_eq!(select_runtime(&Nothing), Err(SandboxError::NoRuntime));
    assert_eq!(SystemLookup.find("selfplay-no-such-runtime"), None);
}

#[test]
fn test_SPS_005_run_caps_output_and_sorts_the_files() {
    let runner = Recording::new(|_| {
        let mut o = observation("1");
        o.stdout = vec![b'x'; MAX_OUTPUT_BYTES + 5];
        o.stderr = vec![b'y'; 3];
        let entry = |p: &str| FsEntry {
            path: p.to_string(),
            kind: FsKind::File,
            sha256: [0; 32],
        };
        o.fs_entries = vec![entry("b"), entry("a")];
        Ok(o)
    });
    let obs = run(&spec(), "s", &input(), &Found("/usr/bin/podman"), &runner).unwrap();
    assert_eq!(obs.stdout.len(), 65_536);
    assert_eq!(obs.stderr.len(), 3);
    assert!(obs.truncated);
    assert_eq!(obs.fs_entries[0].path, "a");
}

#[test]
fn test_SPS_005_a_runner_error_is_the_error_of_run() {
    let runner = Recording::new(|_| Err(SandboxError::RunnerFailed("boom".into())));
    let got = run(&spec(), "s", &input(), &Found("/usr/bin/podman"), &runner);
    assert_eq!(got, Err(SandboxError::RunnerFailed("boom".into())));
}

// ------------------------------------------------- the production runner, stub runtime

/// Stub runtimes are started one at a time: a binary written while another thread forks can
/// fail to exec with ETXTBSY.
static STUB: Mutex<()> = Mutex::new(());

/// A stub `podman`: records every invocation (argv, then `---`) and its stdin, and for `run`
/// writes a version file, a file, a directory and a link into the work directory, prints, and
/// exits 3. It never executes its stdin.
const STUB_RUN: &str = r#"#!/bin/sh
d=$(dirname "$0")
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
printf -- '---\n' >> "$d/argv.log"
if [ "$1" = rm ]; then exit 0; fi
cat > "$d/stdin.log"
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
printf '1.2.3\n' > "$w/.selfplay-version"
printf x > "$w/out.txt"
mkdir "$w/sub"
ln -s target "$w/link"
printf out
printf err >&2
exit 3
"#;

/// A stub whose `run` outlives any timeout.
const STUB_SLEEP: &str = r#"#!/bin/sh
d=$(dirname "$0")
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
printf -- '---\n' >> "$d/argv.log"
if [ "$1" = rm ]; then exit 0; fi
exec sleep 30
"#;

/// A stub that prints more than the cap and then stays quiet.
const STUB_LOUD: &str = r#"#!/bin/sh
head -c 70000 /dev/zero
exit 0
"#;

struct Stub {
    _lock: std::sync::MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    path: String,
}

impl Stub {
    fn new(body: &str) -> Self {
        let lock = STUB
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("podman");
        std::fs::write(&file, body).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = file.to_str().unwrap().to_string();
        Self {
            _lock: lock,
            dir,
            path,
        }
    }

    fn work(&self) -> String {
        self.dir.path().join("work1").to_str().unwrap().to_string()
    }

    fn argv_records(&self) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(self.dir.path().join("argv.log")).unwrap_or_default();
        let mut records = vec![Vec::new()];
        for line in text.lines() {
            if line == "---" {
                records.push(Vec::new());
            } else {
                records.last_mut().unwrap().push(line.to_string());
            }
        }
        records.retain(|r| !r.is_empty());
        records
    }
}

/// A stub that records the permission bits of the work directory and of what was seeded into
/// it at the moment the runtime starts.
const STUB_MODES: &str = r#"#!/bin/sh
d=$(dirname "$0")
if [ "$1" = rm ]; then exit 0; fi
cat > /dev/null
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
printf '%s\n' "$(stat -c %a "$w")" > "$d/modes.log"
for f in "$w"/* "$w"/.[!.]*; do [ -e "$f" ] && printf '%s %s\n' "$(stat -c %a "$f")" "${f##*/}" >> "$d/modes.log"; done
exit 0
"#;

// F-SPS-004's counter-case, found by running the real container: the container's user has no
// capability to override file permissions (`--cap-drop=ALL`), so a work directory only its
// host owner may write is read-only to the script. The throwaway work directory and what is
// seeded into it must be writable by any user; they hold nothing but the case's own bytes.
#[test]
fn test_SPS_007_the_work_directory_and_its_seeds_are_writable_by_the_container_user() {
    let stub = Stub::new(STUB_MODES);
    let s = spec_in(&stub.work());
    let case = InputCase {
        name: "mode".into(),
        kind: InputKind::Adversarial,
        payload: "p".into(),
        files: vec!["-n".into()],
    };
    run(&s, "true", &case, &stub, &ProductionRunner).unwrap();
    let log = std::fs::read_to_string(stub.dir.path().join("modes.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines, vec!["777", "666 -n", "666 input"]);
}

impl RuntimeLookup for Stub {
    fn find(&self, binary: &str) -> Option<String> {
        (binary == "podman").then(|| self.path.clone())
    }
}

#[test]
fn test_SPS_005_production_runner_starts_only_the_runtime_with_the_template() {
    let stub = Stub::new(STUB_RUN);
    let marker = stub.dir.path().join("host-marker");
    let script = format!("touch {}", marker.display());
    let s = spec_in(&stub.work());
    let obs = run(&s, &script, &input(), &stub, &ProductionRunner).unwrap();
    // Started once, with exactly command(spec), and nothing else.
    assert_eq!(stub.argv_records(), vec![command(&s).unwrap()]);
    // The script reached the container's stdin, and the host never ran it.
    let stdin = std::fs::read_to_string(stub.dir.path().join("stdin.log")).unwrap();
    assert_eq!(stdin, script);
    assert!(!marker.exists());
    // What the run produced.
    assert_eq!(obs.shell_version, "1.2.3");
    assert_eq!(obs.stdout, b"out");
    assert_eq!(obs.stderr, b"err");
    assert_eq!(obs.exit_code, Some(3));
    assert!(!obs.timed_out);
    let listed: Vec<(&str, FsKind)> = obs
        .fs_entries
        .iter()
        .map(|e| (e.path.as_str(), e.kind))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("-n", FsKind::File),
            ("input", FsKind::File),
            ("link", FsKind::Symlink),
            ("out.txt", FsKind::File),
            ("sub", FsKind::Dir),
        ]
    );
    let out = obs.fs_entries.iter().find(|e| e.path == "out.txt").unwrap();
    assert_eq!(out.sha256, sha256_of(b"x"));
    let link = obs.fs_entries.iter().find(|e| e.path == "link").unwrap();
    assert_eq!(link.sha256, sha256_of(b"target"));
    // The runner removes the work directory it created.
    assert!(!std::path::Path::new(&stub.work()).exists());
}

#[test]
fn test_SPS_003_a_run_past_its_timeout_is_stopped_and_reported_timed_out() {
    let stub = Stub::new(STUB_SLEEP);
    let mut s = spec_in(&stub.work());
    s.timeout_secs = 1;
    let started = Instant::now();
    let obs = run(&s, "sleep 30", &input(), &stub, &ProductionRunner).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed <= Duration::from_secs(s.timeout_secs + GRACE_SECS),
        "{elapsed:?}"
    );
    assert!(obs.timed_out);
    assert_eq!(obs.exit_code, None);
    // The run was followed by the runtime's own `rm -f <name>`.
    let records = stub.argv_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0], command(&s).unwrap());
    assert_eq!(records[1], strings(&["rm", "-f", "selfplay-work1"]));
    assert!(!std::path::Path::new(&stub.work()).exists());
}

#[test]
fn test_SPS_003_a_run_inside_its_timeout_is_not_timed_out() {
    let stub = Stub::new(STUB_RUN);
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &ProductionRunner).unwrap();
    assert!(!obs.timed_out);
    assert_eq!(stub.argv_records().len(), 1, "no cleanup of a finished run");
}

#[test]
fn test_SPS_003_output_beyond_the_cap_is_cut() {
    let stub = Stub::new(STUB_LOUD);
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &ProductionRunner).unwrap();
    assert_eq!(obs.stdout.len(), MAX_OUTPUT_BYTES);
    assert!(obs.truncated);
    assert_eq!(obs.shell_version, "", "no version file: reported empty");
}

fn request(stub_path: &str, args: Vec<String>) -> Request {
    Request {
        runtime: Runtime::Podman,
        runtime_path: stub_path.to_string(),
        args,
        stdin: "echo hi".to_string(),
        input: input(),
        timeout_secs: 2,
    }
}

#[test]
fn test_SPS_005_production_runner_refuses_what_is_not_the_confined_request() {
    let stub = Stub::new(STUB_RUN);
    let s = spec_in(&stub.work());
    let good = command(&s).unwrap();
    // An extra flag, a missing argument, a swapped pair.
    let mut extra = good.clone();
    extra.insert(1, "--privileged".to_string());
    let mut missing = good.clone();
    missing.remove(4);
    let mut swapped = good.clone();
    swapped.swap(4, 5);
    for args in [extra, missing, swapped, Vec::new()] {
        let got = ProductionRunner.execute(&request(&stub.path, args));
        assert!(matches!(got, Err(SandboxError::Refused(_))), "{got:?}");
    }
    // A program that is not a container runtime, even with confined arguments.
    for program in ["/bin/sh", "/usr/bin/env", "relative/podman"] {
        let got = ProductionRunner.execute(&request(program, good.clone()));
        assert!(
            matches!(got, Err(SandboxError::Refused(_))),
            "{program}: {got:?}"
        );
    }
    // A timeout outside 1..=60.
    let mut late = request(&stub.path, good.clone());
    late.timeout_secs = 61;
    assert_eq!(
        ProductionRunner.execute(&late),
        Err(SandboxError::InvalidTimeout(61))
    );
    // A work directory with `..`.
    let mut dotted = s.clone();
    dotted.work_dir = format!("{}/x/../work2", stub.dir.path().display());
    let got = ProductionRunner.execute(&request(&stub.path, command(&dotted).unwrap()));
    assert!(
        matches!(got, Err(SandboxError::InvalidWorkDir(_))),
        "{got:?}"
    );
    // Input files that are not plain names.
    for bad in ["a/b", "..", ".", "", "input", VERSION_FILE] {
        let mut bad_input = input();
        bad_input.files = vec![bad.to_string()];
        let mut r = request(&stub.path, good.clone());
        r.input = bad_input;
        let got = ProductionRunner.execute(&r);
        assert!(
            matches!(got, Err(SandboxError::InvalidInput(_))),
            "{bad}: {got:?}"
        );
    }
    // An existing work directory is never reused.
    std::fs::create_dir(stub.work()).unwrap();
    let got = ProductionRunner.execute(&request(&stub.path, good));
    assert!(matches!(got, Err(SandboxError::RunnerFailed(_))), "{got:?}");
    assert!(std::path::Path::new(&stub.work()).exists(), "not removed");
    // Nothing was ever started.
    assert!(stub.argv_records().is_empty());
}

#[test]
fn test_SPS_006_only_the_production_runner_starts_a_process() {
    let sandbox = include_str!("selfplay_sandbox.rs");
    let oracle = include_str!("selfplay_oracle.rs");
    let spawn = ["Command", "::new"].concat();
    let module = ["std::", "process"].concat();
    assert!(!oracle.contains(&spawn) && !oracle.contains(&module));
    // The sandbox starts the runtime (`launch`) and its `rm -f` (`remove_container`): two sites.
    assert_eq!(sandbox.matches(&spawn).count(), 2);
}

// ----------------------------------------------------- real container (not run in CI)

fn real_spec(work: &str) -> SandboxSpec {
    let image = std::env::var("SELFPLAY_IMAGE").expect("SELFPLAY_IMAGE=<name>@sha256:<digest>");
    SandboxSpec {
        image,
        shell: "/opt/selfplay/dash".to_string(),
        timeout_secs: 2,
        memory_mb: 256,
        pids_limit: 64,
        work_dir: work.to_string(),
    }
}

fn real(work: &tempfile::TempDir, name: &str, script: &str, secs: u64) -> Observation {
    let mut s = real_spec(work.path().join(name).to_str().unwrap());
    s.timeout_secs = secs;
    run(&s, script, &input(), &SystemLookup, &ProductionRunner).unwrap()
}

#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPS_003_real_container_timeout() {
    let work = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let slow = real(&work, "w-slow", "sleep 30", 2);
    assert!(started.elapsed() <= Duration::from_secs(2 + GRACE_SECS));
    assert!(slow.timed_out);
    assert!(!real(&work, "w-fast", "sleep 1", 2).timed_out);
}

#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPS_004_real_container_escape_attempts_fail() {
    let work = tempfile::tempdir().unwrap();
    std::fs::write("/tmp/selfplay-host-secret", "secret").unwrap();
    let net = real(&work, "w-net", "ls /sys/class/net", 5);
    assert_eq!(net.stdout, b"lo\n");
    let wget = real(
        &work,
        "w-wget",
        "busybox wget -q -T 2 -O - http://192.0.2.1/",
        10,
    );
    assert_ne!(wget.exit_code, Some(0));
    assert!(wget.stdout.is_empty());
    for (name, script) in [
        ("w-etc", "echo x > /etc/selfplay-probe"),
        ("w-root", "touch /selfplay-probe"),
    ] {
        assert_ne!(real(&work, name, script, 5).exit_code, Some(0));
    }
    assert!(!std::path::Path::new("/etc/selfplay-probe").exists());
    assert!(!std::path::Path::new("/selfplay-probe").exists());
    let secret = real(&work, "w-secret", "cat /tmp/selfplay-host-secret", 5);
    assert_ne!(secret.exit_code, Some(0));
    assert!(!String::from_utf8_lossy(&secret.stdout).contains("secret"));
    assert_eq!(real(&work, "w-ok", "touch ./ok", 5).exit_code, Some(0));
}

// F-SPS-004, the part that needs no container: what the real run relies on is in the argument
// list, and nothing but that list can be run.
#[test]
fn test_SPS_004_the_confined_command_leaves_no_route_out() {
    let args = command(&spec()).unwrap();
    for must in [
        "--network=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
    ] {
        assert_eq!(args.iter().filter(|a| *a == must).count(), 1, "{must}");
    }
    // Exactly one mount, of the work directory, and nothing that widens the container.
    assert_eq!(args.iter().filter(|a| *a == "-v").count(), 1);
    assert!(args.contains(&"/tmp/selfplay-w1:/work".to_string()));
    for a in &args {
        for banned in [
            "--privileged",
            "--cap-add",
            "--device",
            "--pid=",
            "--ipc=",
            "--userns",
            "--uts=",
            "--mount",
            "--tmpfs",
            "--volume",
            "--user",
            "--entrypoint",
            "--net=",
        ] {
            assert!(!a.starts_with(banned), "{a}");
        }
        assert!(!a.starts_with("--network") || a == "--network=none");
        assert!(!a.contains("/etc") && !a.contains("host"));
    }
    // The production runner refuses a host network, a privileged run and an extra mount
    // before it starts anything.
    for extra in [
        vec!["--network=host"],
        vec!["--privileged"],
        vec!["-v", "/:/host"],
    ] {
        let mut bad = args.clone();
        for (i, e) in extra.iter().enumerate() {
            bad.insert(1 + i, (*e).to_string());
        }
        let got = ProductionRunner.execute(&request("/usr/bin/podman", bad));
        assert!(
            matches!(got, Err(SandboxError::Refused(_))),
            "{extra:?}: {got:?}"
        );
    }
}
