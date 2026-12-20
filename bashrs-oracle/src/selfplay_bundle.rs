//! Hash-sealed self-play dataset and checkpoint bundle (GH-1276).
//!
//! Contract: `contracts/selfplay-bundle-v1.yaml`, with the chain and framing of
//! `selfplay-protocol-v1`.
//!
//! A [`Bundle`] holds admitted rows, admitted checkpoints and the whole run
//! ledger they came from, one file each, plus a manifest (one SHA-256 per file)
//! and a seal (SHA-256 of the manifest). The core is in memory
//! (`BTreeMap<path, bytes>`); [`Bundle::write_dir`] and [`Bundle::read_dir`] are
//! the thin layer that puts it on local disk.
//!
//! - [`ledger_valid`] replays every run through the protocol chain, checks its
//!   run seal and refuses a repeated `final_hash`.
//! - [`admit`] and [`admit_checkpoint`] admit by a match against the ledger, never
//!   by a label.
//! - [`build`] runs every check before it makes a byte of output, sorts by the
//!   SHA-256 of the serialized bytes and seals.
//! - [`verify`] checks hashes only; [`upload`] re-reads the bundle bytes, re-runs
//!   the checks of `build` and only then calls the injected [`BundleSink`].
//!
//! This module makes no network call. `upload` forwards a checked bundle to a
//! [`BundleSink`] the caller injects; the crate ships no sink.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// The closed list of permissive SPDX licence ids the contract admits.
pub const PERMISSIVE_LICENCES: [&str; 4] = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause"];

/// Task origin of a script the teacher binary produced from the step seed.
pub const ORIGIN_BASHRS_GENERATED: &str = "bashrs-generated";

/// Prefix of the task origin of a licensed third-party script.
pub const ORIGIN_LICENSED_PREFIX: &str = "licensed:";

/// Name of the manifest file of a bundle directory.
pub const MANIFEST_FILE: &str = "MANIFEST";

/// Name of the seal file of a bundle directory.
pub const SEAL_FILE: &str = "SEAL";

const HELLO_CHAIN_TAG: &[u8] = b"bashrs-selfplay-hello-v1";
const ROUND_CHAIN_TAG: &[u8] = b"bashrs-selfplay-round-v1";
const RUN_SEAL_TAG: &[u8] = b"bashrs-selfplay-run-seal-v1";
const CKPT_MAGIC: &[u8; 8] = b"BSHCKPT1";

/// Errors of bundle construction, reading and upload.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BundleError {
    /// A ledger, origin, row or checkpoint check refused the content.
    #[error("bundle refused by admission or origin policy")]
    Refused,
    /// The bundle failed its hash, manifest or seal check.
    #[error("bundle failed hash or seal verification")]
    Unverified,
    /// The injected sink rejected the bundle.
    #[error("upload sink failed: {0}")]
    Sink(String),
    /// Bytes or a path did not have the expected form.
    #[error("invalid serialized format: {0}")]
    InvalidFormat(String),
    /// A file system call failed.
    #[error("i/o error: {0}")]
    Io(String),
}

/// `Hello` of `selfplay-protocol-v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    /// Protocol version.
    pub protocol: u32,
    /// Contract version string.
    pub contract: String,
    /// Model hash as 64 lower-case hex digits.
    pub model_hash: String,
}

/// `Task` of `selfplay-protocol-v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Round number.
    pub round: u32,
    /// Task id.
    pub task_id: String,
    /// Seed of the round.
    pub step_seed: u64,
    /// `bashrs-generated`, `licensed:<spdx>`, or any other string.
    pub origin: String,
    /// The dirty script.
    pub script: String,
}

/// `Proposal` of `selfplay-protocol-v1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    /// Round number.
    pub round: u32,
    /// Task id the proposal answers.
    pub task_id: String,
    /// The purified candidate.
    pub candidate_script: String,
}

/// One recorded round of a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRound {
    /// The task the teacher sent.
    pub task: Task,
    /// The proposal the student answered with.
    pub proposal: Proposal,
    /// 32-byte oracle receipt hash.
    #[serde(with = "hex32")]
    pub receipt: [u8; 32],
    /// Reward of `selfplay-reward-v1`, stored as its IEEE-754 bit pattern.
    #[serde(with = "f64_bits")]
    pub reward: f64,
}

