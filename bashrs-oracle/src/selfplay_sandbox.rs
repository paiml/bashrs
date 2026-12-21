//! Container sandbox for self-play shell execution (GH-1268).
//!
//! Contract: `contracts/selfplay-sandbox-v1.yaml`.
//!
//! SAFETY RULE: a candidate script runs only inside a throwaway container with no
//! network, a read-only root, one temporary work directory and a timeout. Nothing in
//! this crate runs a candidate script on the host. Three things make that hold in code:
//!
//! 1. [`command`] builds the container command line from one closed, fixed template
//!    ([`TEMPLATE_LEN`] arguments). No caller supplies a flag; only five values of a
//!    fixed shape (image digest, shell path, memory, pids, work directory) vary.
//! 2. [`run`] looks the container runtime up first and returns [`SandboxError::NoRuntime`]
//!    when there is none: there is no host fallback. It then hands a [`Runner`] exactly
//!    one [`Request`] whose arguments are [`command`]'s result, with the script as stdin.
//! 3. [`Runner`] is sealed: [`ProductionRunner`] is the only implementation outside the
//!    unit tests, and the only code in the `selfplay` modules that starts a process. It
//!    refuses every request whose arguments are not [`confined`], and it starts only the
//!    container runtime with those arguments, plus the runtime's own `rm -f <name>` to remove
//!    a container that passed its timeout. The runtime is the file `<dir>/podman` or
//!    `<dir>/docker` for a `<dir>` of `SYSTEM_DIRS`, spelled exactly so; any other path, a
//!    program of another name or a `podman` in a directory of the caller's choosing is refused
//!    before anything is created or started.
//!
//! The script is the container's stdin. It is never an argument and never given to a host
//! shell.
//!
//! # Image contract (paiml/infra#7379)
//!
//! The `<shell>` argument of the template is a single path inside the image, so the image
//! carries one small executable per shell (see `Shell::image_path` in the oracle). Each
//! one writes the version of the shell it starts to `/work/.selfplay-version` ([`VERSION_FILE`])
//! and then `exec`s the shell with the arguments it was given (`-s`), `--posix` for bash and
//! `ash` for busybox included.
//!
//! The script runs after the wrapper wrote that file and can change, replace or remove it, so
//! the version file is part of the filesystem listing like any other entry, and the runner never
//! takes the shell version from the file a script could have touched. It learns what the
//! wrapper writes from a probe: the first time it runs a shell of an image under one runtime it
//! runs that shell once more, with the same confined command line and the script `:`, and reads
//! the version file that run leaves (a regular file, opened without blocking, at most 256 bytes;
//! anything else makes the probe fail). The probe's first line is the observation's
//! `shell_version`; the probe's file content is what an untouched version file looks like. In the
//! run proper, a version file that is a regular file with exactly that content is listed with
//! [`VERSION_FILE_NORMALISED`] in place of its content hash (the content is the shell's version,
//! which differs between shells by design). Any other state, other content, removed, a link, a
//! FIFO or a directory, is listed as it is, or is absent, so it differs from the normalised
//! record of a shell where the script left the file alone. A probe that fails (timeout, a nonzero
//! exit, no regular file, more than 256 bytes) is [`SandboxError::RunnerFailed`] and one with an
//! empty first line is [`SandboxError::EmptyShellVersion`]; the run is not made. A successful
//! probe is kept for the life of the process, so the cost is one extra container start per
//! (runtime, image, shell), not per run.
//!
//! # Time
//!
//! The process runs at most `timeout`; after a timeout the runner kills it and removes the
//! container (at most 3 s), the output readers get 1 s in all, and the scan of the work directory
//! reads at most [`MAX_SCAN_BYTES`] and stops one second before `timeout + GRACE_SECS`. What the
//! scan did not hash or list is marked ([`Observation::truncated`]). The removal of the work
//! directory itself, after the observation is built, is not timed. The probe is a run of its own,
//! with the same timeout and the same bound, and it is not counted in the bound of the run it
//! precedes.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Seconds beyond `spec.timeout` in which `run` must have returned.
pub const GRACE_SECS: u64 = 5;
/// Smallest allowed timeout, seconds.
pub const MIN_TIMEOUT_SECS: u64 = 1;
/// Largest allowed timeout, seconds.
pub const MAX_TIMEOUT_SECS: u64 = 60;
/// Bytes kept from each of stdout and stderr.
pub const MAX_OUTPUT_BYTES: usize = 65_536;
/// File in the work directory in which the in-image shell wrapper records the shell version.
pub const VERSION_FILE: &str = ".selfplay-version";
/// What the scan records in place of the content hash of an untouched version file (see "Image
/// contract"). It is not all zeros, which means "not hashed", and no known input hashes to it.
pub const VERSION_FILE_NORMALISED: [u8; 32] = [0xFF; 32];
/// File in the work directory that holds the payload of the input case.
pub const INPUT_FILE: &str = "input";
/// Number of arguments of the container command line.
pub const TEMPLATE_LEN: usize = 17;

/// Seconds the runner gives, in all, to remove a container after a timeout and to confirm by
/// listing that it is gone.
const CLEANUP_SECS: u64 = 3;
/// Seconds the runner waits, in all, for the two output readers after the process ended.
const DRAIN_SECS: u64 = 1;
/// Seconds before `timeout + GRACE_SECS` at which the scan of the work directory must have
/// stopped, leaving that margin for removing the work directory.
const SCAN_MARGIN_SECS: u64 = 1;
const POLL: Duration = Duration::from_millis(10);
/// Most entries of the work directory the runner lists.
const MAX_FS_ENTRIES: usize = 1024;
/// Largest file the runner hashes.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Most bytes the runner reads, in all, to hash the files of one work directory.
pub const MAX_SCAN_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_VERSION_BYTES: usize = 256;
/// `O_NONBLOCK` of Linux on the architectures this crate is built for (it differs on mips and
/// sparc, where the flag is left off and the identity check of [`open_regular`] stands alone).
#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "s390x",
        target_arch = "powerpc64"
    )
))]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(not(all(
    target_os = "linux",
    any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "s390x",
        target_arch = "powerpc64"
    )
)))]
const O_NONBLOCK: i32 = 0;

/// Whether an input case is ordinary or built to break unquoted shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum InputKind {
    /// Ordinary input.
    Clean,
    /// Hostile input: spaces, quotes, newlines, `$(...)`, leading-dash file names.
    Adversarial,
}

