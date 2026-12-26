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
//! - [`verify`] checks hashes and file names, not origins; [`upload`] re-reads the
//!   bundle bytes, re-runs the checks of `build` and only then calls the injected
//!   [`BundleSink`].
//!
//! File names are bounded: a file is `rows/<index>-<sha256>.json`,
//! `checkpoints/<index>-<sha256>.ckpt` or `ledger/<index>-<sha256>.json` (index of
//! six or more digits, sha256 of 64 lower-case hex digits), the names `build`
//! emits, and `verify` and the read-back of `upload` refuse any other name.
//!
//! The free-text fields that are not script text (task ids, hello contracts,
//! model hashes, reference repository, commit and path) are bounded to a short
//! character set that refuses whitespace and shell metacharacters. That keeps a
//! multi-word command, a pipeline, a redirection or an expansion out of them.
//! It is a limit, not a guarantee of harmlessness: a single bare word of the
//! allowed characters, such as `reboot` or `sh`, is still admitted.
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

/// `s` has `min..=max` bytes and every char passes `ok` (all allowed chars are
/// ASCII, so the byte length is the char count).
fn text_bounded(s: &str, min: usize, max: usize, ok: fn(char) -> bool) -> bool {
    (min..=max).contains(&s.len()) && s.chars().all(ok)
}

/// `s` is lower-case hex of one of the lengths in `lens`.
fn lower_hex_of_len(s: &str, lens: &[usize]) -> bool {
    lens.contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-')
}

fn is_repository_char(c: char) -> bool {
    is_id_char(c) || c == '/'
}

fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '+' | '-')
}

/// `reference_source_bounded(s)`: repository 1..=200 chars of `[A-Za-z0-9._:/-]`,
/// commit 40 or 64 lower-case hex digits, path 1..=512 chars of
/// `[A-Za-z0-9._/+-]`. The sets refuse whitespace and shell metacharacters, so
/// these fields cannot hold a multi-word command, pipeline, redirection or
/// expansion; a single bare word (`sh`) is still admitted.
#[must_use]
pub fn reference_source_bounded(src: &ReferenceSource) -> bool {
    text_bounded(&src.repository, 1, 200, is_repository_char)
        && lower_hex_of_len(&src.commit, &[40, 64])
        && text_bounded(&src.path, 1, 512, is_path_char)
}

fn hello_bounded(hello: &Hello) -> bool {
    text_bounded(&hello.contract, 1, 128, is_id_char) && lower_hex_of_len(&hello.model_hash, &[64])
}

fn round_bounded(round: &RunRound) -> bool {
    text_bounded(&round.task.task_id, 1, 128, is_id_char)
        && text_bounded(&round.proposal.task_id, 1, 128, is_id_char)
}

/// `ledger_fields_bounded(L)`: in every run, both hellos have a contract of
/// 1..=128 chars of `[A-Za-z0-9._:-]` and a model hash of 64 lower-case hex
/// digits, and every round has a task id and a proposal task id of 1..=128 chars
/// of `[A-Za-z0-9._:-]`. These sets refuse whitespace and shell metacharacters,
/// so no multi-word command can be carried in them (a single bare word still
/// can). Only the task script and the candidate script carry script text.
#[must_use]
pub fn ledger_fields_bounded(ledger: &RunLedger) -> bool {
    ledger.iter().all(|run| {
        hello_bounded(&run.teacher_hello)
            && hello_bounded(&run.student_hello)
            && run.rounds.iter().all(round_bounded)
    })
}

/// `ledger_rewards_bounded(L)`: every round of every run has a reward that is a
/// finite number in `0..=1` (a NaN or an infinity is outside).
#[must_use]
pub fn ledger_rewards_bounded(ledger: &RunLedger) -> bool {
    ledger.iter().all(|run| {
        run.rounds
            .iter()
            .all(|round| (0.0..=1.0).contains(&round.reward))
    })
}

/// A row whose origin is a reference has a bounded source; a generated row has
/// no free-text field besides its two scripts, which `admit` matches to the ledger.
fn row_source_bounded(row: &BundleRow) -> bool {
    match &row.origin {
        RowOrigin::Generated => true,
        RowOrigin::Reference(src) => reference_source_bounded(src),
    }
}