/// One self-play run of the ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// Hello the teacher sent.
    pub teacher_hello: Hello,
    /// Hello the student sent.
    pub student_hello: Hello,
    /// Rounds in order.
    pub rounds: Vec<RunRound>,
    /// Chain hash after the last round.
    #[serde(with = "hex32")]
    pub final_hash: [u8; 32],
    /// SHA-256 of the weights this run trained, if any.
    #[serde(with = "opt_hex32")]
    pub checkpoint: Option<[u8; 32]>,
    /// Run seal over `final_hash` and `checkpoint`.
    #[serde(with = "hex32")]
    pub seal: [u8; 32],
}

/// The list of run records of a bundle.
pub type RunLedger = Vec<RunRecord>;

/// Reference to a permissively licensed script, without its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceSource {
    /// Repository the script lives in.
    pub repository: String,
    /// Commit of the script.
    pub commit: String,
    /// Path inside the repository.
    pub path: String,
    /// SPDX licence id.
    pub licence: String,
    /// SHA-256 of the referenced script.
    #[serde(with = "hex32")]
    pub hash: [u8; 32],
}

/// What a row claims about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowOrigin {
    /// Claims to equal one round of a ledger run.
    Generated,
    /// Points at a permissively licensed script, carries no text.
    Reference(ReferenceSource),
}

/// One row of the dataset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleRow {
    /// Claimed origin.
    pub origin: RowOrigin,
    /// Dirty script text (`Some` for a generated row, `None` for a reference).
    pub dirty: Option<String>,
    /// Purified script text (`Some` for a generated row, `None` for a reference).
    pub purified: Option<String>,
    /// 32-byte oracle receipt hash.
    #[serde(with = "hex32")]
    pub receipt_hash: [u8; 32],
    /// Reward, stored as its IEEE-754 bit pattern.
    #[serde(with = "f64_bits")]
    pub reward: f64,
}

/// What a checkpoint claims about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointOrigin {
    /// Claims to be the weights of the ledger run with this `final_hash`.
    SelfPlay([u8; 32]),
    /// Weights no ledger run trained.
    Imported,
}

/// A model checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    /// The weight bytes.
    pub weights: Vec<u8>,
    /// Declared SHA-256 of `weights`.
    pub sha256: [u8; 32],
    /// Claimed origin.
    pub origin: CheckpointOrigin,
}

/// A whole bundle: every file, the manifest and the seal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    /// Relative path (`/`-separated) to file bytes, without manifest and seal.
    pub files: BTreeMap<String, Vec<u8>>,
    /// `<64 lower-case hex>  <path>\n` per file, in path order.
    pub manifest: Vec<u8>,
    /// `<64 lower-case hex>\n`, the SHA-256 of `manifest`.
    pub seal: Vec<u8>,
}

/// The upload target the caller injects. The crate ships no implementation.
pub trait BundleSink {
    /// Take a bundle that passed `verify` and the content checks.
    ///
    /// # Errors
    /// Whatever the sink reports; `upload` returns it as [`BundleError::Sink`]
    /// or unchanged.
    fn put(&mut self, bundle: &Bundle) -> Result<(), BundleError>;
}