impl InputKind {
    /// Stable tag used in the receipt encoding.
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Clean => 0,
            Self::Adversarial => 1,
        }
    }
}

/// One named input the runner seeds into the work directory before the script starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputCase {
    /// Unique name.
    pub name: String,
    /// Clean or adversarial.
    pub kind: InputKind,
    /// Bytes written to `/work/input`.
    pub payload: String,
    /// Extra files of the work directory, each holding the payload. Plain names, no `/`.
    pub files: Vec<String>,
}

/// What one container run needs; every field is checked by [`command`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxSpec {
    /// `<name>@sha256:<64 lowercase hex>`.
    pub image: String,
    /// Absolute path of the shell (or its wrapper) inside the image.
    pub shell: String,
    /// Timeout in seconds, 1 to 60. Not a command-line argument: the runner enforces it.
    pub timeout_secs: u64,
    /// Memory limit in MiB, greater than zero.
    pub memory_mb: u64,
    /// Process limit, greater than zero.
    pub pids_limit: u32,
    /// Per-run host directory mounted at `/work`.
    pub work_dir: String,
}

/// Why a sandbox or oracle call refused or failed. A refusal carries no observation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    /// No container runtime on this machine; generated shell is never run on the host.
    #[error("no container runtime (podman or docker) found; refusing to run on the host")]
    NoRuntime,
    /// Timeout outside 1..=60 seconds.
    #[error("invalid timeout {0}s: must be in 1..=60")]
    InvalidTimeout(u64),
    /// Image is not `<name>@sha256:<64 hex>`.
    #[error("invalid image reference: {0}")]
    InvalidImage(String),
    /// Shell is not an absolute path of the allowed characters.
    #[error("invalid shell path: {0}")]
    InvalidShell(String),
    /// Memory limit is zero.
    #[error("invalid memory limit {0} MiB")]
    InvalidMemory(u64),
    /// Process limit is zero.
    #[error("invalid pids limit {0}")]
    InvalidPidsLimit(u32),
    /// Work directory is not an absolute path of the allowed shape.
    #[error("invalid work directory: {0}")]
    InvalidWorkDir(String),
    /// Input case cannot be written to a work directory.
    #[error("invalid input case: {0}")]
    InvalidInput(String),
    /// The runner was handed arguments that are not the confined command line.
    #[error("refused: not the confined command line: {0}")]
    Refused(String),
    /// A run reported no shell version.
    #[error("the {0} run reported an empty shell version")]
    EmptyShellVersion(String),
    /// The runner could not start, wait for or read the run.
    #[error("container runner failed: {0}")]
    RunnerFailed(String),
}

/// A container runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Runtime {
    /// `podman`, preferred.
    Podman,
    /// `docker`.
    Docker,
}

impl Runtime {
    /// File name of the runtime executable.
    #[must_use]
    pub const fn binary(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::Docker => "docker",
        }
    }
}

/// Finds a container runtime executable. Injected so tests do not depend on the machine.
pub trait RuntimeLookup {
    /// Absolute path of the executable `binary`, if present.
    fn find(&self, binary: &str) -> Option<String>;
}

/// Looks in a fixed list of system directories; never reads `PATH`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemLookup;

const SYSTEM_DIRS: [&str; 4] = ["/usr/bin", "/usr/local/bin", "/bin", "/usr/sbin"];

impl RuntimeLookup for SystemLookup {
    fn find(&self, binary: &str) -> Option<String> {
        SYSTEM_DIRS
            .iter()
            .map(|dir| Path::new(dir).join(binary))
            .find(|path| path.is_file())
            .and_then(|path| path.to_str().map(str::to_string))
    }
}

/// The one thing a [`Runner`] receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Runtime kind.
    pub runtime: Runtime,
    /// Absolute path of the runtime executable.
    pub runtime_path: String,
    /// Exactly [`command`] of the spec.
    pub args: Vec<String>,
    /// The script: the container's stdin.
    pub stdin: String,
    /// The input case seeded into the work directory.
    pub input: InputCase,
    /// Timeout in seconds.
    pub timeout_secs: u64,
}

/// Kind of a work-directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FsKind {
    /// Regular file.
    File,
    /// Directory.
    Dir,
    /// Symbolic link (hash of its target text).
    Symlink,
    /// Anything else.
    Other,
}

impl FsKind {
    /// Stable tag used in the receipt encoding.
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::File => 1,
            Self::Dir => 2,
            Self::Symlink => 3,
            Self::Other => 4,
        }
    }
}

/// One path left in the work directory.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FsEntry {
    /// Path relative to the work directory, `/` separated.
    pub path: String,
    /// Kind.
    pub kind: FsKind,
    /// sha256 of the content (zero for directories and other kinds).
    pub sha256: [u8; 32],
}

/// What one container run produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    /// Version the run reported for its shell.
    pub shell_version: String,
    /// Standard output, at most [`MAX_OUTPUT_BYTES`].
    pub stdout: Vec<u8>,
    /// Standard error, at most [`MAX_OUTPUT_BYTES`].
    pub stderr: Vec<u8>,
    /// Exit code; `None` when the run was stopped or killed by a signal.
    pub exit_code: Option<i32>,
    /// The run was still going at the timeout and was stopped.
    pub timed_out: bool,
    /// What was captured is not all of what the run produced: an output stream was cut at
    /// [`MAX_OUTPUT_BYTES`], an output pipe was still open after the run ended, or the scan of the
    /// work directory stopped at its byte budget ([`MAX_SCAN_BYTES`]) or its deadline.
    pub truncated: bool,
    /// Sorted entries left in the work directory, the version file ([`VERSION_FILE`]) included: an
    /// untouched one is listed with [`VERSION_FILE_NORMALISED`] in place of its content hash. A
    /// file the scan did not hash (over 16 MiB, past
    /// the byte budget or past the deadline) is listed with an all-zero `sha256`.
    pub fs_entries: Vec<FsEntry>,
}

pub(crate) mod sealed {
    /// Only this crate can name this trait, so only this crate can implement [`super::Runner`].
    #[allow(unreachable_pub)]
    pub trait Sealed {}
}

