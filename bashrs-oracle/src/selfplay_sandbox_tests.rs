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
    // The contract entry binds this one test, so it asserts the whole prediction: the siblings
    // below are ordinary functions and also run as tests of their own.
    // Template equality for arbitrary valid specs, and the timeout range.
    prop_SPS_001_valid_spec_gives_exactly_the_template();
    prop_SPS_001_timeout_is_valid_exactly_in_one_to_sixty();
    // `confined` is false on every modified list: added flags, removed and swapped arguments.
    test_SPS_001_confined_is_false_on_every_modified_list();
    prop_SPS_001_one_changed_or_inserted_argument_is_not_confined();
    // ... on bad images and work directories, and `command` refuses timeouts 0 and 61.
    test_SPS_001_confined_refuses_bad_values_and_command_refuses_the_spec();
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
    // A `..` component is refused by `confined` itself, even when the name still matches the
    // last component (so only the `..` rule can make these false).
    for bad in [
        "/tmp/../tmp/selfplay-w1",
        "/../selfplay-w1",
        "/tmp/x/../selfplay-w1",
    ] {
        let mut args = base.clone();
        args[work_slot] = format!("{bad}:/work");
        assert_eq!(args[2], "--name=selfplay-selfplay-w1");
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
        prop_assume!(!work.split('/').any(|part| part == ".."));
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
    // The production-runner half of the prediction: a stub runtime started twice (probe, run)
    // with exactly command(spec), the script on its stdin, and no host marker.
    test_SPS_005_production_runner_starts_only_the_runtime_with_the_template();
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
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
s=$(cat)
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$s" = : ]; then exit 0; fi
printf '%s' "$s" > "$d/stdin.log"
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
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
s=$(cat)
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$s" = : ]; then exit 0; fi
exec sleep 30
"#;

/// A stub that prints more than the cap and then stays quiet.
const STUB_LOUD: &str = r#"#!/bin/sh
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
s=$(cat)
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$s" = : ]; then exit 0; fi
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
s=$(cat)
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
printf '%s\n' "$(stat -c %a "$w")" > "$d/modes.log"
for f in "$w"/* "$w"/.[!.]*; do [ -e "$f" ] && printf '%s %s\n' "$(stat -c %a "$f")" "${f##*/}" >> "$d/modes.log"; done
printf '1.2.3\n' > "$w/.selfplay-version"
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
    run(&s, "true", &case, &stub, &stub).unwrap();
    let log = std::fs::read_to_string(stub.dir.path().join("modes.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines, vec!["777", "666 -n", "666 input"]);
}

impl RuntimeLookup for Stub {
    fn find(&self, binary: &str) -> Option<String> {
        (binary == "podman").then(|| self.path.clone())
    }
}

impl sealed::Sealed for Stub {}

/// The production runner's code with the stub's directory as the one runtime directory. The
/// real `ProductionRunner` accepts only the system directories, so it never starts a stub.
impl Runner for Stub {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        execute_with(request, &[self.dir.path().to_str().unwrap()])
    }

    fn execute_twice(&self, request: &Request) -> Result<(Observation, Observation), SandboxError> {
        execute_twice_with(request, &[self.dir.path().to_str().unwrap()])
    }
}

#[test]
fn test_SPS_005_production_runner_starts_only_the_runtime_with_the_template() {
    let stub = Stub::new(STUB_RUN);
    let marker = stub.dir.path().join("host-marker");
    let script = format!("touch {}", marker.display());
    let s = spec_in(&stub.work());
    let obs = run(&s, &script, &input(), &stub, &stub).unwrap();
    // Started with exactly command(spec) and nothing else: once for the version probe (the script
    // `:`), once for the run.
    assert_eq!(
        stub.argv_records(),
        vec![command(&s).unwrap(), command(&s).unwrap()]
    );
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
            (VERSION_FILE, FsKind::File),
            ("input", FsKind::File),
            ("link", FsKind::Symlink),
            ("out.txt", FsKind::File),
            ("sub", FsKind::Dir),
        ]
    );
    let version = obs
        .fs_entries
        .iter()
        .find(|e| e.path == VERSION_FILE)
        .unwrap();
    assert_eq!(version.sha256, VERSION_FILE_NORMALISED);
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
    let obs = run(&s, "sleep 30", &input(), &stub, &stub).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed <= Duration::from_secs(s.timeout_secs + GRACE_SECS),
        "{elapsed:?}"
    );
    assert!(obs.timed_out);
    assert_eq!(obs.exit_code, None);
    // The run was followed by the runtime's own `rm -f -t 0 <name>` (podman).
    let records = stub.argv_records();
    assert_eq!(records.len(), 3);
    assert_eq!(records[0], command(&s).unwrap(), "the probe");
    assert_eq!(records[1], command(&s).unwrap(), "the run");
    assert_eq!(
        records[2],
        strings(&["rm", "-f", "-t", "0", "--ignore", "selfplay-work1"])
    );
    assert!(!std::path::Path::new(&stub.work()).exists());
}

fn assert_rm_failure_errors() {
    let fail_script = r#"#!/bin/sh
d=$(dirname "$0")
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
printf -- '---\n' >> "$d/argv.log"
if [ "$1" = rm ]; then exit 1; fi
body=$(cat)
for a in "$@"; do case "$a" in *:/work) w="${a%%:/work}";; esac; done
if [ "$body" = ":" ]; then printf 'stub 1.0\n' > "$w/.selfplay-version"; exit 0; fi
exec sleep 30
"#;
    let stub = Stub::new(fail_script);
    let mut s = spec_in(&stub.work());
    s.timeout_secs = 1;
    let err = run(&s, "sleep 30", &input(), &stub, &stub).unwrap_err();
    assert!(
        matches!(err, SandboxError::RunnerFailed(ref m) if m.contains("remove container")),
        "failed rm must error: {err:?}"
    );
    let records = stub.argv_records();
    assert_eq!(records.len(), 3);
    assert_eq!(
        records[2],
        strings(&["rm", "-f", "-t", "0", "--ignore", "selfplay-work1"])
    );
}

