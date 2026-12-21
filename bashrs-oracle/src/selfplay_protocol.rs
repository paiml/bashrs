//! Teacher/student stdio protocol of self-play (GH-1271, GH-1273).
//!
//! Two bashrs processes exchange line-delimited JSON. This module is pure: it
//! spawns nothing and touches no host state. Reading and writing go through
//! generic [`BufRead`] and [`Write`] parameters, so tests use in-memory
//! buffers and a socket pair.
//!
//! Contract: `contracts/selfplay-protocol-v1.yaml`.
//!
//! | equation      | function                     |
//! |---------------|------------------------------|
//! | `decode`      | [`decode`] (and [`encode`])  |
//! | `handshake`   | [`accept`]                   |
//! | `canonical`   | [`canonical`]                |
//! | `chain_root`  | [`hello_chain_root`]         |
//! | `answers`     | [`answers`]                  |
//! | `chain`       | [`chain`]                    |
//! | `step_seed`   | [`step_seed`]                |
//! | `promote`     | [`promote`]                  |
//! | `next_teacher`| [`next_teacher`]             |
//!
//! ## Scope
//!
//! `next_teacher` selects between two [`Candidate`]s whose held-out scores
//! (0 to 200) were computed elsewhere. Computing a score from the hard gates
//! and fixing the held-out task list are GH-1273; the held-out id set that
//! [`audit`] and [`TeacherPlan`] use is the caller's.
//!
//! ## Rules
//!
//! - A message has a fixed set of fields. `encode` writes them in one fixed
//!   order; `decode` accepts any order but refuses unknown, missing and
//!   duplicate fields, an unknown kind and a hash that is not exactly 64
//!   lower-case hex digits.
//! - The receipt chain is a sha256 over the [`canonical`] encoding, never over
//!   JSON text. Every field is framed by its length as a big-endian `u64`.
//! - A student refuses a teacher whose protocol, contract version or model
//!   hash differs, before it sends anything.
//! - A proposal that does not answer its task earns no reward and leaves no
//!   chain entry; the session ends.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::{BufRead, Read, Write};

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

/// Wire protocol version written in every `Hello`.
pub const PROTOCOL_VERSION: u32 = 1;
/// Contract version written in every `Hello`.
pub const CONTRACT_VERSION: &str = "1.0.0";
/// Tag of the chain root hash.
pub const HELLO_TAG: &str = "bashrs-selfplay-hello-v1";
/// Tag of every round hash.
pub const ROUND_TAG: &str = "bashrs-selfplay-round-v1";
/// Number of held-out tasks (`next_teacher` of the contract).
pub const HELDOUT_COUNT: usize = 200;
/// Longest line `read_message` accepts, newline included.
pub const MAX_LINE: usize = 1 << 24;