/// Starts the one process of a request. Sealed: [`ProductionRunner`] is the only
/// implementation outside the unit tests.
pub trait Runner: sealed::Sealed {
    /// Run `request` and return what it produced.
    ///
    /// # Errors
    /// A refusal or a failure to run; it carries no observation.
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError>;

    /// Run `first`, and, when that run finished whole, run `second` in the work directory the
    /// first run left (see [`run_twice`]). There is deliberately no default that calls
    /// [`Self::execute`] twice: that would give the second run a fresh work directory.
    ///
    /// # Errors
    /// A refusal or a failure of either run; it carries no observation.
    fn execute_twice(
        &self,
        first: &Request,
        second: &Request,
    ) -> Result<DoubleObservation, SandboxError>;
}

// ------------------------------------------------------------------ shapes

fn is_path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-')
}

fn is_image_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'/' | b'-')
}

fn is_hex64(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_positive_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) && text.bytes().any(|b| b != b'0')
}

fn valid_image(image: &str) -> bool {
    let Some((name, digest)) = image.split_once("@sha256:") else {
        return false;
    };
    let first = name.bytes().next();
    first.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && name.bytes().all(is_image_byte)
        && is_hex64(digest)
}

fn valid_shell(shell: &str) -> bool {
    shell
        .strip_prefix('/')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(is_path_byte))
}

/// The last component of an absolute work directory, when the directory has the stated shape.
fn work_base(work: &str) -> Option<&str> {
    let rest = work.strip_prefix('/')?;
    if rest.is_empty() || !rest.bytes().all(is_path_byte) {
        return None;
    }
    let base = work.rsplit('/').next()?;
    base.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric())
        .then_some(base)
}

fn has_dotdot(work: &str) -> bool {
    work.split('/').any(|part| part == "..")
}

/// Build the container command line for `spec`: the fixed template with five values filled in.
///
/// # Errors
/// The first field of `spec` outside its shape (a work directory with a `..` component is
/// outside it, as for the runner); a timeout outside 1..=60 is [`SandboxError::InvalidTimeout`].
#[contract("selfplay-sandbox-v1", equation = "command_is_confined")]
pub fn command(spec: &SandboxSpec) -> Result<Vec<String>, SandboxError> {
    if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&spec.timeout_secs) {
        return Err(SandboxError::InvalidTimeout(spec.timeout_secs));
    }
    if !valid_image(&spec.image) {
        return Err(SandboxError::InvalidImage(spec.image.clone()));
    }
    if !valid_shell(&spec.shell) {
        return Err(SandboxError::InvalidShell(spec.shell.clone()));
    }
    if spec.memory_mb == 0 {
        return Err(SandboxError::InvalidMemory(spec.memory_mb));
    }
    if spec.pids_limit == 0 {
        return Err(SandboxError::InvalidPidsLimit(spec.pids_limit));
    }
    let base = work_base(&spec.work_dir)
        .filter(|_| !has_dotdot(&spec.work_dir))
        .ok_or_else(|| SandboxError::InvalidWorkDir(spec.work_dir.clone()))?;
    Ok(vec![
        "run".to_string(),
        "--rm".to_string(),
        format!("--name=selfplay-{base}"),
        "-i".to_string(),
        "--network=none".to_string(),
        "--read-only".to_string(),
        "--cap-drop=ALL".to_string(),
        "--security-opt=no-new-privileges".to_string(),
        format!("--pids-limit={}", spec.pids_limit),
        format!("--memory={}m", spec.memory_mb),
        "-v".to_string(),
        format!("{}:/work", spec.work_dir),
        "-w".to_string(),
        "/work".to_string(),
        spec.image.clone(),
        spec.shell.clone(),
        "-s".to_string(),
    ])
}

/// The closed form of the confinement: `args` is exactly the template, in order, with the five
/// values in their stated shapes and `--name` matching the last component of the work directory.
/// Any extra, missing, duplicate or reordered argument makes it false. Memory and pids must be
/// greater than zero (zero means unlimited to a runtime).
#[must_use]
pub fn confined(args: &[String]) -> bool {
    if args.len() != TEMPLATE_LEN {
        return false;
    }
    let fixed: [(usize, &str); 11] = [
        (0, "run"),
        (1, "--rm"),
        (3, "-i"),
        (4, "--network=none"),
        (5, "--read-only"),
        (6, "--cap-drop=ALL"),
        (7, "--security-opt=no-new-privileges"),
        (10, "-v"),
        (12, "-w"),
        (13, "/work"),
        (16, "-s"),
    ];
    fixed.iter().all(|(i, text)| args[*i] == *text) && confined_values(args)
}

fn confined_values(args: &[String]) -> bool {
    let work_ok = args[11]
        .strip_suffix(":/work")
        .filter(|work| !has_dotdot(work))
        .and_then(work_base)
        .is_some_and(|base| args[2].strip_prefix("--name=selfplay-") == Some(base));
    work_ok
        && args[8]
            .strip_prefix("--pids-limit=")
            .is_some_and(is_positive_digits)
        && args[9]
            .strip_prefix("--memory=")
            .and_then(|m| m.strip_suffix('m'))
            .is_some_and(is_positive_digits)
        && valid_image(&args[14])
        && valid_shell(&args[15])
}

/// The runtime to use: `podman`, else `docker`.
///
/// # Errors
/// [`SandboxError::NoRuntime`] when neither is found.
pub fn select_runtime(lookup: &dyn RuntimeLookup) -> Result<(Runtime, String), SandboxError> {
    [Runtime::Podman, Runtime::Docker]
        .into_iter()
        .find_map(|rt| lookup.find(rt.binary()).map(|path| (rt, path)))
        .ok_or(SandboxError::NoRuntime)
}

fn cap_output(bytes: &mut Vec<u8>) -> bool {
    let cut = bytes.len() > MAX_OUTPUT_BYTES;
    bytes.truncate(MAX_OUTPUT_BYTES);
    cut
}