fn assert_rm_hang_errors() {
    let hang_script = r#"#!/bin/sh
if [ "$1" = rm ]; then exec sleep 30; fi
body=$(cat)
for a in "$@"; do case "$a" in *:/work) w="${a%%:/work}";; esac; done
if [ "$body" = ":" ]; then printf 'stub 1.0\n' > "$w/.selfplay-version"; exit 0; fi
exec sleep 30
"#;
    let hang_stub = Stub::new(hang_script);
    let mut hs = spec_in(&hang_stub.work());
    hs.timeout_secs = 1;
    let started = Instant::now();
    let err = run(&hs, "sleep 30", &input(), &hang_stub, &hang_stub).unwrap_err();
    let elapsed = started.elapsed();
    assert!(
        matches!(err, SandboxError::RunnerFailed(ref m) if m.contains("timed out")),
        "hanging rm must error: {err:?}"
    );
    assert!(
        elapsed <= Duration::from_secs(hs.timeout_secs + GRACE_SECS + 1),
        "hanging rm exceeded bound: {elapsed:?}"
    );
}

fn assert_docker_rm_uses_plain_rf() {
    let docker_stub = Stub::new(STUB_SLEEP);
    let docker_dir = docker_stub.dir.path().to_string_lossy().into_owned();
    let docker_path = docker_stub.dir.path().join("docker");
    std::fs::copy(&docker_stub.path, &docker_path).unwrap();
    let mut ds = spec_in(&docker_stub.work());
    ds.timeout_secs = 1;
    let docker_req = Request {
        runtime: Runtime::Docker,
        runtime_path: docker_path.to_string_lossy().into_owned(),
        args: command(&ds).unwrap(),
        stdin: "sleep 30".to_string(),
        input: input(),
        timeout_secs: ds.timeout_secs,
    };
    let obs = execute_with(&docker_req, &[&docker_dir]).unwrap();
    assert!(obs.timed_out);
    let drecords = docker_stub.argv_records();
    assert_eq!(
        drecords.last().unwrap(),
        &strings(&["rm", "-f", "selfplay-work1"])
    );
}

#[test]
fn test_SPS_014_failed_or_hanging_container_removal_returns_error() {
    assert_rm_failure_errors();
    assert_rm_hang_errors();
    assert_docker_rm_uses_plain_rf();
}

const STUB_EXEC_IN_WORK: &str = r#"#!/bin/sh
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
body=$(cat)
printf 'stub 1.0\n' > "$w/.selfplay-version"
if [ "$body" = ":" ]; then exit 0; fi
cd "$w" || exit 1
exec /bin/sh -c "$body"
"#;

fn assert_run_twice_append_and_idempotent() {
    let stub = Stub::new(STUB_EXEC_IN_WORK);
    let s = spec_in(&stub.work());
    // Appending script: run 2 sees run 1's file and appends, so fs_entries differ.
    let (a1, a2) = run_twice(&s, "echo x >> log", &input(), &stub, &stub).unwrap();
    assert_eq!(a1.exit_code, Some(0));
    assert_eq!(a2.exit_code, Some(0));
    assert!(!a1.timed_out && !a2.timed_out);
    assert_ne!(a1.fs_entries, a2.fs_entries, "append must change fs state");
    assert!(!std::path::Path::new(&stub.work()).exists());

    // Idempotent script: run 1 creates d, run 2 succeeds with identical fs_entries.
    let (i1, i2) = run_twice(&s, "mkdir -p d", &input(), &stub, &stub).unwrap();
    assert_eq!(i1.exit_code, Some(0));
    assert_eq!(i2.exit_code, Some(0));
    assert!(!i1.timed_out && !i2.timed_out);
    assert_eq!(i1.fs_entries, i2.fs_entries, "mkdir -p must be idempotent");
    assert!(!std::path::Path::new(&stub.work()).exists());
}

fn assert_run_twice_second_timeout() {
    let stub = Stub::new(STUB_EXEC_IN_WORK);
    let mut s = spec_in(&stub.work());
    s.timeout_secs = 1;
    let script = "if [ -f seen ]; then exec sleep 30; else : > seen; fi";
    let (t1, t2) = run_twice(&s, script, &input(), &stub, &stub).unwrap();
    assert!(!t1.timed_out, "first run finishes");
    assert_eq!(t1.exit_code, Some(0));
    assert!(t2.timed_out, "second run times out");
    assert!(!std::path::Path::new(&stub.work()).exists());
}

#[test]
fn test_SPS_015_run_twice_keeps_workdir_and_enforces_second_timeout() {
    assert_run_twice_append_and_idempotent();
    assert_run_twice_second_timeout();
}

#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPS_015_real_container_run_twice_idempotency() {
    let dir = tempfile::tempdir().unwrap();
    let s = real_spec(dir.path().join("run-twice-real").to_str().unwrap());
    let (i1, i2) = run_twice(
        &s,
        "mkdir -p /work/d",
        &input(),
        &SystemLookup,
        &ProductionRunner,
    )
    .unwrap();
    assert_eq!(i1.exit_code, Some(0));
    assert_eq!(i2.exit_code, Some(0));
    assert_eq!(i1.fs_entries, i2.fs_entries);
    let (a1, a2) = run_twice(
        &s,
        "echo x >> /work/log",
        &input(),
        &SystemLookup,
        &ProductionRunner,
    )
    .unwrap();
    assert_ne!(a1.fs_entries, a2.fs_entries);
}