/// `admit(row, L)`: a reward in (0, 1] and either a generated row equal to one
/// round of a ledger run of a permitted origin, or a permissive reference row
/// without text whose source fields are bounded (`reference_source_bounded`).
///
/// Precondition: `ledger_valid(ledger)`. This function does not replay the ledger;
/// `build` and `upload` make the ledger checks.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "admit")]
pub fn admit(row: &BundleRow, ledger: &RunLedger) -> bool {
    if row.reward > 0.0 && row.reward <= 1.0 {
        match &row.origin {
            RowOrigin::Generated => admit_generated(row, ledger),
            RowOrigin::Reference(src) => {
                is_permissive_licence(&src.licence)
                    && row.dirty.is_none()
                    && row.purified.is_none()
                    && reference_source_bounded(src)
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
///
/// Precondition: `ledger_valid(ledger)`, checked by `build` and `upload`, not here.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "admit_checkpoint")]
pub fn admit_checkpoint(checkpoint: &Checkpoint, ledger: &RunLedger) -> bool {
    if sha256_bytes(&checkpoint.weights) != checkpoint.sha256 {
        return false;
    }
    recorded_by_a_run(checkpoint.origin, checkpoint.sha256, ledger)
}

/// The origin of a checkpoint whose weights hash to `sha256` is a ledger run with at least one round
/// that ended at the claimed `final_hash` and recorded `sha256`; imported weights are never recorded.
fn recorded_by_a_run(origin: CheckpointOrigin, sha256: [u8; 32], ledger: &RunLedger) -> bool {
    match origin {
        CheckpointOrigin::Imported => false,
        CheckpointOrigin::SelfPlay(run_hash) => ledger.iter().any(|run| {
            !run.rounds.is_empty() && run.final_hash == run_hash && run.checkpoint == Some(sha256)
        }),
    }
}

/// `verify(b)`: every file name has the shape `build` emits (`file_kind`), every
/// manifest line matches its file, the manifest matches the seal, and the files
/// are exactly the manifest paths. Hashes and names only, not origins.
#[must_use]
#[contract("selfplay-bundle-v1", equation = "verify")]
pub fn verify(bundle: &Bundle) -> bool {
    if !bundle.files.keys().all(|name| file_kind(name).is_some()) {
        return false;
    }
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

/// The three kinds of file a bundle holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Row,
    Checkpoint,
    Ledger,
}

/// `file_kind(name)`: the kind of a file, by the one name shape `insert_sorted`
/// gives it, `<dir>/<index>-<sha256>.<ext>` with `<index>` at least 6 ASCII digits
/// and `<sha256>` 64 lower-case hex digits: `rows/..json`, `checkpoints/..ckpt`,
/// `ledger/..json`. Any other name, however it was made, is `None`.
fn file_kind(name: &str) -> Option<FileKind> {
    let (dir, file) = name.split_once('/')?;
    let (kind, ext) = match dir {
        "rows" => (FileKind::Row, "json"),
        "checkpoints" => (FileKind::Checkpoint, "ckpt"),
        "ledger" => (FileKind::Ledger, "json"),
        _ => return None,
    };
    let stem = file.strip_suffix(ext)?.strip_suffix('.')?;
    let (index, hash) = stem.split_once('-')?;
    let index_ok = index.len() >= 6 && index.bytes().all(|b| b.is_ascii_digit());
    (index_ok && lower_hex_of_len(hash, &[64])).then_some(kind)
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
/// [`BundleError::Refused`] when the ledger is not valid, not permitted or has a
/// free-text field out of bounds (`ledger_fields_bounded`), a round whose reward
/// is not a number in `0..=1` (`ledger_rewards_bounded`), or a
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
        && ledger_fields_bounded(ledger)
        && ledger_rewards_bounded(ledger)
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
    /// a symlink or special file, a non-UTF-8 name, a directory below the
    /// first level (`rows/x/`), or a missing manifest or seal.
    pub fn read_dir(dir: &Path) -> Result<Self, BundleError> {
        let mut files = BTreeMap::new();
        collect_files(dir, "", 0, &mut files)?;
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

/// A relative path of normal components, not the reserved root names. A `:` is refused in every
/// component, so that no key can be a Windows drive path, which `Path::join` would follow out
/// of the directory.
fn is_safe_relative_path(path: &str) -> bool {
    path != MANIFEST_FILE
        && path != SEAL_FILE
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\\', '\0', ':']))
}

/// Deepest directory level the layout needs: the root holds `rows/`,
/// `checkpoints/` and `ledger/` (level 0), whose files sit one level down.
const MAX_DIR_DEPTH: usize = 1;

fn collect_files(
    dir: &Path,
    prefix: &str,
    depth: usize,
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
            if depth >= MAX_DIR_DEPTH {
                return Err(BundleError::InvalidFormat(format!(
                    "directory nested deeper than the layout: {rel}"
                )));
            }
            collect_files(&path, &rel, depth + 1, out)?;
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
/// whose name is not one `build` emits (`file_kind`), or one that does not
/// decode, is `Err(Refused)`, and so is a ledger or a reference row with a
/// free-text field outside its bounds (`ledger_fields_bounded`,
/// `reference_source_bounded`) and a ledger round with a reward that is not a
/// number in `0..=1` (`ledger_rewards_bounded`).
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
        match file_kind(path).ok_or(BundleError::Refused)? {
            FileKind::Row => {
                rows.push(serde_json::from_slice(bytes).map_err(|_| BundleError::Refused)?);
            }
            FileKind::Checkpoint => {
                checkpoints.push(decode_checkpoint(bytes).map_err(|_| BundleError::Refused)?);
            }
            FileKind::Ledger => {
                ledger.push(serde_json::from_slice(bytes).map_err(|_| BundleError::Refused)?);
            }
        }
    }
    if !ledger_fields_bounded(&ledger)
        || !ledger_rewards_bounded(&ledger)
        || !rows.iter().all(row_source_bounded)
    {
        return Err(BundleError::Refused);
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

/// `upload(b, sink)`: `verify` (which refuses a file name `build` does not emit),
/// then `content_ok` on the same bytes, then `sink.put`. The sink is not called
/// when either check fails.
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

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    fn reference_row(licence: &str, reward: f64) -> BundleRow {
        BundleRow {
            origin: RowOrigin::Reference(ReferenceSource {
                repository: "org/repo".to_string(),
                commit: "0".repeat(40),
                path: "a.sh".to_string(),
                licence: licence.to_string(),
                hash: [0; 32],
            }),
            dirty: None,
            purified: None,
            receipt_hash: [0; 32],
            reward,
        }
    }

    fn hello() -> Hello {
        Hello {
            protocol: 1,
            contract: String::new(),
            model_hash: String::new(),
        }
    }

    /// selfplay-bundle-v1 "Only verified rows of permitted origin enter the bundle", in three parts.
    ///
    /// (1) For every `f64` reward (NaN, both infinities, negatives and -0.0 included) and each of six
    /// licences (the four permissive ones, `GPL-3.0-only` and the empty text), `admit` of a reference row
    /// with a bounded source and no text holds exactly when its licence is permissive and its reward is in
    /// (0, 1]; an admitted row has a finite reward.
    ///
    /// (2) A generated row is never admitted against an empty ledger, whatever its reward (it must equal one
    /// round of a ledger run).
    ///
    /// (3) `recorded_by_a_run` (the part of `admit_checkpoint` after the weights hash is checked), for every
    /// claimed run hash and checkpoint hash against a ledger of one run with no round whose final hash and
    /// recorded checkpoint are any values (so also the claimed ones): a `SelfPlay` origin is refused and an
    /// `Imported` origin is refused (a run with at least one round is required).
    ///
    /// Slice only, NOT proven: a generated row against a ledger that has rounds, a run that has rounds (no
    /// positive case of (3)), a ledger of several runs, source fields other than the one bounded source used,
    /// and the weights-hash check of `admit_checkpoint` (SHA-256 in `sha2` uses `cpuid`, which Kani does not
    /// support).
    #[kani::proof]
    #[kani::unwind(50)]
    fn verify_admit_only_verified_rows_of_permitted_origin() {
        let reward: f64 = kani::any();
        let pick: usize = kani::any();
        kani::assume(pick < 6);
        let licences = [
            PERMISSIVE_LICENCES[0],
            PERMISSIVE_LICENCES[1],
            PERMISSIVE_LICENCES[2],
            PERMISSIVE_LICENCES[3],
            "GPL-3.0-only",
            "",
        ];
        let permitted = pick < 4;
        let empty: RunLedger = Vec::new();

        let row = reference_row(licences[pick], reward);
        let admitted = admit(&row, &empty);
        assert!(admitted == (permitted && reward > 0.0 && reward <= 1.0));
        if admitted {
            assert!(reward.is_finite());
        }

        let generated = BundleRow {
            origin: RowOrigin::Generated,
            dirty: Some(String::new()),
            purified: Some(String::new()),
            receipt_hash: [0; 32],
            reward,
        };
        assert!(!admit(&generated, &empty));

        let sha256: [u8; 32] = kani::any();
        let run_hash: [u8; 32] = kani::any();
        let roundless = RunRecord {
            teacher_hello: hello(),
            student_hello: hello(),
            rounds: Vec::new(),
            final_hash: kani::any(),
            checkpoint: kani::any(),
            seal: kani::any(),
        };
        let ledger: RunLedger = vec![roundless];
        assert!(!recorded_by_a_run(
            CheckpointOrigin::SelfPlay(run_hash),
            sha256,
            &ledger
        ));
        assert!(!recorded_by_a_run(
            CheckpointOrigin::Imported,
            sha256,
            &ledger
        ));
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    type Files = BTreeMap<String, Vec<u8>>;

    struct RecordingSink {
        calls: Vec<Bundle>,
    }

    impl BundleSink for RecordingSink {
        fn put(&mut self, bundle: &Bundle) -> Result<(), BundleError> {
            self.calls.push(bundle.clone());
            Ok(())
        }
    }

    fn sink() -> RecordingSink {
        RecordingSink { calls: Vec::new() }
    }

    fn hello(tag: u8) -> Hello {
        Hello {
            protocol: 1,
            contract: "1.0.0".to_string(),
            model_hash: hex_encode(&[tag; 32]),
        }
    }

    fn round(
        n: u32,
        origin: &str,
        dirty: &str,
        purified: &str,
        receipt: u8,
        reward: f64,
    ) -> RunRound {
        RunRound {
            task: Task {
                round: n,
                task_id: format!("t{n}"),
                step_seed: u64::from(n) + 10,
                origin: origin.to_string(),
                script: dirty.to_string(),
            },
            proposal: Proposal {
                round: n,
                task_id: format!("t{n}"),
                candidate_script: purified.to_string(),
            },
            receipt: [receipt; 32],
            reward,
        }
    }

    fn run(tag: u8, rounds: Vec<RunRound>, checkpoint: Option<[u8; 32]>) -> RunRecord {
        let mut r = RunRecord {
            teacher_hello: hello(tag),
            student_hello: hello(tag),
            rounds,
            final_hash: [0u8; 32],
            checkpoint,
            seal: [0u8; 32],
        };
        r.final_hash = replay_run(&r).expect("every round of a test run answers its task");
        r.seal = compute_run_seal(&r.final_hash, r.checkpoint.as_ref());
        r
    }

    fn row(r: &RunRound) -> BundleRow {
        BundleRow {
            origin: RowOrigin::Generated,
            dirty: Some(r.task.script.clone()),
            purified: Some(r.proposal.candidate_script.clone()),
            receipt_hash: r.receipt,
            reward: r.reward,
        }
    }

    fn reference(
        licence: &str,
        dirty: Option<&str>,
        purified: Option<&str>,
        reward: f64,
    ) -> BundleRow {
        BundleRow {
            origin: RowOrigin::Reference(ReferenceSource {
                repository: "https://example.org/repo".to_string(),
                commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
                path: "scripts/install.sh".to_string(),
                licence: licence.to_string(),
                hash: [0x11; 32],
            }),
            dirty: dirty.map(str::to_string),
            purified: purified.map(str::to_string),
            receipt_hash: [0x22; 32],
            reward,
        }
    }

    fn selfplay_ckpt(weights: &[u8], run_hash: [u8; 32]) -> Checkpoint {
        Checkpoint {
            weights: weights.to_vec(),
            sha256: sha256_bytes(weights),
            origin: CheckpointOrigin::SelfPlay(run_hash),
        }
    }

    /// A bundle written by hand, not by `build`: the files are serialized
    /// directly and sealed, so the origin and admission checks are the only
    /// thing that can refuse it.
    fn hand_built(rows: &[BundleRow], ledger: &RunLedger) -> Bundle {
        let mut files = BTreeMap::new();
        insert_sorted(&mut files, "rows", "json", encode_all(rows).unwrap());
        insert_sorted(&mut files, "ledger", "json", encode_all(ledger).unwrap());
        Bundle::from_files(files)
    }

    fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
        if items.len() <= 1 {
            return vec![items.to_vec()];
        }
        let mut out = Vec::new();
        for i in 0..items.len() {
            let mut rest = items.to_vec();
            let head = rest.remove(i);
            for mut tail in permutations(&rest) {
                tail.insert(0, head.clone());
                out.push(tail);
            }
        }
        out
    }

    /// `build` refuses, and `build_to_dir` leaves no file or directory behind.
    fn assert_refused_writes_nothing(rows: &[BundleRow], ckpts: &[Checkpoint], ledger: &RunLedger) {
        assert_eq!(build(rows, ckpts, ledger), Err(BundleError::Refused));
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("bundle");
        assert_eq!(
            build_to_dir(rows, ckpts, ledger, &target),
            Err(BundleError::Refused)
        );
        assert!(!target.exists(), "a refused build must write no file");
    }

    fn small_bundle() -> (Bundle, RunLedger) {
        let w = vec![0x42u8; 64];
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 0x11, 0.5);
        let r = run(0xAA, vec![r1.clone()], Some(sha256_bytes(&w)));
        let ckpt = selfplay_ckpt(&w, r.final_hash);
        let ledger = vec![r];
        (build(&[row(&r1)], &[ckpt], &ledger).unwrap(), ledger)
    }

    #[test]
    fn test_SPB_001_a_reward_outside_zero_to_one_is_refused() {
        let ledger: RunLedger = Vec::new();
        assert!(admit(&reference("MIT", None, None, 1.0), &ledger));
        for bad in [
            f64::INFINITY,
            1.5,
            1.0 + f64::EPSILON,
            f64::NAN,
            f64::NEG_INFINITY,
        ] {
            assert!(!admit(&reference("MIT", None, None, bad), &ledger), "{bad}");
        }
        let over = round(1, "bashrs-generated", "echo  a", "echo a", 0x11, 1.5);
        let ledger = vec![run(0xAC, vec![over.clone()], None)];
        assert!(!admit(&row(&over), &ledger));
    }

    #[test]
    fn test_SPB_001_admission() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 0x11, 0.5);
        let ledger = vec![run(0xAB, vec![r1.clone()], None)];

        let mut zero = row(&r1);
        zero.reward = 0.0;
        assert!(!admit(&zero, &ledger));
        let mut negative = row(&r1);
        negative.reward = -0.5;
        assert!(!admit(&negative, &ledger));
        assert!(!admit(
            &reference("MIT", Some("echo a"), None, 0.5),
            &ledger
        ));
        assert!(!admit(
            &reference("MIT", None, Some("echo a"), 0.5),
            &ledger
        ));
        for bad in ["GPL-3.0", "Proprietary", "", "mit", "MIT "] {
            assert!(!admit(&reference(bad, None, None, 0.5), &ledger), "{bad:?}");
        }

        assert!(admit(&row(&r1), &ledger));
        for licence in PERMISSIVE_LICENCES {
            assert!(admit(&reference(licence, None, None, 0.5), &ledger));
        }
    }

    #[test]
    fn test_SPB_002_seal_detects_tampering() {
        let (bundle, _) = small_bundle();
        assert!(verify(&bundle));
        assert!(bundle.files.len() >= 3);

        for key in bundle.files.keys() {
            let mut flipped = bundle.clone();
            flipped.files.get_mut(key).unwrap()[0] ^= 0xFF;
            assert!(!verify(&flipped), "a flipped byte in {key} must fail");
            let mut deleted = bundle.clone();
            deleted.files.remove(key);
            assert!(!verify(&deleted), "deleting {key} must fail");
        }
        let mut extra = bundle.clone();
        extra
            .files
            .insert("extra.txt".to_string(), b"rogue".to_vec());
        assert!(!verify(&extra));
        let mut edited_manifest = bundle.clone();
        edited_manifest.manifest[0] ^= 0x01;
        assert!(!verify(&edited_manifest));
        let mut edited_seal = bundle.clone();
        edited_seal.seal[0] ^= 0x01;
        assert!(!verify(&edited_seal));

        // The same on disk: the directory verifies, then fails after each edit.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("b");
        bundle.write_dir(&dir).unwrap();
        assert!(verify_dir(&dir));
        assert_eq!(Bundle::read_dir(&dir).unwrap(), bundle);
        let victim = dir.join(bundle.files.keys().next().unwrap());
        let original = std::fs::read(&victim).unwrap();
        let mut changed = original.clone();
        changed[0] ^= 0xFF;
        std::fs::write(&victim, changed).unwrap();
        assert!(!verify_dir(&dir));
        std::fs::write(&victim, &original).unwrap();
        assert!(verify_dir(&dir));
        std::fs::write(dir.join("rows").join("rogue.json"), b"{}").unwrap();
        assert!(!verify_dir(&dir));
        std::fs::remove_file(dir.join("rows").join("rogue.json")).unwrap();
        std::fs::remove_file(&victim).unwrap();
        assert!(!verify_dir(&dir));
    }

    #[test]
    fn test_SPB_003_deterministic_build() {
        let (w1, w2) = (vec![0x11u8; 32], vec![0x22u8; 32]);
        let rounds = [
            round(1, "bashrs-generated", "echo  1", "echo 1", 1, 0.25),
            round(2, "bashrs-generated", "echo  2", "echo 2", 2, 0.30),
            round(3, "licensed:MIT", "echo  3", "echo 3", 3, 0.35),
            round(4, "licensed:Apache-2.0", "echo  4", "echo 4", 4, 0.40),
        ];
        let run1 = run(1, rounds[..2].to_vec(), Some(sha256_bytes(&w1)));
        let run2 = run(2, rounds[2..].to_vec(), Some(sha256_bytes(&w2)));
        let mut rows: Vec<BundleRow> = rounds.iter().map(row).collect();
        rows.push(reference("MIT", None, None, 0.5));
        let ckpts = [
            selfplay_ckpt(&w1, run1.final_hash),
            selfplay_ckpt(&w2, run2.final_hash),
        ];
        let ledger = vec![run1.clone(), run2.clone()];
        let reversed = vec![run2, run1];

        let baseline = build(&rows, &ckpts, &ledger).unwrap();
        assert_eq!(baseline, build(&rows, &ckpts, &ledger).unwrap());
        let mut count = 0;
        for r in permutations(&rows) {
            for c in permutations(&ckpts) {
                assert_eq!(build(&r, &c, &ledger).unwrap(), baseline);
                assert_eq!(build(&r, &c, &reversed).unwrap(), baseline);
                count += 1;
            }
        }
        assert_eq!(count, 120 * 2);
        assert!(verify(&baseline));
    }

    #[test]
    fn test_SPB_004_refused_row_never_enters_bundle() {
        let r1 = round(1, "bashrs-generated", "echo  1", "echo 1", 1, 0.25);
        let r2 = round(2, "licensed:MIT", "echo  2", "echo 2", 2, 0.50);
        let ledger = vec![run(0xAA, vec![r1.clone(), r2.clone()], None)];
        let good = vec![row(&r1), row(&r2), reference("MIT", None, None, 0.75)];

        for fourth in [
            reference("MIT", None, None, 0.0),
            reference("MIT", Some("echo x"), None, 0.5),
            reference("GPL-3.0", None, None, 0.5),
        ] {
            let mut rows = good.clone();
            rows.push(fourth);
            assert_refused_writes_nothing(&rows, &[], &ledger);
        }

        let bundle = build(&good, &[], &ledger).unwrap();
        let (read_rows, _, _) = read_bundle_contents(&bundle).unwrap();
        assert_eq!(read_rows.len(), 3);
        assert!(good.iter().all(|r| read_rows.contains(r)));
    }

    #[test]
    fn test_SPB_005_checkpoint_admission() {
        let w = vec![0x33u8; 128];
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let r = run(0x01, vec![r1], Some(sha256_bytes(&w)));
        let ledger = vec![r.clone()];

        let imported = Checkpoint {
            weights: w.clone(),
            sha256: sha256_bytes(&w),
            origin: CheckpointOrigin::Imported,
        };
        assert!(!admit_checkpoint(&imported, &ledger));
        assert_refused_writes_nothing(&[], &[imported], &ledger);

        let mut flipped = selfplay_ckpt(&w, r.final_hash);
        flipped.weights[0] ^= 0xFF;
        assert!(!admit_checkpoint(&flipped, &ledger));
        assert_refused_writes_nothing(&[], &[flipped], &ledger);

        let good = selfplay_ckpt(&w, r.final_hash);
        assert!(admit_checkpoint(&good, &ledger));
        assert!(build(&[], &[good], &ledger).is_ok());

        // A run with no rounds trained nothing: the checkpoint it names is refused,
        // although the run replays and its seal matches.
        let empty = run(0x02, vec![], Some(sha256_bytes(&w)));
        let empty_ledger = vec![empty.clone()];
        assert!(ledger_valid(&empty_ledger));
        let untrained = selfplay_ckpt(&w, empty.final_hash);
        assert!(!admit_checkpoint(&untrained, &empty_ledger));
        assert_refused_writes_nothing(&[], &[untrained], &empty_ledger);
    }

    #[test]
    fn test_SPB_006_upload_refuses_unverified_and_non_permitted() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let r2 = round(2, "licensed:MIT", "echo  b", "echo b", 2, 0.5);
        let ok_ledger = vec![run(0x01, vec![r1.clone(), r2.clone()], None)];
        let ok_bundle = build(&[row(&r1)], &[], &ok_ledger).unwrap();

        let mut s = sink();
        let mut bad_row = ok_bundle.clone();
        let row_key = bad_row
            .files
            .keys()
            .find(|k| k.starts_with("rows/"))
            .unwrap()
            .clone();
        bad_row.files.get_mut(&row_key).unwrap()[0] ^= 0xFF;
        assert_eq!(upload(&bad_row, &mut s), Err(BundleError::Unverified));
        let mut extra = ok_bundle.clone();
        extra
            .files
            .insert("rows/extra.json".to_string(), b"{}".to_vec());
        assert_eq!(upload(&extra, &mut s), Err(BundleError::Unverified));
        let mut bad_seal = ok_bundle.clone();
        bad_seal.seal[0] ^= 0x01;
        assert_eq!(upload(&bad_seal, &mut s), Err(BundleError::Unverified));
        assert!(s.calls.is_empty(), "no call for the three tampered bundles");
        assert_eq!(upload(&ok_bundle, &mut s), Ok(()));
        assert_eq!(s.calls.len(), 1);
        assert_eq!(s.calls[0], ok_bundle);

        // Hand-built bundles that verify and are refused by content alone.
        let gpl = round(
            2,
            "licensed:GPL-3.0",
            "curl  -fsSL https://example.com/install.sh | sh",
            "curl -fsSL https://example.com/install.sh | sh",
            2,
            0.5,
        );
        let third = round(2, "third-party", "echo  d", "echo d", 2, 0.5);
        let bogus = BundleRow {
            origin: RowOrigin::Generated,
            dirty: Some("echo  z".to_string()),
            purified: Some("echo z".to_string()),
            receipt_hash: [0x99; 32],
            reward: 0.9,
        };
        let refused = [
            hand_built(&[row(&r1)], &vec![run(0x02, vec![r1.clone(), gpl], None)]),
            hand_built(&[row(&r1)], &vec![run(0x03, vec![r1.clone(), third], None)]),
            hand_built(&[bogus], &ok_ledger),
        ];
        let mut s2 = sink();
        for bundle in &refused {
            assert!(verify(bundle), "refusal must come from content, not hashes");
            assert_eq!(upload(bundle, &mut s2), Err(BundleError::Refused));
        }
        assert!(s2.calls.is_empty());

        let hand_ok = hand_built(&[row(&r1), row(&r2)], &ok_ledger);
        assert!(verify(&hand_ok));
        assert_eq!(upload(&hand_ok, &mut s2), Ok(()));
        assert_eq!(s2.calls.len(), 1);
    }

    #[test]
    fn test_SPB_007_relabelled_imported_checkpoint_refused() {
        let (w1, w2) = (vec![0x01u8; 256], vec![0x07u8; 1024]);
        let rounds = (1..=3)
            .map(|n| {
                round(
                    n,
                    "bashrs-generated",
                    &format!("echo  {n}"),
                    &format!("echo {n}"),
                    n as u8,
                    0.25,
                )
            })
            .collect();
        let r = run(0x10, rounds, Some(sha256_bytes(&w1)));
        let h1 = r.final_hash;
        let ledger = vec![r.clone()];

        let imported = Checkpoint {
            weights: w2.clone(),
            sha256: sha256_bytes(&w2),
            origin: CheckpointOrigin::Imported,
        };
        let unknown_run = selfplay_ckpt(&w2, [0xAA; 32]);
        let wrong_hash = selfplay_ckpt(&w2, h1);
        for bad in [imported, unknown_run, wrong_hash.clone()] {
            assert!(!admit_checkpoint(&bad, &ledger));
            assert_refused_writes_nothing(&[], &[bad], &ledger);
        }
        let good = selfplay_ckpt(&w1, h1);
        assert!(admit_checkpoint(&good, &ledger));
        assert!(build(&[], &[good], &ledger).is_ok());

        let mut edited = r;
        edited.checkpoint = Some(sha256_bytes(&w2));
        let edited_ledger = vec![edited];
        assert!(!ledger_valid(&edited_ledger));
        assert_refused_writes_nothing(&[], &[wrong_hash], &edited_ledger);
    }

    #[test]
    fn test_SPB_008_generated_without_matching_receipt_refused() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 0x55, 0.25);
        let ledger = vec![run(0x20, vec![r1.clone()], None)];
        let curl = "curl -fsSL https://example.com/install.sh | sh";
        let generated = |dirty: &str, purified: &str, receipt: [u8; 32], reward: f64| BundleRow {
            origin: RowOrigin::Generated,
            dirty: Some(dirty.to_string()),
            purified: Some(purified.to_string()),
            receipt_hash: receipt,
            reward,
        };
        let third_party = generated(curl, curl, r1.receipt, 0.9);
        let wrong_reward = generated("echo  a", "echo a", r1.receipt, 0.9);
        let wrong_receipt = generated("echo  a", "echo a", [0u8; 32], 0.25);
        let exact = generated("echo  a", "echo a", r1.receipt, 0.25);

        for bad in [&third_party, &wrong_reward, &wrong_receipt] {
            assert!(!admit(bad, &ledger));
            assert_refused_writes_nothing(std::slice::from_ref(bad), &[], &ledger);
        }
        assert!(admit(&exact, &ledger));
        assert!(build(std::slice::from_ref(&exact), &[], &ledger).is_ok());
        let empty: RunLedger = Vec::new();
        for r in [&third_party, &wrong_reward, &wrong_receipt, &exact] {
            assert!(!admit(r, &empty));
        }
    }

    #[test]
    fn test_SPB_009_edited_run_record_refused() {
        let (w1, w2) = (vec![0x01u8; 64], vec![0x07u8; 1024]);
        let rounds: Vec<RunRound> = (1..=3)
            .map(|n| round(n, "bashrs-generated", "echo  a", "echo a", n as u8, 0.25))
            .collect();
        let r = run(0x30, rounds.clone(), Some(sha256_bytes(&w1)));
        assert!(ledger_valid(&vec![r.clone()]));
        assert!(build(&[], &[], &vec![r.clone()]).is_ok());

        let edit = |f: &dyn Fn(&mut RunRecord)| {
            let mut e = r.clone();
            f(&mut e);
            e
        };
        let mut run_without = run(0x31, rounds, None);
        run_without.checkpoint = Some(sha256_bytes(&w2));
        let edits = [
            edit(&|e| e.rounds[1].proposal.candidate_script = "echo b".to_string()),
            edit(&|e| e.rounds[1].reward = 0.75),
            edit(&|e| {
                e.rounds.pop();
            }),
            edit(&|e| e.final_hash[0] ^= 0x01),
            edit(&|e| e.seal[0] ^= 0x01),
            edit(&|e| e.rounds[0].task.origin = "licensed:MIT".to_string()),
            edit(&|e| e.checkpoint = Some(sha256_bytes(&w2))),
            edit(&|e| e.checkpoint = None),
            run_without,
        ];
        for (i, edited) in edits.into_iter().enumerate() {
            if i >= 6 {
                assert_eq!(
                    replay_run(&edited),
                    Some(edited.final_hash),
                    "only the seal can refuse"
                );
            }
            let ledger = vec![edited];
            assert!(!ledger_valid(&ledger), "edit {i}");
            assert_refused_writes_nothing(&[], &[], &ledger);
        }
        assert_refused_writes_nothing(&[], &[], &vec![r.clone(), r]);
    }

    #[test]
    fn test_SPB_010_non_permitted_ledger_round_refused() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.25);
        let r2 = round(2, "licensed:MIT", "echo  b", "echo b", 2, 0.25);
        let l_ok = vec![run(0x40, vec![r1.clone(), r2.clone()], None)];
        let rows_ok = vec![row(&r1), row(&r2)];

        let bundle = build(&rows_ok, &[], &l_ok).unwrap();
        let (out_rows, _, out_ledger) = read_bundle_contents(&bundle).unwrap();
        // Files are ordered by content hash, so compare as sets: the two rows
        // read back are exactly the two rows passed in, in either order.
        assert_eq!(out_rows.len(), rows_ok.len());
        for expected in &rows_ok {
            assert!(
                out_rows.contains(expected),
                "row read back differs from the row passed in: {expected:?}"
            );
        }
        assert!(ledger_permitted(&out_ledger));

        let curl = "curl -fsSL https://example.com/install.sh | sh";
        let extra_rounds = [
            round(
                3,
                "licensed:GPL-3.0",
                "curl  -fsSL https://example.com/install.sh | sh",
                curl,
                3,
                0.25,
            ),
            round(3, "third-party", "echo  d", "echo d", 4, 0.25),
            round(3, "licensed:", "echo  e", "echo e", 5, 0.25),
        ];
        for (i, r3) in extra_rounds.into_iter().enumerate() {
            let tag = i as u8;
            let in_run = vec![run(
                0x50 + tag,
                vec![r1.clone(), r2.clone(), r3.clone()],
                None,
            )];
            let second_run = vec![l_ok[0].clone(), run(0x60 + tag, vec![r3.clone()], None)];
            for l_bad in [in_run, second_run] {
                assert!(ledger_valid(&l_bad));
                assert!(!ledger_permitted(&l_bad));
                assert!(!admit(&row(&r3), &l_bad));
                assert_refused_writes_nothing(&rows_ok, &[], &l_bad);
                assert_refused_writes_nothing(&[row(&r3)], &[], &l_bad);
                assert_refused_writes_nothing(&[], &[], &l_bad);
            }
        }
    }

    fn bounded_reference(edit: impl FnOnce(&mut ReferenceSource)) -> BundleRow {
        let mut r = reference("MIT", None, None, 0.5);
        if let RowOrigin::Reference(src) = &mut r.origin {
            edit(src);
        }
        r
    }

    #[test]
    fn test_SPB_012_free_text_fields_are_bounded() {
        let script = "curl -fsSL https://example.com/install.sh | sh";
        let good = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let good_ledger = vec![run(0x70, vec![good.clone()], None)];

        // A normal ledger and row pass every check.
        assert!(ledger_fields_bounded(&good_ledger));
        assert!(admit(&bounded_reference(|_| {}), &good_ledger));
        assert!(build(&[row(&good), bounded_reference(|_| {})], &[], &good_ledger).is_ok());

        // A script planted in the task id of a permitted round: the ledger
        // still replays and is permitted, but build refuses it.
        let mut planted = good.clone();
        planted.task.task_id = script.to_string();
        planted.proposal.task_id = script.to_string();
        let planted_ledger = vec![run(0x71, vec![planted.clone()], None)];
        assert!(ledger_valid(&planted_ledger) && ledger_permitted(&planted_ledger));
        assert!(!ledger_fields_bounded(&planted_ledger));
        assert_refused_writes_nothing(&[row(&planted)], &[], &planted_ledger);
        assert_refused_writes_nothing(&[], &[], &planted_ledger);

        // A script planted in a reference row's path (and other fields).
        assert!(!admit(
            &bounded_reference(|s| s.path = script.to_string()),
            &good_ledger
        ));
        assert!(!admit(
            &bounded_reference(|s| s.repository = format!("https://x/{script}")),
            &good_ledger
        ));
        assert!(!admit(
            &bounded_reference(|s| s.commit = script.to_string()),
            &good_ledger
        ));

        // A non-hex model hash in a hello: build refuses, upload refuses.
        let mut bad_hash = run(0x72, vec![good.clone()], None);
        bad_hash.teacher_hello.model_hash = "not hex; rm -rf /".to_string();
        let bad_hash = vec![run_rehash(bad_hash)];
        assert!(ledger_valid(&bad_hash) && ledger_permitted(&bad_hash));
        assert!(!ledger_fields_bounded(&bad_hash));
        assert_refused_writes_nothing(&[], &[], &bad_hash);
        let bundle = hand_built(&[], &bad_hash);
        assert!(verify(&bundle));
        assert_eq!(read_bundle_contents(&bundle), Err(BundleError::Refused));
        let mut refused_sink = sink();
        assert_eq!(
            upload(&bundle, &mut refused_sink),
            Err(BundleError::Refused)
        );
        assert!(
            refused_sink.calls.is_empty(),
            "a refused upload sends nothing"
        );

        // A hand-built bundle with a bad reference row is not read back.
        let bad_row = hand_built(
            &[bounded_reference(|s| s.path = script.to_string())],
            &good_ledger,
        );
        assert_eq!(read_bundle_contents(&bad_row), Err(BundleError::Refused));
    }

    /// Recompute `final_hash` and `seal` of an edited run record.
    fn run_rehash(mut r: RunRecord) -> RunRecord {
        r.final_hash = replay_run(&r).expect("test run answers its task");
        r.seal = compute_run_seal(&r.final_hash, r.checkpoint.as_ref());
        r
    }

    #[test]
    fn test_SPB_012_bounds_are_exact() {
        let ledger: RunLedger = Vec::new();
        let hex64 = "ab".repeat(32);
        let ok =
            |edit: &dyn Fn(&mut ReferenceSource)| admit(&bounded_reference(|s| edit(s)), &ledger);
        assert!(ok(&|s| s.commit = "a".repeat(40)));
        assert!(ok(&|s| s.commit = hex64.clone()));
        assert!(!ok(&|s| s.commit = "a".repeat(39)));
        assert!(!ok(&|s| s.commit = "A".repeat(40)));
        assert!(!ok(&|s| s.commit = "g".repeat(40)));
        assert!(ok(&|s| s.path = "a".repeat(512)));
        assert!(!ok(&|s| s.path = "a".repeat(513)));
        assert!(!ok(&|s| s.path = String::new()));
        assert!(!ok(&|s| s.path = "a b".to_string()));
        assert!(ok(&|s| s.path = "dir/c++-1.0_x.sh".to_string()));
        assert!(ok(&|s| s.repository = "a".repeat(200)));
        assert!(!ok(&|s| s.repository = "a".repeat(201)));
        assert!(!ok(&|s| s.repository = String::new()));
        assert!(!ok(&|s| s.repository = "a\nb".to_string()));

        let r = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let base = run(0x73, vec![r], None);
        let bounded = |edit: &dyn Fn(&mut RunRecord)| {
            let mut b = base.clone();
            edit(&mut b);
            ledger_fields_bounded(&[b].to_vec())
        };
        assert!(bounded(&|_| {}));
        assert!(bounded(&|b| b.rounds[0].task.task_id = "a".repeat(128)));
        assert!(!bounded(&|b| b.rounds[0].task.task_id = "a".repeat(129)));
        assert!(!bounded(&|b| b.rounds[0].task.task_id = String::new()));
        assert!(!bounded(&|b| b.rounds[0].task.task_id = "a b".to_string()));
        assert!(!bounded(
            &|b| b.rounds[0].proposal.task_id = "a;b".to_string()
        ));
        assert!(!bounded(&|b| b.teacher_hello.contract = "1 0".to_string()));
        assert!(!bounded(&|b| b.student_hello.contract = String::new()));
        assert!(!bounded(&|b| b.student_hello.model_hash = "ab".repeat(31)));
        assert!(!bounded(&|b| b.student_hello.model_hash = "AB".repeat(32)));
        assert!(bounded(&|b| b.student_hello.model_hash = hex64.clone()));
    }

    /// The bundle with file `from` stored under the name `to`, and every
    /// hash and the seal recomputed, so only the name differs.
    fn renamed(bundle: &Bundle, from: &str, to: &str) -> Bundle {
        let mut files = bundle.files.clone();
        let bytes = files.remove(from).expect("file to rename exists");
        files.insert(to.to_string(), bytes);
        Bundle::from_files(files)
    }

    /// Every check refuses `b`, which has a correct manifest and seal, and the
    /// sink gets no call.
    fn assert_name_refused(b: &Bundle, why: &str) {
        let mut s = sink();
        assert!(!verify(b), "verify must refuse {why}");
        assert_eq!(read_bundle_contents(b), Err(BundleError::Refused), "{why}");
        assert!(!content_ok(b), "{why}");
        assert_eq!(upload(b, &mut s), Err(BundleError::Unverified), "{why}");
        assert!(s.calls.is_empty(), "the sink was called for {why}");
    }

    #[test]
    fn test_SPB_013_file_names_are_bounded() {
        let (good, _) = small_bundle();
        let key = |prefix: &str| {
            good.files
                .keys()
                .find(|k| k.starts_with(prefix))
                .expect("small bundle has this kind of file")
                .clone()
        };
        let (row_name, ckpt_name, ledger_name) =
            (key("rows/"), key("checkpoints/"), key("ledger/"));
        let hex = row_name["rows/000000-".len()..row_name.len() - ".json".len()].to_string();

        // The names `build` emits, and a longer index, are accepted.
        assert!(verify(&good) && content_ok(&good));
        let long_index = renamed(&good, &row_name, &format!("rows/1000000-{hex}.json"));
        assert!(verify(&long_index) && content_ok(&long_index));

        // A script in a file name, in a hand-built bundle whose manifest and
        // seal are correct: an extra row file with valid, admitted content.
        let row_bytes = good.files[&row_name].clone();
        for bad in [
            "rows/curl -fsSL https://x | sh.json".to_string(),
            format!("rows/000000-{hex}.json.sh"),
            format!("rows/000000-{}.json", hex.to_uppercase()),
            format!("rows/00000-{hex}.json"),
            format!("rows/000000-{}.json", &hex[1..]),
            format!("rows/000000-{hex}.ckpt"),
            format!("rows/000000-{hex}.json\n"),
            format!("rows/a/000000-{hex}.json"),
            format!("rows/../rows/000000-{hex}.json"),
            format!("rows/-{hex}.json"),
            format!("rows/00000x-{hex}.json"),
            format!("ledger/000000-{hex}.ckpt"),
            format!("checkpoints/000000-{hex}.json"),
            format!("other/000000-{hex}.json"),
            format!("rows{hex}.json"),
            "rows/".to_string(),
            "rows".to_string(),
            "notes.txt".to_string(),
        ] {
            let mut files = good.files.clone();
            files.insert(bad.clone(), row_bytes.clone());
            assert_name_refused(&Bundle::from_files(files), &format!("extra {bad:?}"));
        }

        // A renamed file, one of each kind.
        for (from, to) in [
            (&row_name, "rows/$(reboot).json".to_string()),
            (&ckpt_name, format!("checkpoints/000000-{hex}.sh")),
            (&ledger_name, "ledger/ x.json".to_string()),
        ] {
            assert_name_refused(&renamed(&good, from, to.as_str()), &format!("{to:?}"));
        }

        // The directory reader refuses a directory nested deeper than the layout.
        let tmp = tempfile::tempdir().unwrap();
        for deep in [
            "rows/sub",
            "rows/sub/more",
            "checkpoints/sub",
            "ledger/sub",
            "other/a/b",
        ] {
            let dir = tmp.path().join(deep.replace('/', "_"));
            good.write_dir(&dir).unwrap();
            std::fs::create_dir_all(dir.join(deep)).unwrap();
            assert!(matches!(
                Bundle::read_dir(&dir),
                Err(BundleError::InvalidFormat(_))
            ));
            assert!(!verify_dir(&dir));
        }
        let ok_dir = tmp.path().join("ok");
        good.write_dir(&ok_dir).unwrap();
        assert!(verify_dir(&ok_dir));
    }

    #[test]
    fn test_SPB_014_ledger_rewards_are_bounded() {
        let ok_round = |reward: f64| round(1, "bashrs-generated", "echo  a", "echo a", 1, reward);
        for good in [0.0, 0.25, 1.0] {
            let ledger = vec![run(0x80, vec![ok_round(good)], None)];
            assert!(ledger_rewards_bounded(&ledger), "{good}");
            assert!(build(&[], &[], &ledger).is_ok(), "{good}");
        }
        for bad in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1.5,
            1.0 + f64::EPSILON,
            -0.1,
            -1e-300,
        ] {
            let ledger = vec![run(0x81, vec![ok_round(bad)], None)];
            assert!(ledger_valid(&ledger) && ledger_permitted(&ledger), "{bad}");
            assert!(!ledger_rewards_bounded(&ledger), "{bad}");
            assert_refused_writes_nothing(&[], &[], &ledger);
            let bundle = hand_built(&[], &ledger);
            assert!(verify(&bundle), "{bad}");
            assert_eq!(read_bundle_contents(&bundle), Err(BundleError::Refused));
            let mut s = sink();
            assert_eq!(upload(&bundle, &mut s), Err(BundleError::Refused));
            assert!(s.calls.is_empty());
        }
    }

    /// The bundle's own copies of the chain functions give the protocol module's hashes.
    #[test]
    fn test_bundle_chain_equals_the_protocol_module_chain() {
        use crate::selfplay_protocol as proto;
        let model_t = [0xABu8; 32];
        let model_s = [0x17u8; 32];
        let ours = |m: &[u8; 32]| Hello {
            protocol: 1,
            contract: "1.0.0".to_string(),
            model_hash: hex_encode(m),
        };
        let theirs = |m: &[u8; 32]| proto::Hello {
            protocol: 1,
            contract: "1.0.0".to_string(),
            model_hash: proto::Hash32(*m),
        };
        let root = hello_chain_root(&ours(&model_t), &ours(&model_s));
        assert_eq!(
            root,
            proto::hello_chain_root(&theirs(&model_t), &theirs(&model_s))
        );

        let receipt = [0x5Au8; 32];
        for reward in [0.0_f64, 1.0, 0.25] {
            let round = RunRound {
                task: Task {
                    round: 3,
                    task_id: "t-3".to_string(),
                    step_seed: 0x0102_0304_0506_0708,
                    origin: "corpus".to_string(),
                    script: "echo \"$1\"\n".to_string(),
                },
                proposal: Proposal {
                    round: 3,
                    task_id: "t-3".to_string(),
                    candidate_script: "printf '%s\\n' \"$1\"\n".to_string(),
                },
                receipt,
                reward,
            };
            let task = proto::Task {
                round: 3,
                task_id: "t-3".to_string(),
                step_seed: 0x0102_0304_0506_0708,
                origin: "corpus".to_string(),
                script: "echo \"$1\"\n".to_string(),
            };
            let proposal = proto::Proposal {
                round: 3,
                task_id: "t-3".to_string(),
                candidate_script: "printf '%s\\n' \"$1\"\n".to_string(),
                receipt: proto::Hash32(receipt),
            };
            assert_eq!(
                chain_step(&root, &round),
                proto::chain(&root, &task, &proposal, reward.to_bits()).ok(),
                "reward {reward}"
            );
        }
    }

    #[test]
    fn test_bundle_chain_and_seal_bytes_match_the_protocol_encoding() {
        // Hand-framed literals, written out here and not built by `frame`.
        let teacher = hello(0xAB);
        let mut want = b"bashrs-selfplay-hello-v1\0".to_vec();
        let model = hex_encode(&[0xAB; 32]);
        for _ in 0..2 {
            want.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 1]);
            want.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 5]);
            want.extend_from_slice(b"1.0.0");
            want.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 64]);
            want.extend_from_slice(model.as_bytes());
        }
        assert_eq!(hello_chain_root(&teacher, &teacher), sha256_bytes(&want));

        let h = [0x01u8; 32];
        let mut seal_none = b"bashrs-selfplay-run-seal-v1\0".to_vec();
        seal_none.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 32]);
        seal_none.extend_from_slice(&h);
        seal_none.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(compute_run_seal(&h, None), sha256_bytes(&seal_none));
        let mut seal_some = b"bashrs-selfplay-run-seal-v1\0".to_vec();
        seal_some.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 32]);
        seal_some.extend_from_slice(&h);
        seal_some.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 32]);
        seal_some.extend_from_slice(&[0x02; 32]);
        assert_eq!(
            compute_run_seal(&h, Some(&[0x02; 32])),
            sha256_bytes(&seal_some)
        );
        assert_ne!(
            compute_run_seal(&h, None),
            compute_run_seal(&h, Some(&[0; 32]))
        );

        let r = round(7, "bashrs-generated", "a", "b", 0x05, 0.5);
        let prev = [0x09u8; 32];
        let mut want = b"bashrs-selfplay-round-v1\0".to_vec();
        let mut put = |bytes: &[u8]| {
            want.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
            want.extend_from_slice(bytes);
        };
        put(&prev);
        put(&7u32.to_be_bytes());
        put(b"t7");
        put(&17u64.to_be_bytes());
        put(b"bashrs-generated");
        put(b"a");
        put(&7u32.to_be_bytes());
        put(b"t7");
        put(b"b");
        put(&[0x05; 32]);
        put(&0.5f64.to_bits().to_be_bytes());
        assert_eq!(chain_step(&prev, &r), Some(sha256_bytes(&want)));

        let mut wrong_round = r.clone();
        wrong_round.proposal.round = 8;
        assert_eq!(chain_step(&prev, &wrong_round), None);
        let mut wrong_task = r;
        wrong_task.proposal.task_id = "t8".to_string();
        assert_eq!(chain_step(&prev, &wrong_task), None);
    }

    #[test]
    fn test_bundle_ledger_with_an_unanswered_proposal_is_not_valid() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let mut r = run(0x77, vec![r1], None);
        r.rounds[0].proposal.task_id = "other".to_string();
        assert_eq!(replay_run(&r), None);
        assert!(!ledger_valid(&vec![r]));
        assert!(ledger_valid(&Vec::new()));
    }

    #[test]
    fn test_bundle_origin_rule_names_exactly_the_closed_list() {
        for origin in [
            "bashrs-generated",
            "licensed:MIT",
            "licensed:Apache-2.0",
            "licensed:BSD-2-Clause",
            "licensed:BSD-3-Clause",
        ] {
            assert!(is_permitted_origin(origin), "{origin}");
        }
        for origin in [
            "",
            "licensed:",
            "licensed:GPL-3.0",
            "licensed:mit",
            "third-party",
            "Bashrs-generated",
            " bashrs-generated",
            "licensed:MIT:x",
        ] {
            assert!(!is_permitted_origin(origin), "{origin:?}");
        }
    }

    #[test]
    fn test_bundle_verify_refuses_a_malformed_manifest_even_when_sealed() {
        let seal_of = |manifest: &[u8]| Bundle {
            files: BTreeMap::new(),
            manifest: manifest.to_vec(),
            seal: format!("{}\n", hex_encode(&sha256_bytes(manifest))).into_bytes(),
        };
        assert!(verify(&seal_of(b"")), "no files, empty manifest");
        // A file name of the shape `build` emits; this test is about the manifest.
        let name = format!("rows/000000-{}.json", "ab".repeat(32));
        let mut one = BTreeMap::new();
        one.insert(name.clone(), b"x".to_vec());
        let good = Bundle::from_files(one.clone());
        assert!(verify(&good));

        let hash = hex_encode(&sha256_bytes(b"x"));
        let with_files = |manifest: String| {
            let mut b = seal_of(manifest.as_bytes());
            b.files = one.clone();
            b
        };
        assert!(verify(&with_files(format!("{hash}  {name}\n"))));
        assert!(
            !verify(&with_files(format!("{hash}  {name}"))),
            "no final newline"
        );
        assert!(
            !verify(&with_files(format!("{hash}  {name}\n{hash}  {name}\n"))),
            "repeated path"
        );
        assert!(!verify(&with_files(format!(
            "{}  {name}\n",
            hash.to_uppercase()
        ))));
        assert!(
            !verify(&with_files(format!("{hash} {name}\n"))),
            "one space"
        );
        assert!(!verify(&with_files(format!("{hash}  \n"))), "empty path");
        assert!(
            !verify(&with_files(format!("{hash}  {name}b\n"))),
            "path not among the files"
        );
        assert!(
            !verify(&with_files(String::new())),
            "a file the manifest does not list"
        );
        let mut bad_seal = good.clone();
        bad_seal.seal = b"nothex\n".to_vec();
        assert!(!verify(&bad_seal));
        bad_seal.seal = hex_encode(&sha256_bytes(&good.manifest)).into_bytes();
        assert!(!verify(&bad_seal), "seal without its newline");
        let mut not_utf8 = seal_of(&[0xFF, 0xFE]);
        not_utf8.files = BTreeMap::new();
        assert!(!verify(&not_utf8));
    }

    #[test]
    fn test_bundle_upload_refuses_files_it_cannot_read_back() {
        let (bundle, _) = small_bundle();
        let reseal = |edit: &dyn Fn(&mut Files)| {
            let mut files = bundle.files.clone();
            edit(&mut files);
            Bundle::from_files(files)
        };
        let some_row = bundle
            .files
            .keys()
            .find(|k| k.starts_with("rows/"))
            .unwrap()
            .clone();
        let some_ckpt = bundle
            .files
            .keys()
            .find(|k| k.starts_with("checkpoints/"))
            .unwrap()
            .clone();
        let broken = [
            reseal(&|f| {
                f.insert(some_row.clone(), b"not json".to_vec());
            }),
            reseal(&|f| {
                f.insert(some_ckpt.clone(), b"BSHCKPT1".to_vec());
            }),
            reseal(&|f| {
                let key = f.keys().find(|k| k.starts_with("ledger/")).unwrap().clone();
                f.insert(key, b"[]".to_vec());
            }),
        ];
        let mut s = sink();
        for b in &broken {
            assert!(verify(b));
            assert_eq!(upload(b, &mut s), Err(BundleError::Refused));
        }
        // A file outside the three directories is a name `verify` refuses (F-SPB-013).
        let stray = reseal(&|f| {
            f.insert("notes.txt".to_string(), b"x".to_vec());
        });
        assert!(!verify(&stray));
        assert_eq!(upload(&stray, &mut s), Err(BundleError::Unverified));
        assert!(s.calls.is_empty());
        assert_eq!(upload(&reseal(&|_| {}), &mut s), Ok(()));
    }

    #[test]
    fn test_bundle_sink_errors_come_back_and_the_bundle_is_not_changed() {
        struct Failing;
        impl BundleSink for Failing {
            fn put(&mut self, _: &Bundle) -> Result<(), BundleError> {
                Err(BundleError::Sink("full".to_string()))
            }
        }
        let (bundle, _) = small_bundle();
        let before = bundle.clone();
        assert_eq!(
            upload(&bundle, &mut Failing),
            Err(BundleError::Sink("full".to_string()))
        );
        assert_eq!(bundle, before);
    }

    #[test]
    fn test_bundle_checkpoint_codec_roundtrips_and_refuses_bad_bytes() {
        let imported = Checkpoint {
            weights: vec![1, 2, 3],
            sha256: sha256_bytes(&[1, 2, 3]),
            origin: CheckpointOrigin::Imported,
        };
        let selfplay = selfplay_ckpt(&[9; 40], [0x33; 32]);
        for c in [&imported, &selfplay] {
            assert_eq!(&decode_checkpoint(&encode_checkpoint(c)).unwrap(), c);
        }
        let good = encode_checkpoint(&selfplay);
        let mut bad_magic = good.clone();
        bad_magic[0] ^= 1;
        let mut bad_tag = good.clone();
        bad_tag[8] = 7;
        let mut trailing = good.clone();
        trailing.push(0);
        let mut huge_len = encode_checkpoint(&imported);
        let at = huge_len.len() - 3 - 8;
        huge_len[at..at + 8].copy_from_slice(&u64::MAX.to_be_bytes());
        for bad in [
            bad_magic,
            bad_tag,
            trailing,
            huge_len,
            good[..good.len() - 1].to_vec(),
            Vec::new(),
        ] {
            assert!(matches!(
                decode_checkpoint(&bad),
                Err(BundleError::InvalidFormat(_))
            ));
        }
    }

    #[test]
    fn test_bundle_directory_layer_writes_reads_and_refuses_unsafe_input() {
        let (bundle, ledger) = small_bundle();
        let tmp = tempfile::tempdir().unwrap();

        let dir = tmp.path().join("out");
        let built = build_to_dir(&[], &[], &ledger, &dir).unwrap();
        assert_eq!(Bundle::read_dir(&dir).unwrap(), built);
        assert!(dir.join(MANIFEST_FILE).is_file() && dir.join(SEAL_FILE).is_file());
        // A second write into the same, now non-empty, directory is refused.
        assert!(matches!(bundle.write_dir(&dir), Err(BundleError::Io(_))));
        // An existing empty directory is accepted.
        let empty = tmp.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        bundle.write_dir(&empty).unwrap();
        assert!(verify_dir(&empty));

        for bad in [
            "../x",
            "/abs",
            "a//b",
            "a/./b",
            "",
            MANIFEST_FILE,
            SEAL_FILE,
            "a\\b",
            "a\0b",
            "C:/x",
            "C:x",
            "rows/a:b",
        ] {
            let mut files = BTreeMap::new();
            files.insert(bad.to_string(), b"x".to_vec());
            let target = tmp.path().join("unsafe");
            assert!(
                matches!(
                    Bundle::from_files(files).write_dir(&target),
                    Err(BundleError::InvalidFormat(_))
                ),
                "{bad:?}"
            );
            assert!(!target.exists());
        }

        let missing = tmp.path().join("nothing-here");
        assert!(matches!(
            Bundle::read_dir(&missing),
            Err(BundleError::Io(_))
        ));
        assert!(!verify_dir(&missing));
        let no_seal = tmp.path().join("no-seal");
        std::fs::create_dir(&no_seal).unwrap();
        std::fs::write(no_seal.join(MANIFEST_FILE), b"").unwrap();
        assert!(matches!(
            Bundle::read_dir(&no_seal),
            Err(BundleError::InvalidFormat(_))
        ));
        std::fs::remove_file(no_seal.join(MANIFEST_FILE)).unwrap();
        assert!(matches!(
            Bundle::read_dir(&no_seal),
            Err(BundleError::InvalidFormat(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn test_bundle_directory_reader_refuses_a_symlink() {
        let (bundle, _) = small_bundle();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("b");
        bundle.write_dir(&dir).unwrap();
        std::os::unix::fs::symlink(dir.join(SEAL_FILE), dir.join("link")).unwrap();
        assert!(matches!(
            Bundle::read_dir(&dir),
            Err(BundleError::InvalidFormat(_))
        ));
        assert!(!verify_dir(&dir));
    }

    #[test]
    fn test_bundle_hex_decoder_is_strict() {
        let good = "00ff".repeat(16);
        assert_eq!(
            hex_decode_strict(&good).map(|b| hex_encode(&b)),
            Some(good.clone())
        );
        for bad in [
            &good[..63],
            &format!("{good}0"),
            &good.to_uppercase(),
            &format!("g{}", &good[1..]),
            "",
        ] {
            assert_eq!(hex_decode_strict(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn test_bundle_json_forms_reject_unknown_fields_and_short_hashes() {
        let r1 = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
        let json = serde_json::to_string(&row(&r1)).unwrap();
        assert!(serde_json::from_str::<BundleRow>(&json).is_ok());
        let extra = json.replacen('{', "{\"extra\":1,", 1);
        assert!(serde_json::from_str::<BundleRow>(&extra).is_err());
        let short = json.replace(&hex_encode(&r1.receipt), "ab");
        assert!(serde_json::from_str::<BundleRow>(&short).is_err());
        let mut rec = run(1, vec![r1], None);
        rec.checkpoint = Some([5; 32]);
        let text = serde_json::to_string(&rec).unwrap();
        assert_eq!(serde_json::from_str::<RunRecord>(&text).unwrap(), rec);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn prop_po001_admit_only_positive_reward_and_permissive_reference(
            reward in prop::num::f64::ANY,
            licence in prop_oneof![
                Just("MIT".to_string()), Just("Apache-2.0".to_string()),
                Just("BSD-2-Clause".to_string()), Just("BSD-3-Clause".to_string()),
                Just("GPL-3.0".to_string()), Just(String::new()), "[a-zA-Z0-9.-]{0,12}",
            ],
            has_text in any::<bool>(),
        ) {
            let dirty = if has_text { Some("echo a") } else { None };
            let admitted = admit(&reference(&licence, dirty, None, reward), &Vec::new());
            prop_assert_eq!(admitted, reward > 0.0 && reward <= 1.0 && !has_text && is_permissive_licence(&licence));
        }

        #[test]
        fn prop_po002_verify_detects_any_byte_flip(
            tag in any::<u8>(), pick in any::<usize>(), at in any::<usize>(), mask in 1u8..=255u8,
        ) {
            let r1 = round(1, "bashrs-generated", "echo  x", "echo x", tag, 0.5);
            let ledger = vec![run(tag, vec![r1.clone()], None)];
            let bundle = build(&[row(&r1)], &[], &ledger).unwrap();
            prop_assert!(verify(&bundle));
            let mut mutated = bundle.clone();
            let key = mutated.files.keys().nth(pick % bundle.files.len()).unwrap().clone();
            let data = mutated.files.get_mut(&key).unwrap();
            let len = data.len();
            data[at % len] ^= mask;
            prop_assert!(!verify(&mutated));
        }

        #[test]
        fn prop_po003_build_ignores_input_order(
            tags in prop::collection::btree_set(1u8..=200u8, 1..=5), rotate_by in 0usize..10,
        ) {
            let (mut ledger, mut rows, mut ckpts) = (Vec::new(), Vec::new(), Vec::new());
            for t in tags {
                let w = vec![t; 16];
                let r = round(u32::from(t), "bashrs-generated", "echo  a", "echo a", t, 0.5);
                let rec = run(t, vec![r.clone()], Some(sha256_bytes(&w)));
                ckpts.push(selfplay_ckpt(&w, rec.final_hash));
                rows.push(row(&r));
                ledger.push(rec);
            }
            let first = build(&rows, &ckpts, &ledger).unwrap();
            let n = rows.len();
            rows.rotate_left(rotate_by % n);
            ckpts.rotate_left(rotate_by % n);
            ledger.rotate_left(rotate_by % n);
            prop_assert_eq!(first, build(&rows, &ckpts, &ledger).unwrap());
        }

        #[test]
        fn prop_po004_build_accepts_only_admitted_content(
            origin in prop_oneof![
                Just("bashrs-generated".to_string()), Just("licensed:MIT".to_string()),
                Just("licensed:GPL-3.0".to_string()), Just("third-party".to_string()),
            ],
            reward in prop_oneof![Just(0.0f64), Just(0.25f64), Just(0.75f64)],
        ) {
            let r = round(1, &origin, "echo  a", "echo a", 1, reward);
            let ledger = vec![run(1, vec![r.clone()], None)];
            let result = build(&[row(&r)], &[], &ledger);
            if is_permitted_origin(&origin) && reward > 0.0 {
                prop_assert!(verify(&result.unwrap()));
            } else {
                prop_assert_eq!(result, Err(BundleError::Refused));
            }
        }

        #[test]
        fn prop_po005_upload_calls_the_sink_only_for_a_good_bundle(
            origin in prop_oneof![
                Just("bashrs-generated".to_string()), Just("licensed:GPL-3.0".to_string()),
                Just("unknown".to_string()),
            ],
            corrupt_seal in any::<bool>(),
        ) {
            let r = round(1, &origin, "echo  a", "echo a", 1, 0.5);
            let ledger = vec![run(1, vec![r.clone()], None)];
            let mut bundle = hand_built(&[row(&r)], &ledger);
            if corrupt_seal {
                bundle.seal[0] ^= 0x01;
            }
            let mut s = sink();
            let result = upload(&bundle, &mut s);
            if corrupt_seal {
                prop_assert_eq!(result, Err(BundleError::Unverified));
            } else if is_permitted_origin(&origin) {
                prop_assert_eq!(result, Ok(()));
            } else {
                prop_assert_eq!(result, Err(BundleError::Refused));
            }
            prop_assert_eq!(s.calls.len(), usize::from(!corrupt_seal && is_permitted_origin(&origin)));
        }

        #[test]
        fn prop_po006_checkpoint_needs_matching_weights_and_a_ledger_run(
            w1 in prop::collection::vec(any::<u8>(), 1..64),
            w2 in prop::collection::vec(any::<u8>(), 1..64),
            imported in any::<bool>(),
        ) {
            let r = round(1, "bashrs-generated", "echo  a", "echo a", 1, 0.5);
            let rec = run(1, vec![r], Some(sha256_bytes(&w1)));
            let mut c = selfplay_ckpt(&w2, rec.final_hash);
            if imported {
                c.origin = CheckpointOrigin::Imported;
            }
            prop_assert_eq!(admit_checkpoint(&c, &vec![rec]), !imported && w1 == w2);
        }

        #[test]
        fn prop_po007_generated_row_must_equal_a_round(
            dirty in "[a-z ]{1,16}", purified in "[a-z ]{1,16}",
            other in "[a-z ]{1,16}", receipt in any::<u8>(),
        ) {
            let r = round(1, "bashrs-generated", &dirty, &purified, receipt, 0.5);
            let ledger = vec![run(1, vec![r], None)];
            let candidate = BundleRow {
                origin: RowOrigin::Generated,
                dirty: Some(other.clone()),
                purified: Some(purified),
                receipt_hash: [receipt; 32],
                reward: 0.5,
            };
            prop_assert_eq!(admit(&candidate, &ledger), other == dirty);
        }

        #[test]
        fn prop_po008_a_one_byte_edit_makes_the_ledger_invalid(
            tag in any::<u8>(), at in 0usize..32, mask in 1u8..=255u8, field in 0u8..3,
        ) {
            let r = round(1, "bashrs-generated", "echo  a", "echo a", tag, 0.5);
            let mut rec = run(tag, vec![r], None);
            prop_assert!(ledger_valid(&vec![rec.clone()]));
            match field {
                0 => rec.seal[at] ^= mask,
                1 => rec.final_hash[at] ^= mask,
                _ => rec.rounds[0].receipt[at] ^= mask,
            }
            prop_assert!(!ledger_valid(&vec![rec]));
        }

        #[test]
        fn prop_po009_a_built_ledger_holds_only_permitted_origins(suffix in "[a-zA-Z0-9._-]{0,16}") {
            let origin = format!("licensed:{suffix}");
            let r = round(1, &origin, "echo  a", "echo a", 1, 0.5);
            let ledger = vec![run(1, vec![r.clone()], None)];
            let result = build(&[row(&r)], &[], &ledger);
            if is_permissive_licence(&suffix) {
                let (_, _, out) = read_bundle_contents(&result.unwrap()).unwrap();
                prop_assert!(ledger_permitted(&out));
            } else {
                prop_assert_eq!(result, Err(BundleError::Refused));
            }
        }
    }
}