/// Run `script` once inside the confined container for `spec` and `input`.
///
/// Without a container runtime this returns [`SandboxError::NoRuntime`] and starts nothing. With
/// one, the runner receives exactly one request whose arguments are [`command`] of `spec`.
///
/// # Errors
/// No runtime, a spec that [`command`] refuses (nothing is started), or a refusal or failure of
/// the runner.
#[contract("selfplay-sandbox-v1", equation = "no_host_fallback")]
#[contract("selfplay-sandbox-v1", equation = "timeout_is_enforced")]
#[contract("selfplay-sandbox-v1", equation = "run_is_confined")]
pub fn run(
    spec: &SandboxSpec,
    script: &str,
    input: &InputCase,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<Observation, SandboxError> {
    let (runtime, runtime_path) = select_runtime(lookup)?;
    let request = request_for(spec, script, input, runtime, &runtime_path)?;
    finish_observation(runner.execute(&request)?)
}

/// The request for one run of `script` in the container for `spec`.
fn request_for(
    spec: &SandboxSpec,
    script: &str,
    input: &InputCase,
    runtime: Runtime,
    runtime_path: &str,
) -> Result<Request, SandboxError> {
    Ok(Request {
        runtime,
        runtime_path: runtime_path.to_string(),
        args: command(spec)?,
        stdin: script.to_string(),
        input: input.clone(),
        timeout_secs: spec.timeout_secs,
    })
}

/// What [`run`] and [`run_twice`] do to each observation a runner returns: cap its output, sort
/// its entries, and refuse a runtime failure ([`refuse_runtime_failure`]).
fn finish_observation(mut obs: Observation) -> Result<Observation, SandboxError> {
    obs.truncated |= cap_output(&mut obs.stdout);
    obs.truncated |= cap_output(&mut obs.stderr);
    obs.fs_entries.sort();
    refuse_runtime_failure(obs)
}

/// What [`run_twice`] returns: a first run in a fresh work directory and, when that run finished
/// whole, a second run of the same script in the directory the first one left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoubleObservation {
    /// The observation of the first run, as [`run`] returns it.
    pub first: Observation,
    /// The second run; `None` when the first run timed out or was cut (no second run was started).
    pub second: Option<Observation>,
}

/// Suffix of the work directory and the container name of the second run.
pub const SECOND_RUN_SUFFIX: &str = "-r2";

/// `spec` with the work directory of the second run: `<work>-r2`. Only the container name and the
/// mount of [`command`] differ from those of `spec`.
#[must_use]
pub fn second_spec(spec: &SandboxSpec) -> SandboxSpec {
    SandboxSpec {
        work_dir: format!("{}{SECOND_RUN_SUFFIX}", spec.work_dir),
        ..spec.clone()
    }
}

/// Exit code of a container runtime's own failure (podman and docker): a name already in use, a
/// daemon that is down, a refused option. The script did not run.
const RUNTIME_FAILURE_EXIT: i32 = 125;

/// Refuse an observation that is the container runtime's own failure and not the script's run.
/// Such a run is identical on all three shells, so it would score as parity. A script that itself
/// exits 125 is refused too: the code cannot tell the two apart, and refusing is the safe side.
///
/// # Errors
/// [`SandboxError::RunnerFailed`] when the exit code is 125.
#[contract("selfplay-sandbox-v1", equation = "runtime_failure_refused")]
fn refuse_runtime_failure(obs: Observation) -> Result<Observation, SandboxError> {
    if obs.exit_code == Some(RUNTIME_FAILURE_EXIT) {
        return Err(SandboxError::RunnerFailed(format!(
            "the container runtime failed (exit {RUNTIME_FAILURE_EXIT}); no observation"
        )));
    }
    Ok(obs)
}

/// Run `script` twice in the confined container for `spec` and `input`: the first run in a fresh
/// work directory, and, when it finished whole, the second run in the directory the first one
/// left. Nothing is seeded again between the two runs, so a script that is not idempotent shows it.
///
/// The runner receives one pair of requests: [`command`] of `spec` and [`command`] of
/// [`second_spec`] of `spec`. Without a container runtime this returns
/// [`SandboxError::NoRuntime`] and starts nothing.
///
/// # Errors
/// As [`run`], for either run; a second run that fails is an error, not a missing observation.
#[contract("selfplay-sandbox-v1", equation = "second_run_same_workdir")]
pub fn run_twice(
    spec: &SandboxSpec,
    script: &str,
    input: &InputCase,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<DoubleObservation, SandboxError> {
    let (runtime, runtime_path) = select_runtime(lookup)?;
    let first = request_for(spec, script, input, runtime, &runtime_path)?;
    let second = request_for(&second_spec(spec), script, input, runtime, &runtime_path)?;
    let both = runner.execute_twice(&first, &second)?;
    Ok(DoubleObservation {
        first: finish_observation(both.first)?,
        second: both.second.map(finish_observation).transpose()?,
    })
}

// ------------------------------------------------------------------ production runner

/// The only code of the self-play modules that starts a process.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProductionRunner;

impl sealed::Sealed for ProductionRunner {}

impl Runner for ProductionRunner {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        execute_with(request, &SYSTEM_DIRS)
    }

    fn execute_twice(
        &self,
        first: &Request,
        second: &Request,
    ) -> Result<DoubleObservation, SandboxError> {
        execute_twice_with(first, second, &SYSTEM_DIRS)
    }
}

/// The production runner with the directories its runtime may be in. [`ProductionRunner`] passes
/// [`SYSTEM_DIRS`]; only the unit tests pass another list, to run a stub runtime.
///
/// The whole call, the run, the reads of its output and the scan of the work directory, is
/// bounded by `timeout + GRACE_SECS` except for the removal of the work directory and, on the
/// first call for a (runtime, image, shell) in the process, the version probe ([`probe_of`]),
/// which is a run of the same kind with its own bound and is not counted in this one.
fn execute_with(request: &Request, runtime_dirs: &[&str]) -> Result<Observation, SandboxError> {
    let plan = Plan::check(request, runtime_dirs)?;
    check_input(&request.input)?;
    let probe = probe_of(request, &plan)?;
    let started = Instant::now();
    let work = WorkDir::create(&plan.work, &request.input)?;
    run_in(request, &plan, &work, &probe, started)
}

/// One run of `request` in the already prepared `work` directory, observed. `started` is when
/// the call it belongs to began: the scan deadline counts from it.
fn run_in(
    request: &Request,
    plan: &Plan,
    work: &WorkDir,
    probe: &Probe,
    started: Instant,
) -> Result<Observation, SandboxError> {
    let finished = launch(request, plan)?;
    let scan_by = started
        + Duration::from_secs(request.timeout_secs + GRACE_SECS)
            .saturating_sub(Duration::from_secs(SCAN_MARGIN_SECS));
    let scanned = work.entries(scan_by, MAX_SCAN_BYTES, Some(probe.file_hash))?;
    Ok(Observation {
        shell_version: probe.version.clone(),
        stdout: finished.stdout,
        stderr: finished.stderr,
        exit_code: finished.exit_code,
        timed_out: finished.timed_out,
        truncated: finished.truncated || scanned.cut,
        fs_entries: scanned.entries,
    })
}