#[test]
fn test_SPS_003_a_run_inside_its_timeout_is_not_timed_out() {
    let stub = Stub::new(STUB_RUN);
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    assert!(!obs.timed_out);
    assert_eq!(
        stub.argv_records().len(),
        2,
        "the probe and the run, no cleanup of a finished run"
    );
}

#[test]
fn test_SPS_003_output_beyond_the_cap_is_cut() {
    let stub = Stub::new(STUB_LOUD);
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    assert_eq!(obs.stdout.len(), MAX_OUTPUT_BYTES);
    assert!(obs.truncated);
    assert_eq!(obs.shell_version, "1.2.3");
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
        let got = stub.execute(&request(&stub.path, args));
        assert!(matches!(got, Err(SandboxError::Refused(_))), "{got:?}");
    }
    // A program that is not a container runtime, even with confined arguments.
    for program in ["/bin/sh", "/usr/bin/env", "relative/podman"] {
        let got = stub.execute(&request(program, good.clone()));
        assert!(
            matches!(got, Err(SandboxError::Refused(_))),
            "{program}: {got:?}"
        );
    }
    // A timeout outside 1..=60.
    let mut late = request(&stub.path, good.clone());
    late.timeout_secs = 61;
    assert_eq!(stub.execute(&late), Err(SandboxError::InvalidTimeout(61)));
    // A work directory with `..`.
    let mut dotted = s.clone();
    dotted.work_dir = format!("{}/x/../work2", stub.dir.path().display());
    assert!(
        matches!(command(&dotted), Err(SandboxError::InvalidWorkDir(_))),
        "command refuses `..`; the runner refuses the list"
    );
    let mut by_hand = command(&s).unwrap();
    by_hand[11] = format!("{}:/work", dotted.work_dir);
    by_hand[2] = "--name=selfplay-work2".to_string();
    // `confined` is false on it, so the runner refuses the list before it looks further.
    let got = stub.execute(&request(&stub.path, by_hand));
    assert!(matches!(got, Err(SandboxError::Refused(_))), "{got:?}");
    // Input files that are not plain names.
    for bad in ["a/b", "..", ".", "", "input", VERSION_FILE] {
        let mut bad_input = input();
        bad_input.files = vec![bad.to_string()];
        let mut r = request(&stub.path, good.clone());
        r.input = bad_input;
        let got = stub.execute(&r);
        assert!(
            matches!(got, Err(SandboxError::InvalidInput(_))),
            "{bad}: {got:?}"
        );
    }
    // An existing work directory is never reused.
    std::fs::create_dir(stub.work()).unwrap();
    let got = stub.execute(&request(&stub.path, good));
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
    let _secret = HostSecret::plant();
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

// ------------------------------------------------- review R1: D1 (planted version file)

/// The version `work` reports, or `None` when it has not answered within five seconds.
fn version_within_five_seconds(work: WorkDir) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work.version());
    });
    rx.recv_timeout(Duration::from_secs(5)).ok()
}

fn fresh_work(root: &tempfile::TempDir) -> WorkDir {
    WorkDir::create(&root.path().join("w-version"), &input()).unwrap()
}

#[test]
fn test_SPS_008_a_version_file_that_is_a_symlink_to_a_host_file_gives_an_empty_version() {
    let root = tempfile::tempdir().unwrap();
    let host_file = root.path().join("host-secret");
    std::fs::write(&host_file, "secret\n").unwrap();
    let work = fresh_work(&root);
    let planted = root.path().join("w-version").join(VERSION_FILE);
    std::fs::write(&planted, "1.2.3\n").unwrap();
    std::fs::remove_file(&planted).unwrap();
    std::os::unix::fs::symlink(&host_file, &planted).unwrap();
    assert_eq!(version_within_five_seconds(work), Some(String::new()));
    // The rest of the prediction, asserted by this bound test. A symlink to a regular file, to a
    // directory and to a missing file, and a directory in place of the file, all give no version.
    let host_dir = root.path().join("host-dir");
    std::fs::create_dir(&host_dir).unwrap();
    let missing = root.path().join("no-such-file");
    for (name, target) in [
        ("w-link-file", Some(&host_file)),
        ("w-link-dir", Some(&host_dir)),
        ("w-link-missing", Some(&missing)),
        ("w-dir", None),
    ] {
        let dir = root.path().join(name);
        let work = WorkDir::create(&dir, &input()).unwrap();
        let planted = dir.join(VERSION_FILE);
        std::fs::write(&planted, "1.2.3\n").unwrap();
        std::fs::remove_file(&planted).unwrap();
        match target {
            Some(target) => std::os::unix::fs::symlink(target, &planted).unwrap(),
            None => std::fs::create_dir(&planted).unwrap(),
        }
        assert_eq!(
            version_within_five_seconds(work),
            Some(String::new()),
            "{name}"
        );
    }
    // A regular file gives its first line, at most 256 bytes of it; the open does not block
    // (a FIFO in its place gives an empty version at once) and refuses a link or a directory.
    test_SPS_008_a_regular_version_file_is_read_first_line_and_at_most_256_bytes();
    test_SPS_008_the_version_open_is_non_blocking_and_a_swapped_in_link_is_refused();
    test_SPS_008_a_version_file_that_is_a_fifo_returns_promptly_with_an_empty_version();

    // F-SPS-006 (#1318): in a full run where a script plants a symlink at `.selfplay-version`,
    // the observation keeps the probed `shell_version` and lists `.selfplay-version` as Symlink.
    let plant_script = format!(
        r#"#!/bin/sh
body=$(cat)
for a in "$@"; do
  case "$a" in
    *:/work) w="${{a%%:/work}}" ;;
  esac
done
if [ "$body" = ":" ]; then
  printf 'dash 0.5.12-probed\n' > "$w/.selfplay-version"
else
  rm -f "$w/.selfplay-version"
  ln -s "{}" "$w/.selfplay-version"
fi
"#,
        host_file.display()
    );
    let stub = Stub::new(&plant_script);
    let s = spec_in(&stub.work());
    let obs = run(&s, "plant-link", &input(), &stub, &stub).unwrap();
    assert_eq!(obs.shell_version, "dash 0.5.12-probed");
    assert!(
        obs.fs_entries
            .iter()
            .any(|e| e.path == VERSION_FILE && e.kind == FsKind::Symlink),
        "planted symlink must appear in fs_entries as Symlink: {:?}",
        obs.fs_entries
    );
}