/// SHA-256 of `data`.
#[must_use]
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// 64 lower-case hex digits of `bytes`.
#[must_use]
pub fn hex_encode(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

/// Decode exactly 64 lower-case hex digits; anything else is `None`.
#[must_use]
pub fn hex_decode_strict(s: &str) -> Option<[u8; 32]> {
    let raw = s.as_bytes();
    if raw.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(raw.chunks_exact(2)) {
        *slot = (hex_nibble(*pair.first()?)? << 4) | hex_nibble(*pair.get(1)?)?;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// True when `licence` is in [`PERMISSIVE_LICENCES`].
#[must_use]
pub fn is_permissive_licence(licence: &str) -> bool {
    PERMISSIVE_LICENCES.contains(&licence)
}

/// `permitted(o)`: `bashrs-generated`, or `licensed:` plus a permissive licence.
#[must_use]
pub fn is_permitted_origin(origin: &str) -> bool {
    origin == ORIGIN_BASHRS_GENERATED
        || origin
            .strip_prefix(ORIGIN_LICENSED_PREFIX)
            .is_some_and(is_permissive_licence)
}

/// `lp(b) == u64be(len(b)) || b`, appended to `buf`.
fn frame(buf: &mut Vec<u8>, field: &[u8]) {
    buf.extend_from_slice(&(field.len() as u64).to_be_bytes());
    buf.extend_from_slice(field);
}

/// `answers(t, p)` of `selfplay-protocol-v1`.
fn answers(task: &Task, proposal: &Proposal) -> bool {
    proposal.round == task.round && proposal.task_id == task.task_id
}

/// `chain_root`: `h[0]` over the two hellos, teacher first.
#[must_use]
pub fn hello_chain_root(teacher: &Hello, student: &Hello) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(HELLO_CHAIN_TAG);
    buf.push(0x00);
    for hello in [teacher, student] {
        frame(&mut buf, &hello.protocol.to_be_bytes());
        frame(&mut buf, hello.contract.as_bytes());
        frame(&mut buf, hello.model_hash.as_bytes());
    }
    sha256_bytes(&buf)
}

/// `chain`: `h[n]` from `h[n-1]` and round `n`; `None` when the proposal does
/// not answer its task.
#[must_use]
pub fn chain_step(prev: &[u8; 32], round: &RunRound) -> Option<[u8; 32]> {
    if !answers(&round.task, &round.proposal) {
        return None;
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(ROUND_CHAIN_TAG);
    buf.push(0x00);
    frame(&mut buf, prev);
    frame(&mut buf, &round.task.round.to_be_bytes());
    frame(&mut buf, round.task.task_id.as_bytes());
    frame(&mut buf, &round.task.step_seed.to_be_bytes());
    frame(&mut buf, round.task.origin.as_bytes());
    frame(&mut buf, round.task.script.as_bytes());
    frame(&mut buf, &round.proposal.round.to_be_bytes());
    frame(&mut buf, round.proposal.task_id.as_bytes());
    frame(&mut buf, round.proposal.candidate_script.as_bytes());
    frame(&mut buf, &round.receipt);
    frame(&mut buf, &round.reward.to_bits().to_be_bytes());
    Some(sha256_bytes(&buf))
}

/// `replay(run)`: the chain from the record alone; `None` when a proposal does
/// not answer its task.
#[must_use]
pub fn replay_run(run: &RunRecord) -> Option<[u8; 32]> {
    let mut hash = hello_chain_root(&run.teacher_hello, &run.student_hello);
    for round in &run.rounds {
        hash = chain_step(&hash, round)?;
    }
    Some(hash)
}

/// `seal(run)`: `sha256(tag || 0x00 || enc(final_hash, checkpoint_or_empty))`.
#[must_use]
pub fn compute_run_seal(final_hash: &[u8; 32], checkpoint: Option<&[u8; 32]>) -> [u8; 32] {
    let mut buf = Vec::with_capacity(RUN_SEAL_TAG.len() + 1 + 8 + 32 + 8 + 32);
    buf.extend_from_slice(RUN_SEAL_TAG);
    buf.push(0x00);
    frame(&mut buf, final_hash);
    frame(&mut buf, checkpoint.map_or(&[][..], |c| &c[..]));
    sha256_bytes(&buf)
}

/// `ledger_valid(L)`: every run replays to its `final_hash`, its seal matches,
/// and no two runs share a `final_hash`.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "ledger_valid")]
pub fn ledger_valid(ledger: &RunLedger) -> bool {
    let mut seen = BTreeSet::new();
    ledger.iter().all(|run| {
        replay_run(run) == Some(run.final_hash)
            && run.seal == compute_run_seal(&run.final_hash, run.checkpoint.as_ref())
            && seen.insert(run.final_hash)
    })
}

/// `ledger_permitted(L)`: every round of every run has a permitted task origin.
#[must_use]
pub fn ledger_permitted(ledger: &RunLedger) -> bool {
    ledger.iter().all(|run| {
        run.rounds
            .iter()
            .all(|r| is_permitted_origin(&r.task.origin))
    })
}

/// `admit(row, L)`: a positive reward and either a generated row equal to one
/// round of a ledger run of a permitted origin, or a permissive reference row
/// without text.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "admit")]
pub fn admit(row: &BundleRow, ledger: &RunLedger) -> bool {
    if row.reward > 0.0 {
        match &row.origin {
            RowOrigin::Generated => admit_generated(row, ledger),
            RowOrigin::Reference(src) => {
                is_permissive_licence(&src.licence) && row.dirty.is_none() && row.purified.is_none()
            }
        }
    } else {
        false
    }
}

fn admit_generated(row: &BundleRow, ledger: &RunLedger) -> bool {
    let (Some(dirty), Some(purified)) = (row.dirty.as_deref(), row.purified.as_deref()) else {
        return false;
    };
    ledger.iter().any(|run| {
        run.rounds.iter().any(|k| {
            k.task.script == dirty
                && k.proposal.candidate_script == purified
                && k.receipt == row.receipt_hash
                && k.reward == row.reward
                && is_permitted_origin(&k.task.origin)
        })
    })
}

/// `admit_checkpoint(c, L)`: the weights match their hash and a ledger run with
/// this label recorded that hash.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "admit_checkpoint")]
pub fn admit_checkpoint(checkpoint: &Checkpoint, ledger: &RunLedger) -> bool {
    if sha256_bytes(&checkpoint.weights) != checkpoint.sha256 {
        return false;
    }
    match checkpoint.origin {
        CheckpointOrigin::Imported => false,
        CheckpointOrigin::SelfPlay(run_hash) => ledger
            .iter()
            .any(|run| run.final_hash == run_hash && run.checkpoint == Some(checkpoint.sha256)),
    }
}

/// `verify(b)`: every manifest line matches its file, the manifest matches the
/// seal, and the files are exactly the manifest paths. Hashes only.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "verify")]
pub fn verify(bundle: &Bundle) -> bool {
    let Some(sealed) = parse_seal(&bundle.seal) else {
        return false;
    };
    if sha256_bytes(&bundle.manifest) != sealed {
        return false;
    }
    match std::str::from_utf8(&bundle.manifest) {
        Ok(text) => manifest_matches_files(text, &bundle.files),
        Err(_) => false,
    }
}

fn parse_seal(seal: &[u8]) -> Option<[u8; 32]> {
    let text = std::str::from_utf8(seal).ok()?;
    hex_decode_strict(text.strip_suffix('\n')?)
}

/// The `(hash, path)` lines of a manifest; `None` unless every line is
/// `<64 lower-case hex>  <non-empty path>` and the text ends with a newline.
fn parse_manifest(text: &str) -> Option<Vec<([u8; 32], &str)>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    text.strip_suffix('\n')?
        .split('\n')
        .map(|line| {
            let (hex, path) = line.split_once("  ")?;
            if path.is_empty() {
                return None;
            }
            Some((hex_decode_strict(hex)?, path))
        })
        .collect()
}

fn manifest_matches_files(text: &str, files: &BTreeMap<String, Vec<u8>>) -> bool {
    let Some(entries) = parse_manifest(text) else {
        return false;
    };
    let paths: BTreeSet<&str> = entries.iter().map(|(_, path)| *path).collect();
    paths.len() == entries.len()
        && paths.len() == files.len()
        && entries
            .iter()
            .all(|(hash, path)| files.get(*path).is_some_and(|b| sha256_bytes(b) == *hash))
}

/// `build(R, C, L)`: every check first, then a deterministic sealed bundle in
/// memory; `Err(Refused)` when any check fails.
///
/// # Errors
/// [`BundleError::Refused`] when the ledger is not valid or not permitted, or a
/// row or checkpoint is not admitted; [`BundleError::InvalidFormat`] if a value
/// cannot be serialized.
#[contract("selfplay-bundle-v1", equation = "build")]
pub fn build(
    rows: &[BundleRow],
    checkpoints: &[Checkpoint],
    ledger: &RunLedger,
) -> Result<Bundle, BundleError> {
    let admitted = ledger_valid(ledger)
        && ledger_permitted(ledger)
        && rows.iter().all(|r| admit(r, ledger))
        && checkpoints.iter().all(|c| admit_checkpoint(c, ledger));
    if !admitted {
        return Err(BundleError::Refused);
    }
    let mut files = BTreeMap::new();
    insert_sorted(&mut files, "rows", "json", encode_all(rows)?);
    insert_sorted(
        &mut files,
        "checkpoints",
        "ckpt",
        checkpoints.iter().map(encode_checkpoint).collect(),
    );
    insert_sorted(&mut files, "ledger", "json", encode_all(ledger)?);
    Ok(Bundle::from_files(files))
}

/// `build`, then write the result to `dir`. Nothing is created on disk when
/// `build` refuses.
///
/// # Errors
/// Those of [`build`] and [`Bundle::write_dir`].
pub fn build_to_dir(
    rows: &[BundleRow],
    checkpoints: &[Checkpoint],
    ledger: &RunLedger,
    dir: &Path,
) -> Result<Bundle, BundleError> {
    let bundle = build(rows, checkpoints, ledger)?;
    bundle.write_dir(dir)?;
    Ok(bundle)
}

fn encode_all<T: Serialize>(items: &[T]) -> Result<Vec<Vec<u8>>, BundleError> {
    items
        .iter()
        .map(|item| serde_json::to_vec(item).map_err(|e| BundleError::InvalidFormat(e.to_string())))
        .collect()
}

/// Order `encoded` by (SHA-256 of the bytes, bytes) and name each file
/// `<dir>/<index>-<sha256>.<ext>`.
fn insert_sorted(
    files: &mut BTreeMap<String, Vec<u8>>,
    dir: &str,
    ext: &str,
    encoded: Vec<Vec<u8>>,
) {
    let mut keyed: Vec<([u8; 32], Vec<u8>)> = encoded
        .into_iter()
        .map(|bytes| (sha256_bytes(&bytes), bytes))
        .collect();
    keyed.sort();
    for (index, (hash, bytes)) in keyed.into_iter().enumerate() {
        files.insert(
            format!("{dir}/{index:06}-{}.{ext}", hex_encode(&hash)),
            bytes,
        );
    }
}

impl Bundle {
    /// Seal `files`: the manifest lists them in path order, the seal hashes it.
    #[must_use]
    pub fn from_files(files: BTreeMap<String, Vec<u8>>) -> Self {
        let mut manifest = String::new();
        for (path, bytes) in &files {
            manifest.push_str(&hex_encode(&sha256_bytes(bytes)));
            manifest.push_str("  ");
            manifest.push_str(path);
            manifest.push('\n');
        }
        let manifest = manifest.into_bytes();
        let seal = format!("{}\n", hex_encode(&sha256_bytes(&manifest))).into_bytes();
        Self {
            files,
            manifest,
            seal,
        }
    }

    /// Write the bundle under `dir`, which must not exist or must be empty. The
    /// manifest and the seal are written last, as `MANIFEST` and `SEAL`.
    ///
    /// # Errors
    /// [`BundleError::InvalidFormat`] for an unsafe path (checked before anything
    /// is written), [`BundleError::Io`] for a file system failure or a directory
    /// that is not empty.
    pub fn write_dir(&self, dir: &Path) -> Result<(), BundleError> {
        if let Some(bad) = self.files.keys().find(|p| !is_safe_relative_path(p)) {
            return Err(BundleError::InvalidFormat(format!("unsafe path {bad:?}")));
        }
        if dir.exists() {
            let mut entries = std::fs::read_dir(dir).map_err(io_err)?;
            if entries.next().is_some() {
                return Err(BundleError::Io("bundle directory is not empty".into()));
            }
        }
        std::fs::create_dir_all(dir).map_err(io_err)?;
        for (path, bytes) in &self.files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(io_err)?;
            }
            std::fs::write(&target, bytes).map_err(io_err)?;
        }
        std::fs::write(dir.join(MANIFEST_FILE), &self.manifest).map_err(io_err)?;
        std::fs::write(dir.join(SEAL_FILE), &self.seal).map_err(io_err)
    }

    /// Read a bundle directory: every regular file below `dir` (listed
    /// recursively, in name order) except the root `MANIFEST` and `SEAL`.
    ///
    /// # Errors
    /// [`BundleError::Io`] on a read failure; [`BundleError::InvalidFormat`] for
    /// a symlink or special file, a non-UTF-8 name, or a missing manifest or seal.
    pub fn read_dir(dir: &Path) -> Result<Self, BundleError> {
        let mut files = BTreeMap::new();
        collect_files(dir, "", &mut files)?;
        let manifest = files
            .remove(MANIFEST_FILE)
            .ok_or_else(|| BundleError::InvalidFormat("missing MANIFEST".into()))?;
        let seal = files
            .remove(SEAL_FILE)
            .ok_or_else(|| BundleError::InvalidFormat("missing SEAL".into()))?;
        Ok(Self {
            files,
            manifest,
            seal,
        })
    }
}