/// Why a message, a session or a recorded run was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    /// The line is not one message of the schema.
    #[error("malformed message: {0}")]
    Malformed(String),
    /// A hash is not 64 lower-case hex digits.
    #[error("invalid hash: expected 64 lower-case hex digits, got {0:?}")]
    InvalidHash(String),
    /// The two hellos differ in the named field.
    #[error("hello mismatch in {0}")]
    Mismatch(&'static str),
    /// The proposal is not for the task of its round.
    #[error("proposal does not answer the task of round {round}")]
    WrongTask {
        /// Round of the task.
        round: u32,
    },
    /// A held-out task id was offered as a training task.
    #[error("held-out task id in a training round: {0}")]
    HeldoutLeak(String),
    /// A round number is not the next one.
    #[error("round out of order: expected {expected}, got {actual}")]
    RoundOrder {
        /// The round expected.
        expected: u32,
        /// The round seen.
        actual: u32,
    },
    /// A task carries a seed that is not `step_seed(run_seed, round)`.
    #[error("step seed of round {round}: expected {expected}, got {actual}")]
    SeedMismatch {
        /// The round.
        round: u32,
        /// The seed derived from the run seed.
        expected: u64,
        /// The seed seen.
        actual: u64,
    },
    /// A verdict or a bye carries a hash other than the recomputed one.
    #[error("chain hash mismatch in {0}")]
    ChainMismatch(&'static str),
    /// A message of another kind than the state allows.
    #[error("unexpected {got} message, wanted {wanted}")]
    Unexpected {
        /// What the state wanted.
        wanted: &'static str,
        /// What arrived.
        got: &'static str,
    },
    /// The stream ended before the session did.
    #[error("stream ended while waiting for {0}")]
    Eof(&'static str),
    /// A line is longer than [`MAX_LINE`].
    #[error("line longer than {MAX_LINE} bytes")]
    LineTooLong,
    /// Reading or writing failed.
    #[error("io: {0}")]
    Io(String),
    /// More rounds than a `u32` numbers.
    #[error("too many rounds")]
    TooManyRounds,
    /// The held-out run did not have [`HELDOUT_COUNT`] rewards.
    #[error("held-out run has {0} rewards, expected {HELDOUT_COUNT}")]
    HeldoutSize(usize),
    /// A held-out score above [`HELDOUT_COUNT`].
    #[error("held-out score {0} is above {HELDOUT_COUNT}")]
    HeldoutScore(u32),
    /// The held-out id set given to an audit is not [`HELDOUT_COUNT`] ids.
    #[error("held-out id set has {0} ids, expected {HELDOUT_COUNT}")]
    HeldoutSet(usize),
}

// ------------------------------------------------------------------ hashes

/// A sha256 digest. On the wire it is a string of 64 lower-case hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash32(pub [u8; 32]);

impl Hash32 {
    /// The 64 lower-case hex digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(char::from(DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
        }
        out
    }

    /// Parse exactly 64 lower-case hex digits; anything else is an error.
    pub fn from_hex(text: &str) -> Result<Self, ProtocolError> {
        let bad = || ProtocolError::InvalidHash(text.to_string());
        let raw = text.as_bytes();
        if raw.len() != 64 {
            return Err(bad());
        }
        let mut out = [0_u8; 32];
        for (slot, pair) in out.iter_mut().zip(raw.chunks_exact(2)) {
            let hi = nibble(pair[0]).ok_or_else(bad)?;
            let lo = nibble(pair[1]).ok_or_else(bad)?;
            *slot = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

impl Serialize for Hash32 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

struct HashVisitor;

impl Visitor<'_> for HashVisitor {
    type Value = Hash32;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a string of 64 lower-case hex digits")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Hash32, E> {
        Hash32::from_hex(text).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for Hash32 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(HashVisitor)
    }
}

// ---------------------------------------------------------------- messages

/// First message of each side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    /// Wire protocol version.
    pub protocol: u32,
    /// Contract version.
    pub contract: String,
    /// Hash of the model the side runs.
    pub model_hash: Hash32,
}

/// What the teacher sends for one round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Round number, from 1.
    pub round: u32,
    /// Task identifier.
    pub task_id: String,
    /// `step_seed(run_seed, round)`.
    pub step_seed: u64,
    /// Where the script comes from; carried and hashed, not judged here.
    pub origin: String,
    /// The dirty script.
    pub script: String,
}

/// What the student answers for one round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    /// Round the proposal is for.
    pub round: u32,
    /// Task the proposal is for.
    pub task_id: String,
    /// The proposed script.
    pub candidate_script: String,
    /// Hash of the oracle receipt of the proposal.
    pub receipt: Hash32,
}

/// What the teacher answers to a proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// Round the verdict is for.
    pub round: u32,
    /// IEEE-754 bits of the reward.
    pub reward_bits: u64,
    /// Chain hash of the round.
    pub round_hash: Hash32,
}

/// Last message of a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bye {
    /// Chain hash after the last round.
    pub final_hash: Hash32,
}

/// One line on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Message {
    /// Both sides, first.
    Hello(Hello),
    /// Teacher to student.
    Task(Task),
    /// Student to teacher.
    Proposal(Proposal),
    /// Teacher to student.
    Verdict(Verdict),
    /// Teacher to student, last.
    Bye(Bye),
}

impl Message {
    fn kind(&self) -> &'static str {
        match self {
            Self::Hello(_) => "hello",
            Self::Task(_) => "task",
            Self::Proposal(_) => "proposal",
            Self::Verdict(_) => "verdict",
            Self::Bye(_) => "bye",
        }
    }
}