#[test]
fn test_SPS_008_a_version_file_that_is_a_fifo_returns_promptly_with_an_empty_version() {
    let root = tempfile::tempdir().unwrap();
    let work = fresh_work(&root);
    let planted = root.path().join("w-version").join(VERSION_FILE);
    let made = std::process::Command::new("mkfifo")
        .arg(&planted)
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(version_within_five_seconds(work), Some(String::new()));
}

#[test]
fn test_SPS_008_a_regular_version_file_is_read_first_line_and_at_most_256_bytes() {
    let root = tempfile::tempdir().unwrap();
    let work = fresh_work(&root);
    let planted = root.path().join("w-version").join(VERSION_FILE);
    std::fs::write(&planted, "  1.2.3 \nsecond line\n").unwrap();
    assert_eq!(work.version(), "1.2.3");
    std::fs::write(&planted, vec![b'v'; 1 << 20]).unwrap();
    assert_eq!(work.version(), "v".repeat(MAX_VERSION_BYTES));
    std::fs::remove_file(&planted).unwrap();
    assert_eq!(
        work.version(),
        "",
        "a missing file reports an empty version"
    );
}

// ------------------------------------------------- review R1: D2 (the scan is bounded)

/// A stub whose `run` writes the version file and `$COUNT` files of `$MIB` MiB each, then exits 0.
fn stub_writing(count: u32, mib: u32) -> String {
    format!(
        r#"#!/bin/sh
d=$(dirname "$0")
if [ "$1" = rm ]; then exit 0; fi
s=$(cat)
for a in "$@"; do case "$a" in *:/work) w=${{a%:/work}};; esac; done
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$s" = : ]; then exit 0; fi
i=1
while [ "$i" -le {count} ]; do
  # Sparse allocation avoids 75 MiB of dense disk writes under host I/O load (#1306) while
  # preserving exact file size and full SHA-256 hashing of zero bytes up to the 64 MiB budget.
  dd if=/dev/zero of="$w/f$i" bs=1 count=0 seek=$(({mib} * 1048576)) 2>/dev/null
  i=$((i + 1))
done
exit 0
"#
    )
}

fn unhashed(obs: &Observation) -> Vec<&str> {
    obs.fs_entries
        .iter()
        .filter(|e| e.kind == FsKind::File && e.sha256 == [0; 32])
        .map(|e| e.path.as_str())
        .collect()
}

#[test]
fn test_SPS_009_a_file_over_the_per_file_cap_is_recorded_unhashed_and_the_run_is_truncated() {
    let stub = Stub::new(&stub_writing(1, 17));
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    assert!(obs.truncated);
    assert_eq!(unhashed(&obs), vec!["f1"]);
    assert_eq!(obs.shell_version, "1.2.3");
}

#[test]
fn test_SPS_009_files_past_the_total_byte_budget_are_unhashed_and_the_run_is_truncated() {
    // Five files of 15 MiB are 75 MiB; the budget is 64 MiB, so four are hashed and one is not.
    let stub = Stub::new(&stub_writing(5, 15));
    let mut s = spec_in(&stub.work());
    // Give debug-mode SHA-256 of 60 MiB ample headroom above the scan deadline under heavy
    // parallel host load so this test measures the byte budget, not CPU contention (#1306).
    s.timeout_secs = 30;
    let started = Instant::now();
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed <= Duration::from_secs(s.timeout_secs + GRACE_SECS),
        "byte-budget scan took {elapsed:?}"
    );
    assert!(!obs.timed_out);
    assert!(obs.truncated);
    assert_eq!(unhashed(&obs).len(), 1, "{:?}", unhashed(&obs));
    // Which file is left unhashed does not depend on the order the directory lists them: the
    // scan visits names in sorted order, so it is the last one.
    assert_eq!(unhashed(&obs), vec!["f5"]);
    // A `Stub` holds the process-wide stub lock until it is dropped, and each sibling below makes
    // its own: release this one first, or the test waits on itself.
    drop(stub);
    // The rest of the prediction, asserted by this bound test: the two limits are 64 MiB and
    // 16 MiB, a file hashes up to exactly 16 MiB and not past it, and a run that leaves only
    // small files is not truncated.
    test_SPS_009_the_scan_byte_budget_is_64_mib_and_a_file_is_at_most_16_mib();
    test_SPS_009_a_file_of_exactly_16_mib_is_hashed_and_one_byte_more_is_not();
    test_SPS_009_a_file_over_the_per_file_cap_is_recorded_unhashed_and_the_run_is_truncated();
    test_SPS_009_a_run_that_leaves_small_files_is_not_truncated();
}