/// `verify` on a bundle directory; a directory that cannot be read does not verify.
#[must_use]
pub fn verify_dir(dir: &Path) -> bool {
    Bundle::read_dir(dir).is_ok_and(|b| verify(&b))
}

fn io_err(e: std::io::Error) -> BundleError {
    BundleError::Io(e.to_string())
}

/// A relative path of normal components, not the reserved root names.
fn is_safe_relative_path(path: &str) -> bool {
    path != MANIFEST_FILE
        && path != SEAL_FILE
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\\', '\0']))
}

fn collect_files(
    dir: &Path,
    prefix: &str,
    out: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), BundleError> {
    let mut entries = std::fs::read_dir(dir)
        .map_err(io_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_err)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| BundleError::InvalidFormat("non-UTF-8 file name".into()))?;
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        let kind = std::fs::symlink_metadata(&path)
            .map_err(io_err)?
            .file_type();
        if kind.is_dir() {
            collect_files(&path, &rel, out)?;
        } else if kind.is_file() {
            out.insert(rel, std::fs::read(&path).map_err(io_err)?);
        } else {
            return Err(BundleError::InvalidFormat(format!(
                "not a regular file: {rel}"
            )));
        }
    }
    Ok(())
}

/// Re-read rows, checkpoints and ledger from the file bytes of `bundle`. A file
/// outside `rows/`, `checkpoints/` and `ledger/`, or one that does not decode,
/// is `Err(Refused)`.
///
/// # Errors
/// [`BundleError::Refused`] as above.
pub fn read_bundle_contents(
    bundle: &Bundle,
) -> Result<(Vec<BundleRow>, Vec<Checkpoint>, RunLedger), BundleError> {
    let mut rows = Vec::new();
    let mut checkpoints = Vec::new();
    let mut ledger = Vec::new();
    for (path, bytes) in &bundle.files {
        if path.starts_with("rows/") {
            rows.push(serde_json::from_slice(bytes).map_err(|_| BundleError::Refused)?);
        } else if path.starts_with("checkpoints/") {
            checkpoints.push(decode_checkpoint(bytes).map_err(|_| BundleError::Refused)?);
        } else if path.starts_with("ledger/") {
            ledger.push(serde_json::from_slice(bytes).map_err(|_| BundleError::Refused)?);
        } else {
            return Err(BundleError::Refused);
        }
    }
    Ok((rows, checkpoints, ledger))
}