/// One line of JSON with no space outside strings, ended by one newline. Keys
/// come in the order of the struct, so equal messages give equal bytes.
#[must_use]
pub fn encode(message: &Message) -> String {
    // Serialising these types cannot fail: strings, integers and hex text.
    let mut line = serde_json::to_string(message).unwrap_or_default();
    line.push('\n');
    line
}

/// Parse one line, with or without its newline. Unknown, missing and
/// duplicate fields, an unknown kind and a bad hash are errors.
#[contract("selfplay-protocol-v1", equation = "decode")]
pub fn decode(line: &str) -> Result<Message, ProtocolError> {
    let body = line.strip_suffix('\n').unwrap_or(line);
    if body.contains(['\n', '\r']) {
        return Err(ProtocolError::Malformed("more than one line".into()));
    }
    serde_json::from_str(body).map_err(|e| ProtocolError::Malformed(e.to_string()))
}

/// Write one message and flush.
pub fn write_message<W: Write>(out: &mut W, message: &Message) -> Result<(), ProtocolError> {
    out.write_all(encode(message).as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| ProtocolError::Io(e.to_string()))
}

/// Read one message; `None` at the end of the stream.
pub fn read_message<R: BufRead>(input: &mut R) -> Result<Option<Message>, ProtocolError> {
    let mut line = String::new();
    let read = input
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_line(&mut line)
        .map_err(|e| ProtocolError::Io(e.to_string()))?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > MAX_LINE {
        return Err(ProtocolError::LineTooLong);
    }
    if !line.ends_with('\n') {
        return Err(ProtocolError::Eof("the end of a line"));
    }
    decode(&line).map(Some)
}

// --------------------------------------------------------------- handshake

/// Whether two hellos agree on protocol, contract version and model hash.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "handshake")]
pub fn accept(a: &Hello, b: &Hello) -> bool {
    a.protocol == b.protocol && a.contract == b.contract && a.model_hash == b.model_hash
}

/// [`accept`] as a result that names the first differing field.
pub fn check_hello(a: &Hello, b: &Hello) -> Result<(), ProtocolError> {
    if a.protocol != b.protocol {
        return Err(ProtocolError::Mismatch("protocol"));
    }
    if a.contract != b.contract {
        return Err(ProtocolError::Mismatch("contract"));
    }
    if a.model_hash != b.model_hash {
        return Err(ProtocolError::Mismatch("model_hash"));
    }
    Ok(())
}

// --------------------------------------------------------------- canonical

/// A field of a canonical encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field<'a> {
    /// UTF-8 bytes.
    Str(&'a str),
    /// Four big-endian bytes.
    U32(u32),
    /// Eight big-endian bytes.
    U64(u64),
    /// The 32 raw bytes of a hash.
    Hash(&'a [u8; 32]),
}

/// `bytes(f)` of the contract.
#[must_use]
pub fn field_bytes<'a>(field: &Field<'a>) -> Cow<'a, [u8]> {
    match *field {
        Field::Str(text) => Cow::Borrowed(text.as_bytes()),
        Field::U32(n) => Cow::Owned(n.to_be_bytes().to_vec()),
        Field::U64(n) => Cow::Owned(n.to_be_bytes().to_vec()),
        Field::Hash(hash) => Cow::Borrowed(hash.as_slice()),
    }
}