/// The per-file cap on the scan itself, with a budget that is not the limit: a file of exactly
/// `MAX_FILE_BYTES` is hashed and the scan is not cut; one byte more is left unhashed and cuts it.
#[test]
fn test_SPS_009_a_file_of_exactly_16_mib_is_hashed_and_one_byte_more_is_not() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("big");
    let handle = std::fs::File::create(&file).unwrap();
    handle.set_len(MAX_FILE_BYTES).unwrap();
    let at_cap = scan_of(
        root.path(),
        Instant::now() + Duration::from_secs(30),
        MAX_SCAN_BYTES,
    );
    assert!(!at_cap.cut);
    assert_eq!(at_cap.entries.len(), 1);
    assert_ne!(at_cap.entries[0].sha256, [0; 32], "16 MiB is hashed");
    handle.set_len(MAX_FILE_BYTES + 1).unwrap();
    let past_cap = scan_of(
        root.path(),
        Instant::now() + Duration::from_secs(30),
        MAX_SCAN_BYTES,
    );
    assert!(past_cap.cut);
    assert_eq!(past_cap.entries.len(), 1);
    assert_eq!(
        past_cap.entries[0].sha256, [0; 32],
        "16 MiB + 1 is not hashed"
    );
}

#[test]
fn test_SPS_009_a_run_that_leaves_small_files_is_not_truncated() {
    let stub = Stub::new(&stub_writing(2, 1));
    let s = spec_in(&stub.work());
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    assert!(!obs.truncated);
    assert!(unhashed(&obs).is_empty());
}

// ------------------------------------------------- review R1: D3 (only the system runtime)

#[test]
fn test_SPS_010_the_production_runner_refuses_a_runtime_outside_the_system_directories() {
    // A program named `podman` in a temporary directory, with the confined arguments: it must be
    // refused before anything is created or started.
    let stub = Stub::new(STUB_RUN);
    let s = spec_in(&stub.work());
    let args = command(&s).unwrap();
    for bad in [
        stub.path.as_str(),
        "/tmp/x/podman",
        "/usr/bin/../../tmp/x/podman",
        "/opt/podman",
        "podman",
        "/usr/bin//podman",
        "/usr/bin/docker",
    ] {
        let got = ProductionRunner.execute(&request(bad, args.clone()));
        assert!(
            matches!(got, Err(SandboxError::Refused(_))),
            "{bad}: {got:?}"
        );
    }
    assert!(stub.argv_records().is_empty(), "nothing was started");
    assert!(
        !std::path::Path::new(&stub.work()).exists(),
        "no work directory was created"
    );
    // Cover every remaining system-dir and runtime-name rule in this bound F-SPS-009 test (#1318).
    test_SPS_010_the_runtime_path_is_exactly_a_system_directory_and_the_runtime_name();
}

#[test]
fn test_SPS_010_the_runtime_path_is_exactly_a_system_directory_and_the_runtime_name() {
    let dirs = SYSTEM_DIRS;
    for dir in dirs {
        assert!(runtime_path_ok(
            &format!("{dir}/podman"),
            Runtime::Podman,
            &dirs
        ));
        assert!(runtime_path_ok(
            &format!("{dir}/docker"),
            Runtime::Docker,
            &dirs
        ));
        // The other runtime's name, a longer name, a doubled or trailing slash.
        assert!(!runtime_path_ok(
            &format!("{dir}/docker"),
            Runtime::Podman,
            &dirs
        ));
        assert!(!runtime_path_ok(
            &format!("{dir}/podman2"),
            Runtime::Podman,
            &dirs
        ));
        assert!(!runtime_path_ok(
            &format!("{dir}//podman"),
            Runtime::Podman,
            &dirs
        ));
        assert!(!runtime_path_ok(
            &format!("{dir}/podman/"),
            Runtime::Podman,
            &dirs
        ));
        assert!(!runtime_path_ok(
            &format!("{dir}/x/podman"),
            Runtime::Podman,
            &dirs
        ));
        assert!(!runtime_path_ok(
            &format!("{dir}/../tmp/podman"),
            Runtime::Podman,
            &dirs
        ));
    }
    for bad in [
        "/tmp/x/podman",
        "/usr/bin/../../tmp/x/podman",
        "/usr/binpodman",
        "/opt/podman",
        "podman",
        "./podman",
        "",
        "/podman",
    ] {
        assert!(!runtime_path_ok(bad, Runtime::Podman, &dirs), "{bad}");
    }
    // Everything `SystemLookup` can return is accepted.
    for rt in [Runtime::Podman, Runtime::Docker] {
        if let Some(found) = SystemLookup.find(rt.binary()) {
            assert!(runtime_path_ok(&found, rt, &dirs), "{found}");
        }
    }
}

// ------------------------------------------------- review R1: D2, the scan itself

fn in_one_second() -> Instant {
    Instant::now() + Duration::from_secs(1)
}

fn scan_of(dir: &Path, deadline: Instant, budget: u64) -> Scan {
    let mut scan = Scan::new(deadline, budget);
    scan.dir(dir, "", 0).unwrap();
    scan.entries.sort();
    scan
}