/// `content_ok(b)`, read back from the bytes of `b`.
fn content_ok(bundle: &Bundle) -> bool {
    match read_bundle_contents(bundle) {
        Ok((rows, checkpoints, ledger)) => {
            ledger_valid(&ledger)
                && ledger_permitted(&ledger)
                && rows.iter().all(|r| admit(r, &ledger))
                && checkpoints.iter().all(|c| admit_checkpoint(c, &ledger))
        }
        Err(_) => false,
    }
}

/// `upload(b, sink)`: `verify`, then `content_ok` on the same bytes, then
/// `sink.put`. The sink is not called when either check fails.
///
/// # Errors
/// [`BundleError::Unverified`] when `verify` fails, [`BundleError::Refused`] when
/// the content checks fail, otherwise the sink's own result.
#[contract("selfplay-bundle-v1", equation = "upload")]
pub fn upload(bundle: &Bundle, sink: &mut impl BundleSink) -> Result<(), BundleError> {
    if !verify(bundle) {
        return Err(BundleError::Unverified);
    }
    if !content_ok(bundle) {
        return Err(BundleError::Refused);
    }
    sink.put(bundle)
}

/// Canonical bytes of a checkpoint: magic, origin tag (and run hash), SHA-256,
/// weight length as u64 big-endian, weights.
#[must_use]
pub fn encode_checkpoint(checkpoint: &Checkpoint) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 1 + 32 + 32 + 8 + checkpoint.weights.len());
    out.extend_from_slice(CKPT_MAGIC);
    match checkpoint.origin {
        CheckpointOrigin::Imported => out.push(0),
        CheckpointOrigin::SelfPlay(run_hash) => {
            out.push(1);
            out.extend_from_slice(&run_hash);
        }
    }
    out.extend_from_slice(&checkpoint.sha256);
    out.extend_from_slice(&(checkpoint.weights.len() as u64).to_be_bytes());
    out.extend_from_slice(&checkpoint.weights);
    out
}

