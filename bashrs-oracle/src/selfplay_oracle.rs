//! Multi-shell oracle for self-play (GH-1268).
//!
//! Contract: `contracts/selfplay-oracle-v1.yaml`.
//!
//! One script is run under `dash`, `bash --posix` and `busybox ash` (and `zsh`, for information
//! only), once per case of a fixed input set that holds clean and adversarial inputs. The
//! behaviour of each run (stdout, stderr, exit code, the files left in the work directory) is
//! sealed in a receipt. Parity compares stdout, exit code and filesystem state of the three
//! parity shells; stderr and the shell version are recorded, not compared.
//!
//! This module starts no process. Every run goes through
//! [`crate::selfplay_sandbox::run`], which refuses without a container runtime and otherwise
//! hands a sealed [`Runner`] one request with the confined command line.
//!
//! The script reads its input from files in its work directory: the payload in `input` and, for
//! the leading-dash case, the files named by [`InputCase::files`].

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::selfplay_reward::{
    Behaviour, CaseId, CaseKind, CaseReceipt, EntryKind, FsEntry as RewardFsEntry, ParityShell,
    ShellRun,
};
use crate::selfplay_sandbox::{
    self as sandbox, FsEntry, FsKind, Observation, Runner, RuntimeLookup, SandboxError, SandboxSpec,
};
pub use crate::selfplay_sandbox::{InputCase, InputKind};

/// A shell the oracle runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Shell {
    /// `dash`.
    Dash,
    /// `bash --posix`.
    BashPosix,
    /// `busybox ash`.
    BusyboxAsh,
    /// `zsh`: information only, never read by parity.
    Zsh,
}

impl Shell {
    /// The shells whose agreement is parity.
    pub const PARITY: [Self; 3] = [Self::Dash, Self::BashPosix, Self::BusyboxAsh];

    /// Stable name used in receipts.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Dash => "dash",
            Self::BashPosix => "bash-posix",
            Self::BusyboxAsh => "busybox-ash",
            Self::Zsh => "zsh",
        }
    }

    /// The executable of the image that starts this shell reading its script from stdin.
    /// See the image contract in `selfplay_sandbox`.
    #[must_use]
    pub const fn image_path(self) -> &'static str {
        match self {
            Self::Dash => "/opt/selfplay/dash",
            Self::BashPosix => "/opt/selfplay/bash-posix",
            Self::BusyboxAsh => "/opt/selfplay/busybox-ash",
            Self::Zsh => "/opt/selfplay/zsh",
        }
    }
}

/// Where and how the oracle runs: everything of a [`SandboxSpec`] except the shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleSpec {
    /// `<name>@sha256:<64 hex>`.
    pub image: String,
    /// Per-run host directory; every shell's run starts from it empty.
    pub work_dir: String,
    /// Timeout of each run, 1 to 60 seconds.
    pub timeout_secs: u64,
    /// Memory limit in MiB.
    pub memory_mb: u64,
    /// Process limit.
    pub pids_limit: u32,
    /// Also run `zsh`, for information.
    pub include_zsh: bool,
}

impl OracleSpec {
    /// This spec with `shell`.
    #[must_use]
    pub fn sandbox_spec(&self, shell: Shell) -> SandboxSpec {
        SandboxSpec {
            image: self.image.clone(),
            shell: shell.image_path().to_string(),
            timeout_secs: self.timeout_secs,
            memory_mb: self.memory_mb,
            pids_limit: self.pids_limit,
            work_dir: self.work_dir.clone(),
        }
    }

    /// The shells of one oracle call, in run order.
    #[must_use]
    pub fn shells(&self) -> Vec<Shell> {
        let mut shells = Shell::PARITY.to_vec();
        if self.include_zsh {
            shells.push(Shell::Zsh);
        }
        shells
    }
}