/// `enc(f1, .., fk)`: each field's bytes behind their length as a big-endian
/// `u64`, so no byte can move from one field to the next unnoticed.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "canonical")]
pub fn canonical(fields: &[Field<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        let bytes = field_bytes(field);
        out.extend_from_slice(&u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_be_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

/// `sha256(tag || 0x00 || enc(fields))`.
fn seal(tag: &str, fields: &[Field<'_>]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(tag.as_bytes());
    hasher.update([0_u8]);
    hasher.update(canonical(fields));
    hasher.finalize().into()
}

/// `h[0]`: the hash of the framed teacher hello followed by the framed student hello.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "chain_root")]
pub fn hello_chain_root(teacher: &Hello, student: &Hello) -> [u8; 32] {
    let t_hash = teacher.model_hash.to_hex();
    let s_hash = student.model_hash.to_hex();
    seal(
        HELLO_TAG,
        &[
            Field::U32(teacher.protocol),
            Field::Str(&teacher.contract),
            Field::Str(&t_hash),
            Field::U32(student.protocol),
            Field::Str(&student.contract),
            Field::Str(&s_hash),
        ],
    )
}

// ------------------------------------------------------------------- rounds

/// Whether the proposal is for the round and the task of `task`.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "answers")]
pub fn answers(task: &Task, proposal: &Proposal) -> bool {
    proposal.round == task.round && proposal.task_id == task.task_id
}

/// `Ok(proposal)` when it answers the task, else `Err(WrongTask)`.
pub fn accept_proposal<'p>(
    task: &Task,
    proposal: &'p Proposal,
) -> Result<&'p Proposal, ProtocolError> {
    if answers(task, proposal) {
        Ok(proposal)
    } else {
        Err(ProtocolError::WrongTask { round: task.round })
    }
}

/// `h[n]` from `h[n-1]`, the task, the proposal and the reward bits. A
/// proposal that does not answer the task has no hash.
#[contract("selfplay-protocol-v1", equation = "chain")]
pub fn chain(
    prev: &[u8; 32],
    task: &Task,
    proposal: &Proposal,
    reward_bits: u64,
) -> Result<[u8; 32], ProtocolError> {
    accept_proposal(task, proposal)?;
    Ok(seal(
        ROUND_TAG,
        &[
            Field::Hash(prev),
            Field::U32(task.round),
            Field::Str(&task.task_id),
            Field::U64(task.step_seed),
            Field::Str(&task.origin),
            Field::Str(&task.script),
            Field::U32(proposal.round),
            Field::Str(&proposal.task_id),
            Field::Str(&proposal.candidate_script),
            Field::Hash(&proposal.receipt.0),
            Field::U64(reward_bits),
        ],
    ))
}

/// The SplitMix64 finalizer.
#[must_use]
pub const fn mix(value: u64) -> u64 {
    let mut z = value;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `((mix(run_seed) >> 32) << 32) | n`: the round number is the low half, so
/// no two rounds of one run share a seed.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "step_seed")]
pub const fn step_seed(run_seed: u64, n: u32) -> u64 {
    ((mix(run_seed) >> 32) << 32) | n as u64
}

// ----------------------------------------------------------------- promotion

/// A model as promotion sees it: its hash and its held-out score. The fields
/// are private; [`Candidate::new`] is the only way to build one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    model_hash: Hash32,
    heldout: u32,
}

impl Candidate {
    /// A candidate with `heldout` rewarded held-out tasks; a score above
    /// [`HELDOUT_COUNT`] is an error, so it cannot be built or promoted.
    pub fn new(model_hash: Hash32, heldout: u32) -> Result<Self, ProtocolError> {
        if usize::try_from(heldout).map_or(true, |score| score > HELDOUT_COUNT) {
            return Err(ProtocolError::HeldoutScore(heldout));
        }
        Ok(Self {
            model_hash,
            heldout,
        })
    }

    /// Hash of the model.
    #[must_use]
    pub const fn model_hash(&self) -> Hash32 {
        self.model_hash
    }

    /// Held-out tasks with a reward above 0, from 0 to [`HELDOUT_COUNT`].
    #[must_use]
    pub const fn heldout(&self) -> u32 {
        self.heldout
    }
}

/// Strictly higher held-out score; equal scores do not promote.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "promote")]
pub fn promote(student: &Candidate, teacher: &Candidate) -> bool {
    student.heldout > teacher.heldout
}

/// The model that teaches the next generation: the student when it is
/// promoted, else the teacher unchanged.
#[must_use]
#[contract("selfplay-protocol-v1", equation = "next_teacher")]
pub fn next_teacher(student: Candidate, teacher: Candidate) -> Candidate {
    if promote(&student, &teacher) {
        student
    } else {
        teacher
    }
}

/// Whether a reward counts: a finite value in `(0, 1]`. A reward is defined
/// as a value in `[0, 1]`, so NaN, infinities and values above 1 are not
/// rewarded.
fn is_rewarded(reward: f64) -> bool {
    reward.is_finite() && reward > 0.0 && reward <= 1.0
}

/// `heldout(m)`: how many of the [`HELDOUT_COUNT`] rewards are rewarded (see
/// [`is_rewarded`]). A count of tasks, not a sum of rewards; a proposal that
/// failed a gate has reward 0 and adds nothing. NaN, infinities and values
/// outside `(0, 1]` add nothing. The reward is not range-checked at decode;
/// this is where an out-of-range reward is kept out of the score.
pub fn heldout_score(rewards: &[f64]) -> Result<u32, ProtocolError> {
    if rewards.len() != HELDOUT_COUNT {
        return Err(ProtocolError::HeldoutSize(rewards.len()));
    }
    let count = rewards
        .iter()
        .filter(|reward| is_rewarded(**reward))
        .count();
    u32::try_from(count).map_err(|_| ProtocolError::HeldoutSize(rewards.len()))
}

/// Refuse a training task whose id is held out.
pub fn check_training_task(task_id: &str, heldout: &BTreeSet<String>) -> Result<(), ProtocolError> {
    if heldout.contains(task_id) {
        Err(ProtocolError::HeldoutLeak(task_id.to_string()))
    } else {
        Ok(())
    }
}

// ------------------------------------------------------------------- replay

/// One recorded round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundRecord {
    /// The task the teacher sent.
    pub task: Task,
    /// The proposal the student answered.
    pub proposal: Proposal,
    /// Bits of the reward the teacher recorded.
    pub reward_bits: u64,
}

/// A recorded run: both hellos and every round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRun {
    /// The hello the teacher sent.
    pub teacher: Hello,
    /// The hello the student sent.
    pub student: Hello,
    /// The rounds, in order.
    pub rounds: Vec<RoundRecord>,
}