#[test]
fn test_SPS_009_a_spent_byte_budget_leaves_the_later_names_unhashed_in_sorted_order() {
    let root = tempfile::tempdir().unwrap();
    // Created in reverse order, so a listing in creation order would give a different answer.
    for name in ["c", "b", "a"] {
        std::fs::write(root.path().join(name), [7_u8; 10]).unwrap();
    }
    let scan = scan_of(root.path(), in_one_second(), 15);
    assert!(scan.cut);
    let by_name = |n: &str| scan.entries.iter().find(|e| e.path == n).unwrap().sha256;
    assert_eq!(by_name("a"), sha256_of(&[7_u8; 10]));
    assert_eq!(by_name("b"), [0; 32]);
    assert_eq!(by_name("c"), [0; 32]);
    // The same files within budget: nothing is cut.
    let whole = scan_of(root.path(), in_one_second(), 30);
    assert!(!whole.cut);
    assert!(whole
        .entries
        .iter()
        .all(|e| e.sha256 == sha256_of(&[7_u8; 10])));
}

#[test]
fn test_SPS_009_a_scan_past_its_deadline_stops_and_is_cut() {
    let root = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(root.path().join(name), "x").unwrap();
    }
    let scan = scan_of(root.path(), Instant::now(), 1 << 20);
    assert!(scan.cut);
    assert!(scan.entries.is_empty(), "{:?}", scan.entries);
}

#[test]
fn test_SPS_009_the_scan_byte_budget_is_64_mib_and_a_file_is_at_most_16_mib() {
    assert_eq!(MAX_SCAN_BYTES, 64 * 1024 * 1024);
    assert_eq!(MAX_FILE_BYTES, 16 * 1024 * 1024);
    const { assert!(MAX_SCAN_BYTES >= MAX_FILE_BYTES) };
}

#[test]
fn test_SPS_009_an_output_pipe_that_stays_open_is_truncated_not_silently_empty() {
    let (tx, rx) = mpsc::channel::<(Vec<u8>, bool)>();
    let got = collect(&rx, Instant::now() + Duration::from_millis(50));
    assert_eq!(got, (Vec::new(), true));
    drop(tx);
    // A reader that sent in time is passed through unchanged.
    let (tx, rx) = mpsc::channel();
    tx.send((b"ok".to_vec(), false)).unwrap();
    assert_eq!(collect(&rx, in_one_second()), (b"ok".to_vec(), false));
}

/// A stub whose `run` leaves a grandchild holding stdout open for longer than the drain time.
const STUB_HOLDS_PIPE: &str = r#"#!/bin/sh
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
s=$(cat)
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$s" = : ]; then exit 0; fi
sleep 5 &
printf partial
exit 0
"#;

#[test]
fn test_SPS_009_a_run_whose_grandchild_holds_the_output_pipe_is_truncated() {
    let stub = Stub::new(STUB_HOLDS_PIPE);
    let s = spec_in(&stub.work());
    let started = Instant::now();
    let obs = run(&s, "true", &input(), &stub, &stub).unwrap();
    assert!(started.elapsed() <= Duration::from_secs(s.timeout_secs + GRACE_SECS));
    assert!(obs.truncated);
    assert!(!obs.timed_out);
}

// ------------------------------------------------- review R1: D1, a script plants the file

#[test]
fn test_SPS_008_the_version_open_is_non_blocking_and_a_swapped_in_link_is_refused() {
    // A regular file opens and is the file that was looked at.
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("v");
    std::fs::write(&file, "1.2.3").unwrap();
    assert!(open_regular(&file).is_some());
    // A directory, a missing path and a symlink (even to a regular file) are not opened.
    assert!(open_regular(root.path()).is_none());
    assert!(open_regular(&root.path().join("missing")).is_none());
    let link = root.path().join("l");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(open_regular(&link).is_none());
}

/// Removes the host file the escape test plants, whether or not the test passes.
struct HostSecret;

impl HostSecret {
    const PATH: &'static str = "/tmp/selfplay-host-secret";

    fn plant() -> Self {
        std::fs::write(Self::PATH, "secret").unwrap();
        Self
    }
}

impl Drop for HostSecret {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(Self::PATH);
    }
}

#[test]
#[ignore = "starts a real container; the CI image lacks busybox/strace: paiml/infra#7379"]
fn test_SPS_008_real_container_a_script_cannot_plant_the_version_file() {
    let work = tempfile::tempdir().unwrap();
    let _secret = HostSecret::plant();
    // The wrapper wrote the version; the script then replaces it with a link to a host file.
    let link = real(
        &work,
        "w-link",
        "rm -f /work/.selfplay-version; ln -s /tmp/selfplay-host-secret /work/.selfplay-version",
        5,
    );
    // The version is the probe's, not what the script left: never the host file's content.
    assert!(!link.shell_version.is_empty() && !link.shell_version.contains("secret"));
    assert_eq!(version_entry(&link).unwrap().kind, FsKind::Symlink);
    // ... and with a FIFO nobody writes to: the run still returns inside its bound.
    let started = Instant::now();
    let fifo = real(
        &work,
        "w-fifo",
        "rm -f /work/.selfplay-version; mkfifo /work/.selfplay-version",
        5,
    );
    assert!(!fifo.shell_version.is_empty());
    assert_eq!(version_entry(&fifo).unwrap().kind, FsKind::Other);
    assert!(started.elapsed() <= Duration::from_secs(5 + GRACE_SECS));
    // The counter-case: an untouched run still reports its shell's version.
    let plain = real(&work, "w-plain", "true", 5);
    assert_ne!(plain.shell_version, "");
    assert_eq!(
        version_entry(&plain).unwrap().sha256,
        VERSION_FILE_NORMALISED
    );
}

fn version_entry(obs: &Observation) -> Option<&FsEntry> {
    obs.fs_entries.iter().find(|e| e.path == VERSION_FILE)
}

// ------------------------------------------- review R2: the version file is part of the diff