/// Whether the first run of a pair left a work directory a second run can follow: it finished in
/// time and nothing of it was cut.
fn second_due(first: &Observation) -> bool {
    !(first.timed_out || first.truncated)
}

/// Two runs of one script in one work directory, for [`Runner::execute_twice`]. `second` must be
/// exactly [`second_spec`] of the spec of `first` ([`check_pair`]). The first run is
/// [`execute_with`]'s; the work directory is then renamed to the second run's path, not copied
/// and not seeded again, and the same script runs in it. The version probe is the first run's
/// (cached); the second run has its own `timeout + GRACE_SECS`.
fn execute_twice_with(
    first: &Request,
    second: &Request,
    runtime_dirs: &[&str],
) -> Result<DoubleObservation, SandboxError> {
    let plan = Plan::check(first, runtime_dirs)?;
    let plan2 = Plan::check(second, runtime_dirs)?;
    check_pair(first, second, &plan, &plan2)?;
    check_input(&first.input)?;
    let probe = probe_of(first, &plan)?;
    let started = Instant::now();
    let mut work = WorkDir::create(&plan.work, &first.input)?;
    let one = run_in(first, &plan, &work, &probe, started)?;
    if !second_due(&one) {
        return Ok(DoubleObservation {
            first: one,
            second: None,
        });
    }
    work.rename_to(&plan2.work)?;
    let two = run_in(second, &plan2, &work, &probe, Instant::now())?;
    Ok(DoubleObservation {
        first: one,
        second: Some(two),
    })
}

/// `second` is the request of [`second_spec`] for `first`: the same everything except the work
/// directory (`<work>-r2`) and the container name (`selfplay-<base>-r2`) of the template, and the
/// second work directory is not there yet. Checked before anything is created, so a refused
/// pair leaves nothing behind and never touches a directory that is already there.
fn check_pair(
    first: &Request,
    second: &Request,
    plan: &Plan,
    plan2: &Plan,
) -> Result<(), SandboxError> {
    let same_but_the_two = first.args.len() == second.args.len()
        && (0..first.args.len()).all(|i| i == 2 || i == 11 || first.args[i] == second.args[i]);
    let derived = plan2.work.to_str()
        == Some(&format!("{}{SECOND_RUN_SUFFIX}", plan.work.display()))
        && plan2.name == format!("{}{SECOND_RUN_SUFFIX}", plan.name);
    let same_request = first.runtime == second.runtime
        && first.runtime_path == second.runtime_path
        && first.stdin == second.stdin
        && first.input == second.input
        && first.timeout_secs == second.timeout_secs;
    if !(same_but_the_two && derived && same_request) {
        return Err(SandboxError::Refused(second.args.join(" ")));
    }
    match std::fs::symlink_metadata(&plan2.work) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(SandboxError::Refused(format!(
            "{} exists",
            plan2.work.display()
        ))),
    }
}

/// The script of the version probe: it does nothing, so the version file its run leaves is the
/// one the shell's own wrapper wrote.
const PROBE_SCRIPT: &str = ":\n";

/// What a run of the probe script left in the version file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Probe {
    /// First line, trimmed; never empty.
    version: String,
    /// sha256 of the whole file (at most [`MAX_VERSION_BYTES`] bytes).
    file_hash: [u8; 32],
}

/// Probes are kept for the life of the process, per (runtime path, image, shell). An image is
/// named by digest, so what its wrapper writes does not change; only a success is kept.
static PROBES: Mutex<BTreeMap<(String, String, String), Probe>> = Mutex::new(BTreeMap::new());

/// The probe of the shell of `request`: from the cache, or by running the probe once.
fn probe_of(request: &Request, plan: &Plan) -> Result<Probe, SandboxError> {
    let key = (
        request.runtime_path.clone(),
        request.args[14].clone(),
        request.args[15].clone(),
    );
    let cached = PROBES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned();
    if let Some(probe) = cached {
        return Ok(probe);
    }
    let probe = run_probe(request, plan)?;
    PROBES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, probe.clone());
    Ok(probe)
}

/// One script-free run of the shell of `request` (the same confined command line, `:` on stdin, an
/// empty input case, the same timeout) and the version file it leaves. Only such a run knows what
/// the shell's wrapper wrote, since a script can change the file afterwards.
///
/// # Errors
/// [`SandboxError::RunnerFailed`] when the probe times out, does not exit 0, or leaves a version
/// file that is not a regular file of at most 256 bytes; [`SandboxError::EmptyShellVersion`] when
/// its first line is empty. A run is never scored against a version nobody could learn.
fn run_probe(request: &Request, plan: &Plan) -> Result<Probe, SandboxError> {
    let shell = request.args[15].clone();
    let fail = |why: &str| SandboxError::RunnerFailed(format!("version probe of {shell}: {why}"));
    let probe_request = Request {
        stdin: PROBE_SCRIPT.to_string(),
        input: InputCase {
            name: "probe".to_string(),
            kind: InputKind::Clean,
            payload: String::new(),
            files: Vec::new(),
        },
        ..request.clone()
    };
    let work = WorkDir::create(&plan.work, &probe_request.input)?;
    let finished = launch(&probe_request, plan)?;
    if finished.timed_out || finished.exit_code != Some(0) {
        return Err(fail("the run did not exit 0 in time"));
    }
    let raw = work
        .version_bytes(MAX_VERSION_BYTES + 1)
        .ok_or_else(|| fail("no regular version file"))?;
    if raw.len() > MAX_VERSION_BYTES {
        return Err(fail("the version file is over 256 bytes"));
    }
    let version = first_line(&raw);
    if version.is_empty() {
        return Err(SandboxError::EmptyShellVersion(shell));
    }
    Ok(Probe {
        version,
        file_hash: sha256_of(&raw),
    })
}

/// The first line of `bytes`, trimmed.
fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// A request that passed the runner's checks.
struct Plan {
    work: PathBuf,
    name: String,
}