/// `h[0] ..= h[n]` of a recorded run. A round whose proposal does not answer
/// its task has no hash, so the run does not replay.
pub fn replay(run: &RecordedRun) -> Result<Vec<[u8; 32]>, ProtocolError> {
    let mut heads = vec![hello_chain_root(&run.teacher, &run.student)];
    for round in &run.rounds {
        let prev = heads.last().copied().unwrap_or([0; 32]);
        heads.push(chain(
            &prev,
            &round.task,
            &round.proposal,
            round.reward_bits,
        )?);
    }
    Ok(heads)
}

/// [`replay`] plus the rules of a training run: rounds numbered 1, 2, ..;
/// every seed derived from `run_seed`; no held-out task id. The held-out set
/// is the caller's: the audit refuses a set that is not [`HELDOUT_COUNT`]
/// ids, and checks the rounds against the set it is given, nothing more.
/// Returns the final hash.
pub fn audit(
    run: &RecordedRun,
    run_seed: u64,
    heldout: &BTreeSet<String>,
) -> Result<[u8; 32], ProtocolError> {
    if heldout.len() != HELDOUT_COUNT {
        return Err(ProtocolError::HeldoutSet(heldout.len()));
    }
    for (index, round) in run.rounds.iter().enumerate() {
        let expected = round_number(index)?;
        if round.task.round != expected {
            return Err(ProtocolError::RoundOrder {
                expected,
                actual: round.task.round,
            });
        }
        let seed = step_seed(run_seed, expected);
        if round.task.step_seed != seed {
            return Err(ProtocolError::SeedMismatch {
                round: expected,
                expected: seed,
                actual: round.task.step_seed,
            });
        }
        check_training_task(&round.task.task_id, heldout)?;
    }
    let heads = replay(run)?;
    Ok(heads.last().copied().unwrap_or([0; 32]))
}

fn round_number(index: usize) -> Result<u32, ProtocolError> {
    u32::try_from(index)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or(ProtocolError::TooManyRounds)
}

// ----------------------------------------------------------------- sessions

/// The outcome of a session seen from one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The run as this side saw it.
    pub run: RecordedRun,
    /// `h[0] ..= h[n]`.
    pub heads: Vec<[u8; 32]>,
}

impl Outcome {
    /// The hash after the last round (`h[0]` for no rounds).
    #[must_use]
    pub fn final_hash(&self) -> [u8; 32] {
        self.heads.last().copied().unwrap_or([0; 32])
    }
}

/// A task the teacher will send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    /// Task identifier.
    pub task_id: String,
    /// Where the script comes from.
    pub origin: String,
    /// The dirty script.
    pub script: String,
}