/// A stub runtime that plays the wrapper of the image, then the effect of the script on the
/// version file, without ever running the script: the wrapper writes the shell's own version
/// first; the stub then looks for the marker texts below in the script it was given on stdin
/// and does to `/work/.selfplay-version` what a script with that text would do. A script that is
/// just `:` (the version probe) leaves the file as the wrapper wrote it.
const STUB_SHELLS: &str = r#"#!/bin/sh
d=$(dirname "$0")
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
printf -- '---\n' >> "$d/argv.log"
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; /opt/selfplay/*) sh=${a##*/};; esac; done
s=$(cat)
case "$sh" in
  dash) v='dash 0.5.12-9';;
  bash-posix) v='bash 5.2.37';;
  busybox-ash) v='BusyBox v1.37.0';;
  *) v='zsh 5.9';;
esac
printf '%s\n' "$v" > "$w/.selfplay-version"
f="$w/.selfplay-version"
case "$s" in
  *'[ -n "$BASH_VERSION" ] || printf x > /work/.selfplay-version'*)
    if [ "$sh" != bash-posix ]; then printf x > "$f"; fi;;
  *rewrite-on-dash*) if [ "$sh" = dash ]; then printf x > "$f"; fi;;
  *append-on-dash*) if [ "$sh" = dash ]; then printf 'more\n' >> "$f"; fi;;
  *remove-on-dash*) if [ "$sh" = dash ]; then rm -f "$f"; fi;;
  *link-on-dash*) if [ "$sh" = dash ]; then rm -f "$f"; ln -s input "$f"; fi;;
  *fifo-on-dash*) if [ "$sh" = dash ]; then rm -f "$f"; mkfifo "$f"; fi;;
  *dir-on-dash*) if [ "$sh" = dash ]; then rm -f "$f"; mkdir "$f"; fi;;
  *rewrite-everywhere*) printf x > "$f";;
  *remove-everywhere*) rm -f "$f";;
esac
printf out
exit 0
"#;

fn oracle_spec_in(work: &str) -> crate::selfplay_oracle::OracleSpec {
    crate::selfplay_oracle::OracleSpec {
        image: image(),
        work_dir: work.to_string(),
        timeout_secs: 5,
        memory_mb: 256,
        pids_limit: 64,
        include_zsh: true,
    }
}

/// The receipt of `script` on the clean case, run by the production runner's code on the stub.
fn shells_receipt(
    stub: &Stub,
    script: &str,
) -> Result<crate::selfplay_oracle::OracleReceipt, SandboxError> {
    let spec = oracle_spec_in(&stub.work());
    crate::selfplay_oracle::run_oracle(&spec, script, &input(), stub, stub)
}

fn parity_of(script: &str) -> bool {
    let stub = Stub::new(STUB_SHELLS);
    let receipt = shells_receipt(&stub, script).expect("a receipt");
    crate::selfplay_oracle::parity(&receipt)
}

#[test]
fn test_SPO_010_a_script_that_rewrites_the_version_file_in_one_shell_fails_parity() {
    // The script of the review finding: dash and busybox ash write the file, bash --posix does not.
    assert!(!parity_of(
        "[ -n \"$BASH_VERSION\" ] || printf x > /work/.selfplay-version"
    ));
    // Rewritten in dash only, appended to in dash only: the content differs from what dash wrote.
    assert!(!parity_of("rewrite-on-dash"));
    assert!(!parity_of("append-on-dash"));
}

#[test]
fn test_SPO_010_a_script_that_removes_or_replaces_the_version_file_in_one_shell_fails_parity() {
    for script in [
        "remove-on-dash",
        "link-on-dash",
        "fifo-on-dash",
        "dir-on-dash",
    ] {
        assert!(!parity_of(script), "{script}");
    }
}

#[test]
fn test_SPO_010_an_untouched_version_file_is_parity_although_the_versions_differ() {
    let receipt = {
        let stub = Stub::new(STUB_SHELLS);
        shells_receipt(&stub, "echo hi").expect("a receipt")
    };
    let versions: std::collections::BTreeSet<&str> = receipt
        .observations
        .iter()
        .map(|o| o.shell_version.as_str())
        .collect();
    assert_eq!(
        versions.len(),
        4,
        "every shell reports its own: {versions:?}"
    );
    assert!(crate::selfplay_oracle::parity(&receipt));
    // A script that treats the file the same way in every shell is parity too.
    assert!(parity_of("rewrite-everywhere"));
    assert!(parity_of("remove-everywhere"));
}

// ---------------------------------- review R2: the probe that learns the version, and the scan

/// A stub whose probe run (the script `:`) does `on_probe` to the work directory `$w`; a run of
/// any other script writes a normal version file.
fn stub_probing(on_probe: &str) -> String {
    format!(
        r#"#!/bin/sh
d=$(dirname "$0")
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
printf -- '---\n' >> "$d/argv.log"
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${{a%:/work}};; esac; done
s=$(cat)
if [ "$s" = : ]; then
  {on_probe}
fi
printf '1.2.3\n' > "$w/.selfplay-version"
exit 0
"#
    )
}