/// The runtime is `<dir>/<binary>` for a `dir` of `runtime_dirs`, spelled exactly so (no `..`,
/// no doubled or trailing `/`).
fn runtime_path_ok(path: &str, runtime: Runtime, runtime_dirs: &[&str]) -> bool {
    runtime_dirs.iter().any(|dir| {
        path.strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix('/'))
            == Some(runtime.binary())
    })
}

impl Plan {
    fn check(request: &Request, runtime_dirs: &[&str]) -> Result<Self, SandboxError> {
        if !confined(&request.args) {
            return Err(SandboxError::Refused(request.args.join(" ")));
        }
        if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&request.timeout_secs) {
            return Err(SandboxError::InvalidTimeout(request.timeout_secs));
        }
        if !runtime_path_ok(&request.runtime_path, request.runtime, runtime_dirs) {
            return Err(SandboxError::Refused(request.runtime_path.clone()));
        }
        let work = request.args[11]
            .strip_suffix(":/work")
            // Defence in depth: `confined` above already refuses a `..` component.
            .filter(|w| !has_dotdot(w))
            .ok_or_else(|| SandboxError::InvalidWorkDir(request.args[11].clone()))?;
        let name = request.args[2]
            .strip_prefix("--name=")
            .ok_or_else(|| SandboxError::Refused(request.args[2].clone()))?;
        Ok(Self {
            work: PathBuf::from(work),
            name: name.to_string(),
        })
    }
}

/// The per-run work directory. The runner creates it (it must not exist) and removes it.
struct WorkDir {
    path: PathBuf,
}

fn set_mode(path: &Path, mode: u32) -> Result<(), SandboxError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|e| SandboxError::RunnerFailed(format!("mode of {}: {e}", path.display())))
}

impl WorkDir {
    fn create(path: &Path, input: &InputCase) -> Result<Self, SandboxError> {
        check_input(input)?;
        std::fs::create_dir(path)
            .map_err(|e| SandboxError::RunnerFailed(format!("work directory: {e}")))?;
        let dir = Self {
            path: path.to_path_buf(),
        };
        // The container user has no capability to override file permissions (--cap-drop=ALL), so
        // a directory only its host owner may write would be read-only to the script. The work
        // directory is throwaway and holds only the case's own bytes; its mode is set outright,
        // not left to the umask.
        set_mode(path, 0o777)?;
        dir.seed(input)?;
        Ok(dir)
    }

    /// Move the directory to `to`, which must not exist (`rename` would replace an existing empty
    /// directory, so this looks first). The directory is then the one at `to`, which `Drop`
    /// removes. On an error it stays where it was and `Drop` removes it there; `to` is never
    /// touched.
    fn rename_to(&mut self, to: &Path) -> Result<(), SandboxError> {
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(SandboxError::Refused(format!("{} exists", to.display())));
        }
        std::fs::rename(&self.path, to)
            .map_err(|e| SandboxError::RunnerFailed(format!("second work directory: {e}")))?;
        self.path = to.to_path_buf();
        Ok(())
    }

    fn seed(&self, input: &InputCase) -> Result<(), SandboxError> {
        let write = |name: &str| {
            let file = self.path.join(name);
            std::fs::write(&file, input.payload.as_bytes())
                .map_err(|e| SandboxError::RunnerFailed(format!("seed {name}: {e}")))?;
            set_mode(&file, 0o666)
        };
        write(INPUT_FILE)?;
        input.files.iter().try_for_each(|name| write(name))
    }

    /// The first `limit` bytes of the version file, or `None` when it is not a regular file. A
    /// script can replace that file, so only a regular file is read ([`open_regular`]): a symlink,
    /// a FIFO, a device, a directory or a missing file gives `None`, and a FIFO does not block.
    fn version_bytes(&self, limit: usize) -> Option<Vec<u8>> {
        let (file, _) = open_regular(&self.path.join(VERSION_FILE))?;
        let mut text = Vec::new();
        file.take(limit as u64).read_to_end(&mut text).ok()?;
        Some(text)
    }

    /// The first line of the version file, from at most [`MAX_VERSION_BYTES`] bytes; empty when
    /// [`Self::version_bytes`] has nothing.
    #[cfg(test)]
    fn version(&self) -> String {
        first_line(&self.version_bytes(MAX_VERSION_BYTES).unwrap_or_default())
    }

    fn entries(
        &self,
        deadline: Instant,
        budget: u64,
        version_hash: Option<[u8; 32]>,
    ) -> Result<Scan, SandboxError> {
        let mut scan = Scan::new(deadline, budget);
        scan.version_hash = version_hash;
        scan.dir(&self.path, "", 0)?;
        scan.entries.sort();
        Ok(scan)
    }
}