/// What a teacher session needs.
#[derive(Debug, Clone)]
pub struct TeacherPlan<'a> {
    /// The teacher's hello.
    pub hello: Hello,
    /// Seed of the run; every step seed is derived from it.
    pub run_seed: u64,
    /// Held-out task ids; none may be sent.
    pub heldout: &'a BTreeSet<String>,
    /// The tasks, in order.
    pub tasks: &'a [TaskSpec],
}

fn want_hello(message: Option<Message>) -> Result<Hello, ProtocolError> {
    match message {
        Some(Message::Hello(hello)) => Ok(hello),
        Some(other) => Err(ProtocolError::Unexpected {
            wanted: "hello",
            got: other.kind(),
        }),
        None => Err(ProtocolError::Eof("hello")),
    }
}

fn want_proposal(message: Option<Message>) -> Result<Proposal, ProtocolError> {
    match message {
        Some(Message::Proposal(proposal)) => Ok(proposal),
        Some(other) => Err(ProtocolError::Unexpected {
            wanted: "proposal",
            got: other.kind(),
        }),
        None => Err(ProtocolError::Eof("proposal")),
    }
}

fn want_verdict(message: Option<Message>) -> Result<Verdict, ProtocolError> {
    match message {
        Some(Message::Verdict(verdict)) => Ok(verdict),
        Some(other) => Err(ProtocolError::Unexpected {
            wanted: "verdict",
            got: other.kind(),
        }),
        None => Err(ProtocolError::Eof("verdict")),
    }
}

/// One student round: answer the task, read the verdict, check it against the
/// chain, and return the new head with the round's record.
fn student_round<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    prev: &[u8; 32],
    expected_round: u32,
    task: Task,
    propose: &mut impl FnMut(&Task) -> (String, Hash32),
    learn: &mut impl FnMut(&Task, &Verdict),
) -> Result<([u8; 32], RoundRecord), ProtocolError> {
    if task.round != expected_round {
        return Err(ProtocolError::RoundOrder {
            expected: expected_round,
            actual: task.round,
        });
    }
    let (candidate_script, receipt) = propose(&task);
    let proposal = Proposal {
        round: task.round,
        task_id: task.task_id.clone(),
        candidate_script,
        receipt,
    };
    write_message(output, &Message::Proposal(proposal.clone()))?;
    let verdict = want_verdict(read_message(input)?)?;
    let head = chain(prev, &task, &proposal, verdict.reward_bits)?;
    if verdict.round != task.round || verdict.round_hash != Hash32(head) {
        return Err(ProtocolError::ChainMismatch("verdict"));
    }
    learn(&task, &verdict);
    let record = RoundRecord {
        task,
        proposal,
        reward_bits: verdict.reward_bits,
    };
    Ok((head, record))
}

/// Drive the teacher side. `reward` is the reward of a proposal that answered
/// its task; it is called for no other.
pub fn run_teacher<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    plan: &TeacherPlan<'_>,
    mut reward: impl FnMut(&Task, &Proposal) -> f64,
) -> Result<Outcome, ProtocolError> {
    write_message(output, &Message::Hello(plan.hello.clone()))?;
    let student = want_hello(read_message(input)?)?;
    check_hello(&plan.hello, &student)?;
    let mut run = RecordedRun {
        teacher: plan.hello.clone(),
        student,
        rounds: Vec::new(),
    };
    let mut heads = vec![hello_chain_root(&run.teacher, &run.student)];
    for (index, spec) in plan.tasks.iter().enumerate() {
        let n = round_number(index)?;
        check_training_task(&spec.task_id, plan.heldout)?;
        let task = Task {
            round: n,
            task_id: spec.task_id.clone(),
            step_seed: step_seed(plan.run_seed, n),
            origin: spec.origin.clone(),
            script: spec.script.clone(),
        };
        write_message(output, &Message::Task(task.clone()))?;
        let proposal = want_proposal(read_message(input)?)?;
        accept_proposal(&task, &proposal)?;
        let reward_bits = reward(&task, &proposal).to_bits();
        let prev = heads.last().copied().unwrap_or([0; 32]);
        let head = chain(&prev, &task, &proposal, reward_bits)?;
        write_message(
            output,
            &Message::Verdict(Verdict {
                round: n,
                reward_bits,
                round_hash: Hash32(head),
            }),
        )?;
        heads.push(head);
        run.rounds.push(RoundRecord {
            task,
            proposal,
            reward_bits,
        });
    }
    let out = Outcome { run, heads };
    write_message(
        output,
        &Message::Bye(Bye {
            final_hash: Hash32(out.final_hash()),
        }),
    )?;
    Ok(out)
}