#[test]
fn test_SPO_010_a_probe_that_learns_no_version_is_an_error_not_a_pass() {
    // The stub's probe leaves nothing, an empty first line, a file over 256 bytes, a failure.
    // (The wrapper writes the file after the probe branch in these stubs, so each stub removes
    // or replaces it again after writing; here the probe's own outcome is what matters.)
    for (what, on_probe) in [
        (
            "no file",
            "printf x > /dev/null; trap 'rm -f \"$w/.selfplay-version\"' EXIT",
        ),
        (
            "empty line",
            "trap 'printf \"\\n\" > \"$w/.selfplay-version\"' EXIT",
        ),
        (
            "too long",
            "trap 'head -c 300 /dev/zero | tr \"\\0\" a > \"$w/.selfplay-version\"' EXIT",
        ),
        ("exit 1", "trap 'exit 1' EXIT"),
    ] {
        let stub = Stub::new(&stub_probing(on_probe));
        let s = spec_in(&stub.work());
        let got = run(&s, "true", &input(), &stub, &stub);
        assert!(got.is_err(), "{what}: {got:?}");
        // The probe failed, so the script was never run: a single start, no run.
        assert_eq!(stub.argv_records().len(), 1, "{what}");
    }
}

#[test]
fn test_SPO_010_the_probe_runs_once_per_shell_and_never_per_case() {
    let stub = Stub::new(STUB_SHELLS);
    // F-SPS-011 (#1318): verify identical arguments between probe and run, and verify per-shell
    // counts across 3 parity shells (dash, bash, ash) plus zsh (4th shell), 2 cases each.
    let shells = [
        ("/opt/selfplay/dash", "dash 0.5.12-9"),
        ("/opt/selfplay/bash-posix", "bash 5.2.37"),
        ("/opt/selfplay/busybox-ash", "BusyBox v1.37.0"),
        ("/opt/selfplay/zsh", "zsh 5.9"),
    ];
    let mut expected_starts = 0_usize;
    for (idx, (shell, expected_ver)) in shells.iter().enumerate() {
        let mut s = spec_in(&stub.work());
        s.shell = (*shell).to_string();
        let expected_args = command(&s).unwrap();
        let before = stub.argv_records().len();

        let first = run(&s, "echo hi", &input(), &stub, &stub).unwrap();
        assert_eq!(first.shell_version, *expected_ver, "{shell}");
        let after_first = stub.argv_records();
        expected_starts += 2;
        assert_eq!(
            after_first.len(),
            expected_starts,
            "probe + run for {shell}"
        );
        assert_eq!(after_first[before], expected_args, "probe argv for {shell}");
        assert_eq!(
            after_first[before + 1],
            expected_args,
            "run argv for {shell}"
        );

        let second = run(&s, "echo again", &input(), &stub, &stub).unwrap();
        assert_eq!(second.shell_version, first.shell_version, "{shell}");
        let after_second = stub.argv_records();
        expected_starts += 1;
        assert_eq!(after_second.len(), expected_starts, "run only for {shell}");
        assert_eq!(
            after_second[before + 2],
            expected_args,
            "second run argv for {shell}"
        );
        if idx == 2 {
            assert_eq!(expected_starts, 9, "3 parity shells x (probe + 2 runs) = 9");
        }
    }
    assert_eq!(
        expected_starts, 12,
        "4 shells with zsh x (probe + 2 runs) = 12"
    );
}

#[test]
fn test_SPO_010_only_an_untouched_top_level_version_file_is_normalised() {
    let root = tempfile::tempdir().unwrap();
    let content = b"dash 0.5.12-9\n";
    std::fs::write(root.path().join(VERSION_FILE), content).unwrap();
    std::fs::create_dir(root.path().join("sub")).unwrap();
    std::fs::write(root.path().join("sub").join(VERSION_FILE), content).unwrap();
    let scan_with = |hash: Option<[u8; 32]>| {
        let mut scan = Scan::new(in_one_second(), 1 << 20);
        scan.version_hash = hash;
        scan.dir(root.path(), "", 0).unwrap();
        scan
    };
    let hash_of = |scan: &Scan, path: &str| {
        scan.entries
            .iter()
            .find(|e| e.path == path)
            .unwrap_or_else(|| panic!("{path}"))
            .sha256
    };
    let expected = Some(sha256_of(content));
    let scan = scan_with(expected);
    assert_eq!(hash_of(&scan, VERSION_FILE), VERSION_FILE_NORMALISED);
    // The same name below the top is an ordinary file.
    let nested = format!("sub/{VERSION_FILE}");
    assert_eq!(hash_of(&scan, &nested), sha256_of(content));
    // Another expected content, or none known: the file is recorded as it is.
    for other in [Some(sha256_of(b"x")), None] {
        let scan = scan_with(other);
        assert_eq!(hash_of(&scan, VERSION_FILE), sha256_of(content));
    }
}

/// A stub whose `run` leaves a grandchild holding the script pipe open without reading it.
const STUB_HOLDS_STDIN: &str = r#"#!/bin/sh
if [ "$1" = rm ]; then exit 0; fi
for a in "$@"; do case "$a" in *:/work) w=${a%:/work};; esac; done
IFS= read -r first
printf '1.2.3\n' > "$w/.selfplay-version"
if [ "$first" = : ]; then exit 0; fi
exec 3<&0
sleep 20 <&3 >/dev/null 2>&1 &
exit 0
"#;

#[test]
fn test_SPS_009_a_run_whose_grandchild_holds_the_script_pipe_still_returns_in_time() {
    let stub = Stub::new(STUB_HOLDS_STDIN);
    let s = spec_in(&stub.work());
    // Larger than a pipe holds, so the writer is still blocked when the run has exited.
    let script = format!("true\n{}", "# padding\n".repeat(200_000));
    let started = Instant::now();
    let obs = run(&s, &script, &input(), &stub, &stub).unwrap();
    assert!(
        started.elapsed() <= Duration::from_secs(s.timeout_secs + GRACE_SECS),
        "{:?}",
        started.elapsed()
    );
    assert!(!obs.timed_out);
}