/// Open `path` for reading only if it is a regular file, never blocking and never through a
/// symlink. `path` is first looked at without following links; the file is opened with
/// `O_NONBLOCK` (a FIFO opens at once and is then refused); and what was opened must be the very
/// file that was looked at (same device and inode, still a regular file), so a link put in its
/// place between the two steps is refused too.
fn open_regular(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let before = std::fs::symlink_metadata(path).ok()?;
    if !before.file_type().is_file() {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
        .ok()?;
    let after = file.metadata().ok()?;
    (after.file_type().is_file() && after.dev() == before.dev() && after.ino() == before.ino())
        .then_some((file, after))
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        // Best effort; the directory was created by this runner for this run.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Every extra file of `input` has a plain name.
fn check_input(input: &InputCase) -> Result<(), SandboxError> {
    match input.files.iter().find(|name| !plain_name(name)) {
        Some(bad) => Err(SandboxError::InvalidInput(bad.clone())),
        None => Ok(()),
    }
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name != INPUT_FILE
        && name != VERSION_FILE
        && !name.contains(['/', '\0'])
}

/// What the scan of a work directory found, and whether it had to stop short.
struct Scan {
    entries: Vec<FsEntry>,
    /// Some file was left unhashed, or the scan stopped before it had listed everything.
    cut: bool,
    bytes_left: u64,
    deadline: Instant,
    /// sha256 of the version file as the shell's own wrapper wrote it (see [`Probe`]). A regular
    /// file of that name at the top of the work directory with this content hash is recorded with
    /// [`VERSION_FILE_NORMALISED`]; anything else is recorded as what it is.
    version_hash: Option<[u8; 32]>,
}

impl Scan {
    fn new(deadline: Instant, budget: u64) -> Self {
        Self {
            entries: Vec::new(),
            cut: false,
            bytes_left: budget,
            deadline,
            version_hash: None,
        }
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    /// Lists `dir`, names in sorted order so that what a spent budget or deadline leaves unread
    /// does not depend on the order the file system returns them in.
    fn dir(&mut self, dir: &Path, prefix: &str, depth: usize) -> Result<(), SandboxError> {
        if depth > MAX_DEPTH {
            return Err(SandboxError::RunnerFailed("work directory too deep".into()));
        }
        for os_name in sorted_names(dir)? {
            let name = os_name.to_string_lossy().into_owned();
            if self.expired() {
                self.cut = true;
                return Ok(());
            }
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            self.visit(&dir.join(&os_name), rel, depth)?;
        }
        Ok(())
    }

    /// Lists one entry and, for a directory, the entries below it.
    fn visit(&mut self, path: &Path, rel: String, depth: usize) -> Result<(), SandboxError> {
        let mut entry = self.describe(path, rel.clone())?;
        self.normalise_version(&mut entry);
        let is_dir = entry.kind == FsKind::Dir;
        self.entries.push(entry);
        if self.entries.len() > MAX_FS_ENTRIES {
            return Err(SandboxError::RunnerFailed("too many files".into()));
        }
        if is_dir {
            self.dir(path, &rel, depth + 1)?;
        }
        Ok(())
    }

    /// An untouched version file is the same in every shell except for its content, which is that
    /// shell's version, so its content hash is replaced by a constant. Whatever a script does to
    /// the file (other content, removal, a link, a FIFO, a directory) leaves it unlike that.
    fn normalise_version(&self, entry: &mut FsEntry) {
        if entry.path == VERSION_FILE
            && entry.kind == FsKind::File
            && Some(entry.sha256) == self.version_hash
        {
            entry.sha256 = VERSION_FILE_NORMALISED;
        }
    }

    fn describe(&mut self, path: &Path, rel: String) -> Result<FsEntry, SandboxError> {
        let fail = |e: std::io::Error| SandboxError::RunnerFailed(format!("scan {rel}: {e}"));
        let meta = std::fs::symlink_metadata(path).map_err(fail)?;
        let kind_type = meta.file_type();
        let (kind, sha256) = if kind_type.is_symlink() {
            let target = std::fs::read_link(path).map_err(fail)?;
            (
                FsKind::Symlink,
                sha256_of(target.to_string_lossy().as_bytes()),
            )
        } else if kind_type.is_dir() {
            (FsKind::Dir, [0; 32])
        } else if kind_type.is_file() {
            (FsKind::File, self.hash_file(path, meta.len()))
        } else {
            (FsKind::Other, [0; 32])
        };
        Ok(FsEntry {
            path: rel,
            kind,
            sha256,
        })
    }

    /// The sha256 of a regular file of `len` bytes, or all zeros (and `cut`) when the file is
    /// over [`MAX_FILE_BYTES`], does not fit in what is left of the byte budget, cannot be opened
    /// as the regular file it was, or is not read before the deadline.
    fn hash_file(&mut self, path: &Path, len: u64) -> [u8; 32] {
        const UNHASHED: [u8; 32] = [0; 32];
        if len > MAX_FILE_BYTES || len > self.bytes_left {
            self.cut = true;
            return UNHASHED;
        }
        let Some((mut file, _)) = open_regular(path) else {
            self.cut = true;
            return UNHASHED;
        };
        let mut hasher = Sha256::new();
        let mut buf = vec![0_u8; 64 * 1024];
        let mut read = 0_u64;
        loop {
            if self.expired() {
                self.cut = true;
                return UNHASHED;
            }
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    read += n as u64;
                    if read > len {
                        // It grew after it was listed: not the file that was measured.
                        self.cut = true;
                        return UNHASHED;
                    }
                    hasher.update(&buf[..n]);
                }
                Err(_) => {
                    self.cut = true;
                    return UNHASHED;
                }
            }
        }
        self.bytes_left -= read.min(self.bytes_left);
        hasher.finalize().into()
    }
}

/// The names in `dir`, sorted; more than [`MAX_FS_ENTRIES`] of them is an error.
fn sorted_names(dir: &Path) -> Result<Vec<std::ffi::OsString>, SandboxError> {
    let fail = |e: std::io::Error| SandboxError::RunnerFailed(format!("scan: {e}"));
    let mut names = Vec::new();
    for item in std::fs::read_dir(dir).map_err(fail)? {
        names.push(item.map_err(fail)?.file_name());
        if names.len() > MAX_FS_ENTRIES {
            return Err(SandboxError::RunnerFailed("too many files".into()));
        }
    }
    names.sort();
    Ok(names)
}

fn sha256_of(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// What the process of one request left behind.
struct Finished {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit_code: Option<i32>,
    timed_out: bool,
    truncated: bool,
}

fn launch(request: &Request, plan: &Plan) -> Result<Finished, SandboxError> {
    let mut child = Command::new(&request.runtime_path)
        .args(&request.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| SandboxError::RunnerFailed(format!("start: {e}")))?;
    let writer = feed(child.stdin.take(), request.stdin.clone());
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let waited = wait_until(&mut child, Duration::from_secs(request.timeout_secs));
    // A run that did not end by itself is stopped: at its timeout, and also when asking for
    // its state failed, so that no error path leaves the container running.
    let mut removal = Ok(());
    if !matches!(waited, Ok((_, false))) {
        let _ = child.kill();
        // One deadline for removing the container, confirming it is gone and reaping the killed
        // process.
        let cleanup_by = Instant::now() + Duration::from_secs(CLEANUP_SECS);
        removal = remove_container(
            request.runtime,
            &request.runtime_path,
            &plan.name,
            cleanup_by,
        );
        reap_by(&mut child, cleanup_by);
    }
    let (status, timed_out) = waited?;
    // A container that could not be confirmed removed is an error, not a timed-out observation.
    removal?;
    // One deadline for the script writer and both readers, so that waiting for them costs
    // DRAIN_SECS in all. A writer still blocked then (a process of the run holds the pipe
    // without reading it) is left behind; it ends when that pipe closes.
    let drain_by = Instant::now() + Duration::from_secs(DRAIN_SECS);
    let _ = writer.recv_timeout(drain_by.saturating_duration_since(Instant::now()));
    let (stdout, out_cut) = collect(&out, drain_by);
    let (stderr, err_cut) = collect(&err, drain_by);
    Ok(Finished {
        stdout,
        stderr,
        exit_code: status.and_then(|s| s.code()),
        timed_out,
        truncated: out_cut || err_cut,
    })
}

/// Writes the script to the run on its own thread; the receiver gets one message when the
/// write has ended, so the caller can wait for it with a bound.
fn feed(stdin: Option<std::process::ChildStdin>, script: String) -> Receiver<()> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        if let Some(mut pipe) = stdin {
            // A run that exits early closes the pipe; the write error is the expected outcome.
            let _ = pipe.write_all(script.as_bytes());
        }
        let _ = tx.send(());
    });
    rx
}