/// Drive the student side. It reads the teacher's hello first and refuses a
/// mismatch before it writes anything. `propose` gives the candidate script
/// and the oracle receipt hash for a task.
pub fn run_student<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    hello: &Hello,
    propose: impl FnMut(&Task) -> (String, Hash32),
) -> Result<Outcome, ProtocolError> {
    run_student_observing(input, output, hello, propose, |_, _| {})
}

/// [`run_student`] that also shows the student the verdict of each round. `learn` is called
/// once per round, after the verdict was checked against the chain and before the student reads
/// the next task, so a student can apply the reward of round `n` before it proposes round `n + 1`.
/// It is not called for a verdict the chain refuses.
pub fn run_student_observing<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    hello: &Hello,
    mut propose: impl FnMut(&Task) -> (String, Hash32),
    mut learn: impl FnMut(&Task, &Verdict),
) -> Result<Outcome, ProtocolError> {
    let teacher = want_hello(read_message(input)?)?;
    check_hello(&teacher, hello)?;
    write_message(output, &Message::Hello(hello.clone()))?;
    let mut run = RecordedRun {
        teacher,
        student: hello.clone(),
        rounds: Vec::new(),
    };
    let mut heads = vec![hello_chain_root(&run.teacher, &run.student)];
    loop {
        let prev = heads.last().copied().unwrap_or([0; 32]);
        match read_message(input)? {
            Some(Message::Task(task)) => {
                let expected = round_number(run.rounds.len())?;
                let (head, record) = student_round(
                    input,
                    output,
                    &prev,
                    expected,
                    task,
                    &mut propose,
                    &mut learn,
                )?;
                heads.push(head);
                run.rounds.push(record);
            }
            Some(Message::Bye(bye)) => {
                if bye.final_hash != Hash32(prev) {
                    return Err(ProtocolError::ChainMismatch("bye"));
                }
                return Ok(Outcome { run, heads });
            }
            Some(other) => {
                return Err(ProtocolError::Unexpected {
                    wanted: "task or bye",
                    got: other.kind(),
                })
            }
            None => return Err(ProtocolError::Eof("task or bye")),
        }
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// selfplay-protocol-v1 "Promotion happens only on strict held-out improvement": for every pair of model
    /// hashes and every pair of held-out scores, a candidate is built exactly when its score is at most
    /// `HELDOUT_COUNT` (a higher score is refused, so it cannot be promoted); `promote` holds exactly when the
    /// student's score is strictly higher than the teacher's (never on equal scores, never both ways);
    /// `next_teacher` is then the student, otherwise the teacher unchanged, so the teaching model's held-out
    /// score never falls. Slice only: the decision given two scores. How a score is counted from rewards
    /// (`heldout_score`) and how the held-out task list is fixed are not proven here.
    #[kani::proof]
    fn verify_promotion_only_on_strict_heldout_improvement() {
        let student_hash: [u8; 32] = kani::any();
        let teacher_hash: [u8; 32] = kani::any();
        let student_score: u32 = kani::any();
        let teacher_score: u32 = kani::any();
        let limit = HELDOUT_COUNT as u32;

        let student = Candidate::new(Hash32(student_hash), student_score);
        let teacher = Candidate::new(Hash32(teacher_hash), teacher_score);
        assert!(student.is_ok() == (student_score <= limit));
        assert!(teacher.is_ok() == (teacher_score <= limit));
        let (Ok(student), Ok(teacher)) = (student, teacher) else {
            return;
        };

        let promoted = promote(&student, &teacher);
        assert!(promoted == (student_score > teacher_score));
        if student_score == teacher_score {
            assert!(!promoted);
        }
        assert!(!(promoted && promote(&teacher, &student)));

        let next = next_teacher(student, teacher);
        if promoted {
            assert!(next == student);
        } else {
            assert!(next == teacher);
        }
        assert!(next.heldout() >= teacher_score);
        assert!(next.heldout() <= limit);
    }
}

#[cfg(test)]
#[path = "selfplay_protocol_tests.rs"]
mod tests;