/// Decode the bytes of [`encode_checkpoint`].
///
/// # Errors
/// [`BundleError::InvalidFormat`] for a wrong magic or tag, a short or long input.
pub fn decode_checkpoint(bytes: &[u8]) -> Result<Checkpoint, BundleError> {
    let mut cur = bytes;
    if take(&mut cur, 8)? != CKPT_MAGIC {
        return Err(BundleError::InvalidFormat("bad checkpoint magic".into()));
    }
    let origin = match take(&mut cur, 1)? {
        [0] => CheckpointOrigin::Imported,
        [1] => CheckpointOrigin::SelfPlay(take_array(&mut cur)?),
        _ => {
            return Err(BundleError::InvalidFormat(
                "bad checkpoint origin tag".into(),
            ))
        }
    };
    let sha256 = take_array(&mut cur)?;
    let len = usize::try_from(u64::from_be_bytes(take_array(&mut cur)?))
        .map_err(|_| BundleError::InvalidFormat("checkpoint length overflow".into()))?;
    let weights = take(&mut cur, len)?.to_vec();
    if !cur.is_empty() {
        return Err(BundleError::InvalidFormat(
            "trailing checkpoint bytes".into(),
        ));
    }
    Ok(Checkpoint {
        weights,
        sha256,
        origin,
    })
}