/// Polls for the exit of a killed process until `deadline`, never blocking past it.
fn reap_by(child: &mut Child, deadline: Instant) {
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        thread::sleep(POLL);
    }
}

fn drain<R: Read + Send + 'static>(reader: Option<R>) -> Receiver<(Vec<u8>, bool)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut cut = false;
        if let Some(mut pipe) = reader {
            let mut buf = [0_u8; 8192];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let room = MAX_OUTPUT_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
                cut |= n > room;
            }
        }
        let _ = tx.send((kept, cut));
    });
    rx
}

/// What a reader sent by `deadline`. A pipe still open then (a process of the run holds it) gives
/// no output and `truncated`: the output was lost, which the observation must say.
fn collect(rx: &Receiver<(Vec<u8>, bool)>, deadline: Instant) -> (Vec<u8>, bool) {
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| (Vec::new(), true))
}

fn wait_until(
    child: &mut Child,
    timeout: Duration,
) -> Result<(Option<ExitStatus>, bool), SandboxError> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((Some(status), false)),
            Ok(None) if Instant::now() >= deadline => return Ok((None, true)),
            Ok(None) => thread::sleep(POLL),
            Err(e) => return Err(SandboxError::RunnerFailed(format!("wait: {e}"))),
        }
    }
}

/// Arguments of the runtime's own command that removes a container, running or not.
///
/// Docker kills the container at once and has no stop timeout for `rm -f` (measured: 0.2 s for a
/// container that ignores SIGTERM, Docker 29.8.1). Podman waits its stop timeout unless told 0
/// (from its documentation; Podman is not installed here, so this is not measured).
fn removal_args(runtime: Runtime, name: &str) -> Vec<String> {
    let mut args = vec!["rm".to_string(), "-f".to_string()];
    if runtime == Runtime::Podman {
        args.extend(["--time".to_string(), "0".to_string()]);
    }
    args.push(name.to_string());
    args
}

/// Arguments of the runtime's own command that lists the names of the containers matching
/// `name`, stopped ones too. The match is a substring match, so callers compare whole lines.
fn listing_args(name: &str) -> Vec<String> {
    ["ps", "-a", "--filter"]
        .iter()
        .map(ToString::to_string)
        .chain([format!("name={name}")])
        .chain(["--format", "{{.Names}}"].iter().map(ToString::to_string))
        .collect()
}

/// What a bounded helper process left: its exit status (`None` if it was still running at its
/// deadline and was killed) and what it wrote to stdout.
struct Bounded {
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    cut: bool,
}

/// Runs `path args` with no input and no stderr, and waits for it until `deadline` and no
/// longer. One still running then is killed and checked once without blocking; if the kill has
/// not taken effect yet, its process entry stays until this process ends.
fn run_bounded(path: &str, args: &[String], deadline: Instant) -> std::io::Result<Bounded> {
    let mut child = Command::new(path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let out = drain(child.stdout.take());
    reap_by(&mut child, deadline);
    let status = child.try_wait()?;
    if status.is_none() {
        let _ = child.kill();
        let _ = child.try_wait();
        return Ok(Bounded {
            status,
            stdout: Vec::new(),
            cut: true,
        });
    }
    let (stdout, cut) = collect(&out, deadline);
    Ok(Bounded {
        status,
        stdout,
        cut,
    })
}

/// Whether the runtime lists no container named exactly `name`; why not, if that cannot be said.
///
/// A listing that cannot be read (not started, cut, still running, failed, output lost) says
/// nothing about the container, so it is an error and never "absent".
fn container_absent(runtime_path: &str, name: &str, deadline: Instant) -> Result<bool, String> {
    let listed = run_bounded(runtime_path, &listing_args(name), deadline)
        .map_err(|e| format!("the listing did not start: {e}"))?;
    match listed.status {
        None => Err("the listing did not end by the deadline".to_string()),
        Some(status) if !status.success() => Err(format!("the listing failed: {status}")),
        Some(_) if listed.cut => Err("the listing was cut".to_string()),
        Some(_) => Ok(!String::from_utf8_lossy(&listed.stdout)
            .lines()
            .any(|line| line.trim() == name)),
    }
}

/// Removes the container `name` with the runtime's own command (never a script) and confirms by
/// the runtime's own listing that it is gone, all by `deadline` and no later.
///
/// The exit code of `rm -f` is not trusted: Docker 29.8.1 exits 0 for a container that is not
/// there (measured), Podman is expected to exit non-zero (not measured), and `--rm` may have
/// removed the container first. Only the listing decides. A removal that cannot be confirmed is
/// an error, so that a run never reports a container it left behind as a normal observation.
fn remove_container(
    runtime: Runtime,
    runtime_path: &str,
    name: &str,
    deadline: Instant,
) -> Result<(), SandboxError> {
    let unconfirmed = |why: &str| {
        SandboxError::RunnerFailed(format!("container {name} not confirmed removed: {why}"))
    };
    // An `rm` that did not start or exited non-zero is followed by the listing, which decides;
    // one that is still running at the deadline is killed and is an error.
    match run_bounded(runtime_path, &removal_args(runtime, name), deadline) {
        Ok(Bounded { status: None, .. }) => {
            return Err(unconfirmed("the removal did not end by the deadline"));
        }
        Ok(_) | Err(_) => {}
    }
    loop {
        let why = match container_absent(runtime_path, name, deadline) {
            Ok(true) => return Ok(()),
            Ok(false) => "the runtime still lists it".to_string(),
            Err(why) => why,
        };
        if Instant::now() >= deadline {
            return Err(unconfirmed(&why));
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
#[path = "selfplay_sandbox_tests.rs"]
mod tests;
