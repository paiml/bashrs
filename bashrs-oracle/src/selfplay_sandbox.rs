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
//!    container runtime (`podman` or `docker`) with those arguments, plus the runtime's
//!    own `rm -f <name>` to remove a container that passed its timeout.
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
//! `ash` for busybox included. The runner reads that file after the run and leaves it out
//! of the filesystem listing. A run whose version file is missing reports an empty version,
//! which the oracle refuses.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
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
/// File in the work directory that holds the payload of the input case.
pub const INPUT_FILE: &str = "input";
/// Number of arguments of the container command line.
pub const TEMPLATE_LEN: usize = 17;

/// Seconds the runner gives `rm -f <name>` after a timeout.
const CLEANUP_SECS: u64 = 3;
/// Seconds the runner waits for the output readers after the process ended.
const DRAIN_SECS: u64 = 1;
const POLL: Duration = Duration::from_millis(10);
/// Most entries of the work directory the runner lists.
const MAX_FS_ENTRIES: usize = 1024;
/// Largest file the runner hashes.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_VERSION_BYTES: usize = 256;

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
    /// An output stream was cut at [`MAX_OUTPUT_BYTES`].
    pub truncated: bool,
    /// Sorted entries left in the work directory.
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

/// Build the container command line for `spec`: the fixed template with five values filled in.
///
/// # Errors
/// The first field of `spec` outside its shape; a timeout outside 1..=60 is
/// [`SandboxError::InvalidTimeout`].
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
    let args = command(spec)?;
    let request = Request {
        runtime,
        runtime_path,
        args,
        stdin: script.to_string(),
        input: input.clone(),
        timeout_secs: spec.timeout_secs,
    };
    let mut obs = runner.execute(&request)?;
    obs.truncated |= cap_output(&mut obs.stdout);
    obs.truncated |= cap_output(&mut obs.stderr);
    obs.fs_entries.sort();
    Ok(obs)
}

// ------------------------------------------------------------------ production runner

/// The only code of the self-play modules that starts a process.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProductionRunner;

impl sealed::Sealed for ProductionRunner {}

impl Runner for ProductionRunner {
    fn execute(&self, request: &Request) -> Result<Observation, SandboxError> {
        let plan = Plan::check(request)?;
        let work = WorkDir::create(&plan.work, &request.input)?;
        let finished = launch(request, &plan)?;
        let shell_version = work.version();
        let fs_entries = work.entries()?;
        Ok(Observation {
            shell_version,
            stdout: finished.stdout,
            stderr: finished.stderr,
            exit_code: finished.exit_code,
            timed_out: finished.timed_out,
            truncated: finished.truncated,
            fs_entries,
        })
    }
}

/// A request that passed the runner's checks.
struct Plan {
    work: PathBuf,
    name: String,
}

impl Plan {
    fn check(request: &Request) -> Result<Self, SandboxError> {
        if !confined(&request.args) {
            return Err(SandboxError::Refused(request.args.join(" ")));
        }
        if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&request.timeout_secs) {
            return Err(SandboxError::InvalidTimeout(request.timeout_secs));
        }
        let program = Path::new(&request.runtime_path);
        let named = program
            .file_name()
            .is_some_and(|n| n == request.runtime.binary());
        if !program.is_absolute() || !named {
            return Err(SandboxError::Refused(request.runtime_path.clone()));
        }
        let work = request.args[11]
            .strip_suffix(":/work")
            .filter(|w| !w.split('/').any(|part| part == ".."))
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
        for name in &input.files {
            if !plain_name(name) {
                return Err(SandboxError::InvalidInput(name.clone()));
            }
        }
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

    fn version(&self) -> String {
        let text = std::fs::read(self.path.join(VERSION_FILE)).unwrap_or_default();
        let text = &text[..text.len().min(MAX_VERSION_BYTES)];
        String::from_utf8_lossy(text)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string()
    }

    fn entries(&self) -> Result<Vec<FsEntry>, SandboxError> {
        let mut out = Vec::new();
        scan(&self.path, "", 0, &mut out)?;
        out.sort();
        Ok(out)
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        // Best effort; the directory was created by this runner for this run.
        let _ = std::fs::remove_dir_all(&self.path);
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

fn scan(
    dir: &Path,
    prefix: &str,
    depth: usize,
    out: &mut Vec<FsEntry>,
) -> Result<(), SandboxError> {
    if depth > MAX_DEPTH {
        return Err(SandboxError::RunnerFailed("work directory too deep".into()));
    }
    let fail = |e: std::io::Error| SandboxError::RunnerFailed(format!("scan: {e}"));
    for item in std::fs::read_dir(dir).map_err(fail)? {
        let item = item.map_err(fail)?;
        let name = item.file_name().to_string_lossy().into_owned();
        if depth == 0 && name == VERSION_FILE {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let entry = describe(&item.path(), rel.clone())?;
        let is_dir = entry.kind == FsKind::Dir;
        out.push(entry);
        if out.len() > MAX_FS_ENTRIES {
            return Err(SandboxError::RunnerFailed("too many files".into()));
        }
        if is_dir {
            scan(&item.path(), &rel, depth + 1, out)?;
        }
    }
    Ok(())
}

fn describe(path: &Path, rel: String) -> Result<FsEntry, SandboxError> {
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
        if meta.len() > MAX_FILE_BYTES {
            return Err(SandboxError::RunnerFailed(format!("{rel}: file too large")));
        }
        let bytes = std::fs::read(path).map_err(fail)?;
        (FsKind::File, sha256_of(&bytes))
    } else {
        (FsKind::Other, [0; 32])
    };
    Ok(FsEntry {
        path: rel,
        kind,
        sha256,
    })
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
    let (status, timed_out) = wait_until(&mut child, Duration::from_secs(request.timeout_secs))?;
    if timed_out {
        let _ = child.kill();
        remove_container(&request.runtime_path, &plan.name);
        let _ = child.wait();
    }
    let _ = writer.join();
    let (stdout, out_cut) = collect(&out);
    let (stderr, err_cut) = collect(&err);
    Ok(Finished {
        stdout,
        stderr,
        exit_code: status.and_then(|s| s.code()),
        timed_out,
        truncated: out_cut || err_cut,
    })
}

fn feed(stdin: Option<std::process::ChildStdin>, script: String) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        if let Some(mut pipe) = stdin {
            // A run that exits early closes the pipe; the write error is the expected outcome.
            let _ = pipe.write_all(script.as_bytes());
        }
    })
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

fn collect(rx: &Receiver<(Vec<u8>, bool)>) -> (Vec<u8>, bool) {
    rx.recv_timeout(Duration::from_secs(DRAIN_SECS))
        .unwrap_or_default()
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

/// `<runtime> rm -f <name>`: the runtime's own command, never a script.
fn remove_container(runtime_path: &str, name: &str) {
    let spawned = Command::new(runtime_path)
        .args(["rm", "-f", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut rm) = spawned else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(CLEANUP_SECS);
    while Instant::now() < deadline {
        if !matches!(rm.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(POLL);
    }
    let _ = rm.kill();
    let _ = rm.wait();
}

#[cfg(test)]
#[path = "selfplay_sandbox_tests.rs"]
mod tests;