fn take<'a>(cur: &mut &'a [u8], n: usize) -> Result<&'a [u8], BundleError> {
    if cur.len() < n {
        return Err(BundleError::InvalidFormat("unexpected end of input".into()));
    }
    let (head, tail) = cur.split_at(n);
    *cur = tail;
    Ok(head)
}

fn take_array<const N: usize>(cur: &mut &[u8]) -> Result<[u8; N], BundleError> {
    let mut out = [0u8; N];
    out.copy_from_slice(take(cur, N)?);
    Ok(out)
}

mod hex32 {
    use super::{hex_decode_strict, hex_encode, Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(val: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex_encode(val))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(d)?;
        hex_decode_strict(&text)
            .ok_or_else(|| serde::de::Error::custom("expected 64 lower-case hex digits"))
    }
}

mod opt_hex32 {
    use super::{hex_decode_strict, hex_encode, Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        val: &Option<[u8; 32]>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match val {
            Some(bytes) => s.serialize_some(&hex_encode(bytes)),
            None => s.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<[u8; 32]>, D::Error> {
        match Option::<String>::deserialize(d)? {
            Some(text) => hex_decode_strict(&text)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom("expected 64 lower-case hex digits")),
            None => Ok(None),
        }
    }
}

mod f64_bits {
    use super::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(val: &f64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(val.to_bits())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        Ok(f64::from_bits(u64::deserialize(d)?))
    }
}
