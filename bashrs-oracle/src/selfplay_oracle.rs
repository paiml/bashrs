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

use crate::selfplay_sandbox::{
    self as sandbox, FsEntry, Observation, Runner, RuntimeLookup, SandboxError, SandboxSpec,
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
}

impl ShellObservation {
    fn new(shell: Shell, obs: Observation) -> Self {
        Self {
            shell,
            shell_version: obs.shell_version,
            stdout: obs.stdout,
            stderr: obs.stderr,
            exit_code: obs.exit_code,
            timed_out: obs.timed_out,
            truncated: obs.truncated,
            fs_entries: obs.fs_entries,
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

/// What `parity` reads of the one observation of `shell`: whether the run was cut (it timed out, or
/// its output or work directory was truncated, so it is not evidence of what the shell does) and its
/// behaviour. `None` when the shell was not observed exactly once.
fn read(receipt: &OracleReceipt, shell: Shell) -> Option<(bool, Behaviour<'_>)> {
    only(receipt, shell).map(|o| (o.timed_out || o.truncated, behaviour(o)))
}

type Behaviour<'a> = (&'a [u8], Option<i32>, Vec<&'a FsEntry>);

fn behaviour(obs: &ShellObservation) -> Behaviour<'_> {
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
    all_agree(
        read(receipt, Shell::Dash),
        read(receipt, Shell::BashPosix),
        read(receipt, Shell::BusyboxAsh),
    )
}

/// Each shell was observed, none of the three runs was cut, and the three behaviours are equal.
fn all_agree<B: PartialEq>(
    dash: Option<(bool, B)>,
    bash: Option<(bool, B)>,
    ash: Option<(bool, B)>,
) -> bool {
    let (Some((dash_cut, dash)), Some((bash_cut, bash)), Some((ash_cut, ash))) = (dash, bash, ash)
    else {
        return false;
    };
    !dash_cut && !bash_cut && !ash_cut && dash == bash && bash == ash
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

fn encode(obs: &ShellObservation) -> Vec<u8> {
    let mut buf = Vec::new();
    put(&mut buf, obs.shell.name().as_bytes());
    put(&mut buf, obs.shell_version.as_bytes());
    match obs.exit_code {
        Some(code) => {
            buf.push(1);
            buf.extend_from_slice(&code.to_le_bytes());
        }
        None => buf.push(0),
    }
    buf.push(u8::from(obs.timed_out));
    buf.push(u8::from(obs.truncated));
    put(&mut buf, &obs.stdout);
    put(&mut buf, &obs.stderr);
    let mut fs: Vec<&FsEntry> = obs.fs_entries.iter().collect();
    fs.sort();
    buf.extend_from_slice(&(fs.len() as u64).to_le_bytes());
    for entry in fs {
        put(&mut buf, entry.path.as_bytes());
        buf.push(entry.kind.tag());
        buf.extend_from_slice(&entry.sha256);
    }
    buf
}

/// `canonical(r)`: the input case name and kind, then the observations in byte order, each
/// holding the shell, version, exit code, timeout flag, output flag, stdout, stderr and the
/// sorted filesystem entries. Every field is length-prefixed.
#[must_use]
pub fn canonical(receipt: &OracleReceipt) -> Vec<u8> {
    let mut buf = b"bashrs-selfplay-receipt-v1\0".to_vec();
    buf.push(receipt.input_kind.tag());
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
        if obs.shell_version.trim().is_empty() {
            return Err(SandboxError::EmptyShellVersion(shell.name().to_string()));
        }
        observations.push(ShellObservation::new(shell, obs));
    }
    Ok(OracleReceipt {
        input_name: input.name.clone(),
        input_kind: input.kind,
        observations,
    })
}

/// Run `script` twice under every shell of `spec` on `input` through `sandbox::run_twice` (sharing
/// each shell's work directory across both runs for the idempotency gate, #1309), returning
/// `(first_receipt, second_receipt)`.
///
/// # Errors
/// The first [`SandboxError`] of a run, or [`SandboxError::EmptyShellVersion`].
#[contract("selfplay-oracle-v1", equation = "oracle_second_run")]
pub fn run_oracle_twice(
    spec: &OracleSpec,
    script: &str,
    input: &InputCase,
    lookup: &dyn RuntimeLookup,
    runner: &dyn Runner,
) -> Result<(OracleReceipt, OracleReceipt), SandboxError> {
    let mut first_obs = Vec::new();
    let mut second_obs = Vec::new();
    for shell in spec.shells() {
        let (obs1, obs2) =
            sandbox::run_twice(&spec.sandbox_spec(shell), script, input, lookup, runner)?;
        if obs1.shell_version.trim().is_empty() || obs2.shell_version.trim().is_empty() {
            return Err(SandboxError::EmptyShellVersion(shell.name().to_string()));
        }
        first_obs.push(ShellObservation::new(shell, obs1));
        second_obs.push(ShellObservation::new(shell, obs2));
    }
    Ok((
        OracleReceipt {
            input_name: input.name.clone(),
            input_kind: input.kind,
            observations: first_obs,
        },
        OracleReceipt {
            input_name: input.name.clone(),
            input_kind: input.kind,
            observations: second_obs,
        },
    ))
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

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// selfplay-oracle-v1 "Parity is true only when all three parity shells agree": `all_agree`, which
    /// `parity` calls with `read` of `dash`, `bash --posix` and `busybox ash`, over every combination of
    /// observed or missing shells, any `cut` flag (timed out or truncated) and any behaviour (here an exit
    /// code, `None` included, and a stdout byte): it is true exactly when all three shells were observed,
    /// none of the three runs was cut and the three behaviours are equal. A missing shell, a cut run or one
    /// differing behaviour makes it false. Slice only: that `parity` passes `read` of exactly those three
    /// shells (so `zsh` is never read), that `read` returns `None` for a shell not observed exactly once,
    /// and the filesystem part of the behaviour (its sort) are NOT proven here; a harness over `parity`
    /// with the real receipt types returned no verdict in 900 s (three shapes).
    #[kani::proof]
    fn verify_parity_needs_three_agreeing_complete_runs() {
        let present: [bool; 3] = [kani::any(), kani::any(), kani::any()];
        let cut: [bool; 3] = [kani::any(), kani::any(), kani::any()];
        let exits: [Option<i32>; 3] = [kani::any(), kani::any(), kani::any()];
        let bytes: [u8; 3] = [kani::any(), kani::any(), kani::any()];
        let run = |i: usize| present[i].then_some((cut[i], (exits[i], bytes[i])));
        let expected = present[0]
            && present[1]
            && present[2]
            && !cut[0]
            && !cut[1]
            && !cut[2]
            && exits[0] == exits[1]
            && bytes[0] == bytes[1]
            && exits[1] == exits[2]
            && bytes[1] == bytes[2];
        assert!(all_agree(run(0), run(1), run(2)) == expected);
    }
}

#[cfg(test)]
#[path = "selfplay_oracle_tests.rs"]
mod tests;