/// What one shell did on one input case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellObservation {
    /// The shell.
    pub shell: Shell,
    /// The version the run reported; never empty in a receipt of [`run_oracle`].
    pub shell_version: String,
    /// Standard output.
    pub stdout: Vec<u8>,
    /// Standard error: recorded, not compared.
    pub stderr: Vec<u8>,
    /// Exit code; `None` when stopped or killed.
    pub exit_code: Option<i32>,
    /// The run passed its timeout.
    pub timed_out: bool,
    /// What was captured is not everything the run produced: an output stream was cut at the
    /// sandbox's output cap, or the scan of the work directory was cut (see
    /// [`Observation::truncated`]). Parity needs it false.
    pub truncated: bool,
    /// What the run left in the work directory.
    pub fs_entries: Vec<FsEntry>,
    /// The second run of the same script in the work directory the first run left, when there
    /// was one ([`run_oracle_twice`]); `None` for a one-run receipt, and for a first run that timed
    /// out or was cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<Observation>,
}

impl ShellObservation {
    fn new(shell: Shell, obs: Observation) -> Self {
        Self::new_pair(shell, obs, None)
    }

    /// The observation of `shell` for a first run and, when there was one, its second run.
    fn new_pair(shell: Shell, obs: Observation, second: Option<Observation>) -> Self {
        Self {
            shell,
            shell_version: obs.shell_version,
            stdout: obs.stdout,
            stderr: obs.stderr,
            exit_code: obs.exit_code,
            timed_out: obs.timed_out,
            truncated: obs.truncated,
            fs_entries: obs.fs_entries,
            second,
        }
    }

    /// The first run as the sandbox reported it.
    fn first(&self) -> Observation {
        Observation {
            shell_version: self.shell_version.clone(),
            stdout: self.stdout.clone(),
            stderr: self.stderr.clone(),
            exit_code: self.exit_code,
            timed_out: self.timed_out,
            truncated: self.truncated,
            fs_entries: self.fs_entries.clone(),
        }
    }
}

/// The observations of one input case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleReceipt {
    /// Name of the input case.
    pub input_name: String,
    /// Kind of the input case.
    pub input_kind: InputKind,
    /// Whether this receipt is that of [`run_oracle_twice`] (a second run was asked for), also when no
    /// shell has a second observation. It is in the hash, so a one-run and a two-run receipt never
    /// hash alike.
    #[serde(default)]
    pub two_run: bool,
    /// One observation per shell that ran.
    pub observations: Vec<ShellObservation>,
}

/// A class of hostile input the fixed set must cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A space.
    Space,
    /// A single quote.
    SingleQuote,
    /// A double quote.
    DoubleQuote,
    /// A newline.
    Newline,
    /// The text `$(...)`.
    CommandSubstitution,
    /// A file whose name begins with `-`.
    LeadingDashFilename,
}

impl Class {
    /// Every class.
    pub const ALL: [Self; 6] = [
        Self::Space,
        Self::SingleQuote,
        Self::DoubleQuote,
        Self::Newline,
        Self::CommandSubstitution,
        Self::LeadingDashFilename,
    ];
}

/// `covers(i, k)`: the payload of `case` holds the class, or the case puts a file whose name
/// begins with `-` in the work directory.
#[must_use]
pub fn covers(case: &InputCase, class: Class) -> bool {
    let has = |needle: &str| case.payload.contains(needle);
    match class {
        Class::Space => has(" "),
        Class::SingleQuote => has("'"),
        Class::DoubleQuote => has("\""),
        Class::Newline => has("\n"),
        Class::CommandSubstitution => has("$("),
        Class::LeadingDashFilename => case.files.iter().any(|f| f.starts_with('-')),
    }
}

fn case(name: &str, kind: InputKind, payload: &str, files: &[&str]) -> InputCase {
    InputCase {
        name: name.to_string(),
        kind,
        payload: payload.to_string(),
        files: files.iter().map(|f| (*f).to_string()).collect(),
    }
}

/// The fixed input set: one clean case and one adversarial case per class of hostile input.
/// Takes no argument and returns the same cases in the same order on every call.
#[must_use]
#[contract("selfplay-oracle-v1", equation = "input_set")]
pub fn input_cases() -> Vec<InputCase> {
    use InputKind::{Adversarial, Clean};
    vec![
        case("clean-plain", Clean, "hello", &[]),
        case("adv-space", Adversarial, "a b  c", &[]),
        case("adv-single-quote", Adversarial, "it's", &[]),
        case("adv-double-quote", Adversarial, "say \"hi\"", &[]),
        case("adv-newline", Adversarial, "one\ntwo", &[]),
        case(
            "adv-command-substitution",
            Adversarial,
            "$(echo substituted)",
            &[],
        ),
        case(
            "adv-leading-dash-filename",
            Adversarial,
            "dash",
            &["-n", "-e", "--help"],
        ),
    ]
}

fn only(receipt: &OracleReceipt, shell: Shell) -> Option<&ShellObservation> {
    let mut found = receipt.observations.iter().filter(|o| o.shell == shell);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The one observation of `shell`, if it finished and was captured whole: a run that timed out, or
/// whose output or work directory was cut, is not evidence of what the shell does.
fn ran(receipt: &OracleReceipt, shell: Shell) -> Option<&ShellObservation> {
    only(receipt, shell).filter(|o| !o.timed_out && !o.truncated)
}

fn behaviour(obs: &ShellObservation) -> (&[u8], Option<i32>, Vec<&FsEntry>) {
    let mut fs: Vec<&FsEntry> = obs.fs_entries.iter().collect();
    fs.sort();
    (&obs.stdout, obs.exit_code, fs)
}

/// All three parity shells ran, none timed out, none was truncated (two runs that differ only
/// after a cut have equal captures), and their stdout, exit code and filesystem state are equal.
/// stderr and the shell versions are not compared; `zsh` is never read.
#[must_use]
#[contract("selfplay-oracle-v1", equation = "parity")]
pub fn parity(receipt: &OracleReceipt) -> bool {
    let (Some(dash), Some(bash), Some(ash)) = (
        ran(receipt, Shell::Dash),
        ran(receipt, Shell::BashPosix),
        ran(receipt, Shell::BusyboxAsh),
    ) else {
        return false;
    };
    behaviour(dash) == behaviour(bash) && behaviour(bash) == behaviour(ash)
}

/// The receipts are exactly the fixed input set, in order, and every one has parity. Parity on
/// the clean cases alone is not suite parity.
#[must_use]
#[contract("selfplay-oracle-v1", equation = "suite_parity")]
pub fn suite_parity(receipts: &[OracleReceipt]) -> bool {
    let inputs = input_cases();
    receipts.len() == inputs.len()
        && receipts
            .iter()
            .zip(&inputs)
            .all(|(r, i)| r.input_name == i.name && r.input_kind == i.kind && parity(r))
}

fn put(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    buf.extend_from_slice(bytes);
}

/// One run, field by field: the version, exit code, both flags, stdout, stderr and the sorted
/// entries.
fn encode_run(buf: &mut Vec<u8>, obs: &Observation) {
    put(buf, obs.shell_version.as_bytes());
    match obs.exit_code {
        Some(code) => {
            buf.push(1);
            buf.extend_from_slice(&code.to_le_bytes());
        }
        None => buf.push(0),
    }
    buf.push(u8::from(obs.timed_out));
    buf.push(u8::from(obs.truncated));
    put(buf, &obs.stdout);
    put(buf, &obs.stderr);
    let mut fs: Vec<&FsEntry> = obs.fs_entries.iter().collect();
    fs.sort();
    buf.extend_from_slice(&(fs.len() as u64).to_le_bytes());
    for entry in fs {
        put(buf, entry.path.as_bytes());
        buf.push(entry.kind.tag());
        buf.extend_from_slice(&entry.sha256);
    }
}

fn encode(obs: &ShellObservation) -> Vec<u8> {
    let mut buf = Vec::new();
    put(&mut buf, obs.shell.name().as_bytes());
    encode_run(&mut buf, &obs.first());
    match &obs.second {
        Some(second) => {
            buf.push(1);
            encode_run(&mut buf, second);
        }
        None => buf.push(0),
    }
    buf
}

/// `canonical(r)`: the domain tag `bashrs-selfplay-receipt-v2`, the input case name and kind, the
/// two-run flag, then the observations in byte order, each holding the shell, then its first run (version, exit
/// code, timeout flag, output flag, stdout, stderr, sorted filesystem entries), then a presence
/// byte and, when it is 1, the second run in the same form. Every field is length-prefixed.
#[must_use]
pub fn canonical(receipt: &OracleReceipt) -> Vec<u8> {
    let mut buf = b"bashrs-selfplay-receipt-v2\0".to_vec();
    buf.push(receipt.input_kind.tag());
    buf.push(u8::from(receipt.two_run));
    put(&mut buf, receipt.input_name.as_bytes());
    let mut observations: Vec<Vec<u8>> = receipt.observations.iter().map(encode).collect();
    observations.sort();
    buf.extend_from_slice(&(observations.len() as u64).to_le_bytes());
    for obs in &observations {
        put(&mut buf, obs);
    }
    buf
}

/// `sha256(canonical(r))`. Independent of the order of the observations and of their files.
#[must_use]
#[contract("selfplay-oracle-v1", equation = "receipt_hash")]
pub fn receipt_hash(receipt: &OracleReceipt) -> [u8; 32] {
    Sha256::digest(canonical(receipt)).into()
}

/// Run `script` under every shell of `spec` on `input`, each through the sandbox `run`, and seal
/// the observations. A sandbox error, or a run that reports an empty shell version, is the error
/// of the call and no receipt exists.
///
/// # Errors
/// The first [`SandboxError`] of a run, or [`SandboxError::EmptyShellVersion`].
#[contract("selfplay-oracle-v1", equation = "oracle_uses_sandbox")]
#[contract("selfplay-oracle-v1", equation = "shell_versions")]
pub fn run_oracle(
    spec: &OracleSpec,
    script: &str,
    input: &InputCase,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<OracleReceipt, SandboxError> {
    let mut observations = Vec::new();
    for shell in spec.shells() {
        let obs = sandbox::run(&spec.sandbox_spec(shell), script, input, lookup, runner)?;
        nonempty_version(shell, &obs)?;
        observations.push(ShellObservation::new(shell, obs));
    }
    Ok(OracleReceipt {
        input_name: input.name.clone(),
        input_kind: input.kind,
        two_run: false,
        observations,
    })
}

/// A version no reader can learn is no evidence of which shell ran: no receipt.
fn nonempty_version(shell: Shell, obs: &Observation) -> Result<(), SandboxError> {
    if obs.shell_version.trim().is_empty() {
        return Err(SandboxError::EmptyShellVersion(shell.name().to_string()));
    }
    Ok(())
}

/// Like [`run_oracle`], with a second run of the script per shell in the work directory its first
/// run left ([`sandbox::run_twice`]). A shell whose first run timed out or was cut has no second
/// observation. A container runtime failure (exit 125) of any run, or an empty shell version in
/// either run, is the error of the call: no receipt exists.
///
/// # Errors
/// The first [`SandboxError`] of a run, or [`SandboxError::EmptyShellVersion`].
#[contract("selfplay-oracle-v1", equation = "second_run_receipt")]
pub fn run_oracle_twice(
    spec: &OracleSpec,
    script: &str,
    input: &InputCase,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<OracleReceipt, SandboxError> {
    let mut observations = Vec::new();
    for shell in spec.shells() {
        let both = sandbox::run_twice(&spec.sandbox_spec(shell), script, input, lookup, runner)?;
        nonempty_version(shell, &both.first)?;
        if let Some(second) = &both.second {
            nonempty_version(shell, second)?;
        }
        observations.push(ShellObservation::new_pair(shell, both.first, both.second));
    }
    Ok(OracleReceipt {
        input_name: input.name.clone(),
        input_kind: input.kind,
        two_run: true,
        observations,
    })
}

/// [`run_oracle_twice`] on every case of [`input_cases`], in order.
///
/// # Errors
/// The first error of [`run_oracle_twice`].
pub fn run_suite_twice(
    spec: &OracleSpec,
    script: &str,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<Vec<OracleReceipt>, SandboxError> {
    input_cases()
        .iter()
        .map(|input| run_oracle_twice(spec, script, input, lookup, runner))
        .collect()
}

/// Which run of a shell a conversion reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    /// The first run, in a fresh work directory.
    First,
    /// The second run, in the work directory the first run left.
    Second,
}

fn reward_shell(shell: Shell) -> Option<ParityShell> {
    match shell {
        Shell::Dash => Some(ParityShell::Dash),
        Shell::BashPosix => Some(ParityShell::BashPosix),
        Shell::BusyboxAsh => Some(ParityShell::BusyboxAsh),
        Shell::Zsh => None,
    }
}

fn reward_kind(kind: FsKind) -> EntryKind {
    match kind {
        FsKind::File => EntryKind::File,
        FsKind::Dir => EntryKind::Dir,
        FsKind::Symlink => EntryKind::Symlink,
        FsKind::Other => EntryKind::Other,
    }
}

/// One run of one shell as the reward reads it. A cut run is marked timed out: the reward has no
/// truncation flag, and a cut run is not evidence of what the shell does.
fn shell_run(shell: ParityShell, obs: &Observation) -> ShellRun {
    ShellRun {
        shell,
        timed_out: obs.timed_out || obs.truncated,
        behaviour: Behaviour {
            stdout: obs.stdout.clone(),
            exit_code: obs.exit_code,
            fs: obs
                .fs_entries
                .iter()
                .map(|e| RewardFsEntry {
                    path: e.path.clone(),
                    kind: reward_kind(e.kind),
                    sha256: e.sha256,
                })
                .collect(),
        },
    }
}

/// The receipts as the reward reads them: per receipt, the `run` of each parity shell. `zsh` is
/// dropped. A shell that has no such run (no observation, two observations, or a missing second
/// run) has no entry, so the reward, which needs all three parity shells, reads the case as
/// failed.
#[must_use]
#[contract("selfplay-oracle-v1", equation = "case_receipts")]
pub fn case_receipts(receipts: &[OracleReceipt], run: Run) -> Vec<CaseReceipt> {
    receipts
        .iter()
        .map(|receipt| CaseReceipt {
            case: CaseId {
                name: receipt.input_name.clone(),
                kind: match receipt.input_kind {
                    InputKind::Clean => CaseKind::Clean,
                    InputKind::Adversarial => CaseKind::Adversarial,
                },
            },
            runs: Shell::PARITY
                .iter()
                .filter_map(|&shell| {
                    let seen = only(receipt, shell)?;
                    let obs = match run {
                        Run::First => seen.first(),
                        Run::Second => seen.second.clone()?,
                    };
                    Some(shell_run(reward_shell(shell)?, &obs))
                })
                .collect(),
        })
        .collect()
}

/// [`run_oracle`] on every case of [`input_cases`], in order.
///
/// # Errors
/// The first error of [`run_oracle`].
pub fn run_suite(
    spec: &OracleSpec,
    script: &str,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<Vec<OracleReceipt>, SandboxError> {
    input_cases()
        .iter()
        .map(|input| run_oracle(spec, script, input, lookup, runner))
        .collect()
}

#[cfg(test)]
#[path = "selfplay_oracle_tests.rs"]
mod tests;
