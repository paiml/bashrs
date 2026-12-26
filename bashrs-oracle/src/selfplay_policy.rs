//! Deterministic fixed-point contextual bandit pass policy (GH-1272).
//!
//! The policy picks which existing purification passes to try, from a fixed-width
//! integer context vector of the script (fork count, word-split sites, bashisms,
//! pipeline depth and a few more counts). It chooses among passes the lint rules
//! already offer as fixes and never writes shell text.
//!
//! Everything here is exact integer arithmetic: no float, no clock, no thread id,
//! no global random number generator. The random draws come from `SplitMix64`
//! seeded by the caller, so a seed and the recorded rounds fix the weight bytes.
//!
//! Contract: `contracts/selfplay-policy-v1.yaml`.
//!
//! - equation `choose` is [`choose`];
//! - equation `update` is [`update`].

use std::io::{Read, Write};

/// Number of arms (sets of purification passes) in the bandit.
pub const ARMS: usize = 8;
/// Width of the integer context vector.
pub const CONTEXT_DIM: usize = 8;
/// Fixed-point unit: 1.0 in parts per million.
pub const FP_ONE: i64 = 1_000_000;
/// Largest absolute weight value (`>= FP_ONE`, so a weight of `FP_ONE` is within it).
pub const WEIGHT_BOUND: i64 = 100 * FP_ONE;
const _: () = assert!(WEIGHT_BOUND >= FP_ONE);
/// Exploration rate in percent.
pub const EPSILON_PERCENT: u64 = 10;

/// Magic bytes of the serialized policy.
pub const POLICY_MAGIC: [u8; 4] = *b"BRSP";
/// Version of the serialized policy.
pub const POLICY_FORMAT_VERSION: u16 = 1;
/// Exact byte length of a serialized policy: magic, version, arms, dimension,
/// rng state, step count, then every weight as little-endian `i64`.
pub const POLICY_BYTE_LEN: usize = 4 + 2 + 2 + 2 + 8 + 8 + ARMS * CONTEXT_DIM * 8;

/// Context vector of one script.
pub type Context = [i32; CONTEXT_DIM];
/// Weights, one row per arm, each value within [`WEIGHT_BOUND`] in absolute value.
pub type Weights = [[i64; CONTEXT_DIM]; ARMS];

/// A purification pass the policy may select: a lint rule that offers an automatic fix.
///
/// The enum names rule codes only. The pass text comes from the rule itself, so the
/// policy cannot emit shell text of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pass {
    /// `SC2086`: quote a variable expansion.
    QuoteVariable,
    /// `SC2046`: quote a command substitution.
    QuoteSubstitution,
    /// `SC2006`: replace backticks by `$(...)`.
    ReplaceBackticks,
    /// `SC2002`: drop a useless `cat`.
    DropUselessCat,
    /// `SC2164`: guard `cd` with `|| exit`.
    GuardCd,
    /// `IDEM001`: `mkdir -p`.
    IdempotentMkdir,
    /// `IDEM002`: `rm -f`.
    IdempotentRm,
    /// `DET001`: remove `$RANDOM`.
    DeterministicRandom,
}

/// Every pass the policy knows.
pub const ALL_PASSES: [Pass; 8] = [
    Pass::QuoteVariable,
    Pass::QuoteSubstitution,
    Pass::ReplaceBackticks,
    Pass::DropUselessCat,
    Pass::GuardCd,
    Pass::IdempotentMkdir,
    Pass::IdempotentRm,
    Pass::DeterministicRandom,
];

impl Pass {
    /// Code of the lint rule that provides this pass.
    #[must_use]
    pub const fn rule_code(self) -> &'static str {
        match self {
            Self::QuoteVariable => "SC2086",
            Self::QuoteSubstitution => "SC2046",
            Self::ReplaceBackticks => "SC2006",
            Self::DropUselessCat => "SC2002",
            Self::GuardCd => "SC2164",
            Self::IdempotentMkdir => "IDEM001",
            Self::IdempotentRm => "IDEM002",
            Self::DeterministicRandom => "DET001",
        }
    }
}

/// The arm table: arm `a` applies the passes of `ARM_TABLE[a]`.
pub const ARM_TABLE: [&[Pass]; ARMS] = [
    &[Pass::QuoteVariable],
    &[Pass::ReplaceBackticks],
    &[Pass::DropUselessCat],
    &[Pass::IdempotentMkdir, Pass::IdempotentRm],
    &[Pass::QuoteVariable, Pass::QuoteSubstitution],
    &[Pass::QuoteVariable, Pass::ReplaceBackticks],
    &[Pass::DropUselessCat, Pass::GuardCd],
    &[Pass::DeterministicRandom, Pass::QuoteVariable],
];

/// Passes of `arm`, or `None` when `arm` is not below [`ARMS`].
#[must_use]
pub fn arm_passes(arm: usize) -> Option<&'static [Pass]> {
    ARM_TABLE.get(arm).copied()
}

/// A reward in parts per million, always within `0..=FP_ONE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FixedReward(i64);

impl FixedReward {
    /// Reward 0.
    pub const ZERO: Self = Self(0);
    /// Reward 1.0.
    pub const ONE: Self = Self(FP_ONE);

    /// Reward from parts per million, clamped into `0..=FP_ONE`.
    #[must_use]
    pub const fn from_ppm(ppm: i64) -> Self {
        if ppm <= 0 {
            Self(0)
        } else if ppm >= FP_ONE {
            Self(FP_ONE)
        } else {
            Self(ppm)
        }
    }

    /// The value in parts per million.
    #[must_use]
    pub const fn ppm(self) -> i64 {
        self.0
    }
}

/// `SplitMix64` generator with explicit state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// Generator whose state is `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The current state.
    #[must_use]
    pub const fn state(self) -> u64 {
        self.state
    }

    /// Next output; the state advances by the golden gamma.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// The first two outputs `(d1, d2)` of `SplitMix64` from state `seed`.
fn draws(seed: u64) -> (u64, u64) {
    let mut rng = SplitMix64::new(seed);
    let d1 = rng.next_u64();
    let d2 = rng.next_u64();
    (d1, d2)
}

/// `explore(seed)`: whether the step with this seed explores.
#[must_use]
pub fn explore(seed: u64) -> bool {
    draws(seed).0 % 100 < EPSILON_PERCENT
}

/// `pick(seed)`: the arm an exploring step takes.
#[must_use]
pub fn pick(seed: u64) -> usize {
    (draws(seed).1 % (ARMS as u64)) as usize
}

/// Exact integer dot product of one arm's weights with the context.
///
/// `i128` holds every product and the sum of `CONTEXT_DIM` of them without overflow.
#[must_use]
pub fn score(arm_weights: &[i64; CONTEXT_DIM], context: &Context) -> i128 {
    arm_weights
        .iter()
        .zip(context.iter())
        .map(|(&w, &x)| i128::from(w) * i128::from(x))
        .sum()
}

/// Whether every weight is within [`WEIGHT_BOUND`] in absolute value.
#[must_use]
pub fn weights_in_bounds(weights: &Weights) -> bool {
    weights
        .iter()
        .flatten()
        .all(|&w| (-WEIGHT_BOUND..=WEIGHT_BOUND).contains(&w))
}

/// Choose an arm in `0..ARMS` from the context, the weights and the step seed.
///
/// With exploration (`d1 mod 100 < EPSILON_PERCENT`) the arm is `d2 mod ARMS`;
/// otherwise it is the lowest arm of highest score.
#[must_use]
#[contract("selfplay-policy-v1", equation = "choose")]
pub fn choose(context: &Context, weights: &Weights, seed: u64) -> usize {
    let (d1, d2) = draws(seed);
    if d1 % 100 < EPSILON_PERCENT {
        return (d2 % (ARMS as u64)) as usize;
    }
    let mut scores = [0_i128; ARMS];
    for (slot, row) in scores.iter_mut().zip(weights.iter()) {
        *slot = score(row, context);
    }
    lowest_best_arm(&scores)
}

/// The lowest arm whose score is the highest of `scores`.
///
/// Split out of [`choose`] so that a proof can state it over every score table without the
/// dot products (the Kani harness of this file does).
#[must_use]
fn lowest_best_arm(scores: &[i128; ARMS]) -> usize {
    let mut best_arm = 0;
    let mut best_score = scores[0];
    for (arm, &s) in scores.iter().enumerate().skip(1) {
        if s > best_score {
            best_score = s;
            best_arm = arm;
        }
    }
    best_arm
}

/// Update the weights of `arm` from the reward; every other arm is copied unchanged.
///
/// `W2[a][i] = clamp(W[a][i] + trunc((r - clamp(score, 0, FP_ONE)) * x[i] /
/// (8 * max(1, sum of x[j]^2))), -WEIGHT_BOUND, WEIGHT_BOUND)`. An `arm` that is not
/// below [`ARMS`] is outside the domain and changes nothing.
#[must_use]
#[contract("selfplay-policy-v1", equation = "update")]
pub fn update(weights: &Weights, context: &Context, arm: usize, reward: FixedReward) -> Weights {
    let mut next = *weights;
    let Some(row) = next.get_mut(arm) else {
        return next;
    };
    let predicted = score(&weights[arm], context).clamp(0, i128::from(FP_ONE));
    let error = i128::from(reward.ppm()) - predicted;
    let norm_sq: i128 = context.iter().map(|&x| i128::from(x) * i128::from(x)).sum();
    let denominator = 8 * norm_sq.max(1);
    let bound = i128::from(WEIGHT_BOUND);
    for (slot, &x) in row.iter_mut().zip(context.iter()) {
        // `/` on integers truncates toward zero, which is the contract's `trunc`.
        let delta = error * i128::from(x) / denominator;
        let moved = (i128::from(*slot) + delta).clamp(-bound, bound);
        *slot = moved as i64;
    }
    next
}

/// Extract the context vector of a script: `[bias, forks, word_split_sites,
/// bashisms, max_pipeline_depth, backtick_pairs, lines, non_idempotent_ops]`.
///
/// Every value is a bounded integer and the result depends on the text alone.
#[must_use]
pub fn featurize(script: &str) -> Context {
    let mut forks = 0_i32;
    let mut splits = 0_i32;
    let mut bashisms = 0_i32;
    let mut max_pipes = 0_i32;
    let mut backticks = 0_i32;
    let mut lines = 0_i32;
    let mut non_idem = 0_i32;
    for raw in script.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let pipes = count_pipes(line);
        lines = (lines + 1).min(256);
        max_pipes = max_pipes.max(pipes).min(32);
        forks = (forks + pipes + count_matches(line, "$(")).min(64);
        splits = (splits + count_unquoted_dollars(line)).min(64);
        bashisms = (bashisms + count_bashisms(line)).min(64);
        backticks = (backticks + count_matches(line, "`") / 2).min(64);
        non_idem = (non_idem + count_non_idempotent(line)).min(64);
    }
    [
        1, forks, splits, bashisms, max_pipes, backticks, lines, non_idem,
    ]
}

/// Number of occurrences of `needle` in `line`, at most 1024.
fn count_matches(line: &str, needle: &str) -> i32 {
    let n = line.matches(needle).count().min(1024);
    i32::try_from(n).unwrap_or(1024)
}

/// Number of `|` that are not part of `||`, at most 1024.
fn count_pipes(line: &str) -> i32 {
    let bytes = line.as_bytes();
    let mut count = 0_i32;
    for (i, &b) in bytes.iter().enumerate() {
        let after_pipe = i > 0 && bytes[i - 1] == b'|';
        let before_pipe = bytes.get(i + 1) == Some(&b'|');
        if b == b'|' && !after_pipe && !before_pipe {
            count = (count + 1).min(1024);
        }
    }
    count
}

/// Number of `$` outside single and double quotes, at most 1024.
fn count_unquoted_dollars(line: &str) -> i32 {
    let mut single = false;
    let mut double = false;
    let mut count = 0_i32;
    for c in line.chars() {
        match c {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '$' if !single && !double => count = (count + 1).min(1024),
            _ => {}
        }
    }
    count
}

/// Bash-only constructs on one line: `[[`, `function name`, `source`.
fn count_bashisms(line: &str) -> i32 {
    i32::from(line.contains("[["))
        + i32::from(line.starts_with("function "))
        + i32::from(line.starts_with("source "))
}

/// Non-idempotent operations on one line: `mkdir` without `-p`, `rm` without `-f`, `>>`.
fn count_non_idempotent(line: &str) -> i32 {
    i32::from(line.contains("mkdir ") && !line.contains("-p"))
        + i32::from(line.contains("rm ") && !line.contains("-f"))
        + i32::from(line.contains(">>"))
}

/// One recorded training round: the script and the reward its chosen arm earned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRound {
    /// Script text of the round.
    pub script: String,
    /// Reward of the round.
    pub reward: FixedReward,
}

/// The learning state: weights, the generator that issues step seeds and a step count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BanditPolicy {
    /// Weights, one row per arm. Private: every weight stays within [`WEIGHT_BOUND`].
    weights: Weights,
    /// Generator of the step seeds.
    rng: SplitMix64,
    /// Number of arms chosen so far.
    steps: u64,
}

/// Why bytes are not a policy.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// Fewer bytes than [`POLICY_BYTE_LEN`].
    #[error("truncated policy: expected {expected} bytes, got {actual}")]
    Truncated {
        /// Expected length.
        expected: usize,
        /// Length read.
        actual: usize,
    },
    /// More bytes than [`POLICY_BYTE_LEN`].
    #[error("oversized policy: expected {expected} bytes, got {actual}")]
    Oversized {
        /// Expected length.
        expected: usize,
        /// Length read.
        actual: usize,
    },
    /// The magic bytes differ.
    #[error("not a policy: bad magic")]
    InvalidMagic,
    /// The format version differs.
    #[error("unsupported policy version {actual}, expected {expected}")]
    UnsupportedVersion {
        /// Version this build reads.
        expected: u16,
        /// Version found.
        actual: u16,
    },
    /// The arm count or dimension differs.
    #[error("policy shape {actual_arms}x{actual_dim}, expected {expected_arms}x{expected_dim}")]
    ShapeMismatch {
        /// Arm count this build uses.
        expected_arms: u16,
        /// Dimension this build uses.
        expected_dim: u16,
        /// Arm count found.
        actual_arms: u16,
        /// Dimension found.
        actual_dim: u16,
    },
    /// A weight is outside [`WEIGHT_BOUND`].
    #[error("weight {value} at arm {arm}, feature {feature} is out of bounds")]
    WeightOutOfBounds {
        /// Arm of the weight.
        arm: usize,
        /// Feature of the weight.
        feature: usize,
        /// The value.
        value: i64,
    },
    /// Reading the bytes failed.
    #[error("reading the policy failed: {0}")]
    Io(String),
}

impl BanditPolicy {
    /// A policy with zero weights whose step seeds come from `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            weights: [[0; CONTEXT_DIM]; ARMS],
            rng: SplitMix64::new(seed),
            steps: 0,
        }
    }

    /// The weights, one row per arm; each is within [`WEIGHT_BOUND`].
    ///
    /// The fields are private, so a caller cannot plant a weight the reader refuses:
    ///
    /// ```compile_fail
    /// let mut p = bashrs_oracle::selfplay_policy::BanditPolicy::new(1);
    /// p.weights[0][0] = i64::MAX;
    /// ```
    #[must_use]
    pub const fn weights(&self) -> &Weights {
        &self.weights
    }

    /// Number of arms chosen so far.
    #[must_use]
    pub const fn steps(&self) -> u64 {
        self.steps
    }

    /// Choose an arm for `context` with the next step seed of the policy.
    pub fn select_arm(&mut self, context: &Context) -> usize {
        let step_seed = self.rng.next_u64();
        self.steps = self.steps.saturating_add(1);
        choose(context, &self.weights, step_seed)
    }

    /// Learn the reward of `arm` on `context`.
    pub fn observe_reward(&mut self, context: &Context, arm: usize, reward: FixedReward) {
        self.weights = update(&self.weights, context, arm, reward);
    }

    /// The policy as bytes: fixed order, little-endian, no padding, no time or host.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(POLICY_BYTE_LEN);
        buf.extend_from_slice(&POLICY_MAGIC);
        buf.extend_from_slice(&POLICY_FORMAT_VERSION.to_le_bytes());
        buf.extend_from_slice(&(ARMS as u16).to_le_bytes());
        buf.extend_from_slice(&(CONTEXT_DIM as u16).to_le_bytes());
        buf.extend_from_slice(&self.rng.state().to_le_bytes());
        buf.extend_from_slice(&self.steps.to_le_bytes());
        for w in self.weights.iter().flatten() {
            buf.extend_from_slice(&w.to_le_bytes());
        }
        buf
    }

    /// Write [`Self::to_bytes`] to `writer`.
    ///
    /// # Errors
    ///
    /// The error of the writer.
    pub fn write_to<W: Write>(&self, writer: &mut W) -> std::io::Result<()> {
        writer.write_all(&self.to_bytes())
    }

    /// Read a policy back; refuses a wrong length, magic, version, shape or weight.
    ///
    /// # Errors
    ///
    /// A [`PolicyError`] naming the first fault.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PolicyError> {
        check_header(bytes)?;
        let rng_state = u64::from_le_bytes(array_at(bytes, 10)?);
        let steps = u64::from_le_bytes(array_at(bytes, 18)?);
        let mut weights = [[0_i64; CONTEXT_DIM]; ARMS];
        for (arm, row) in weights.iter_mut().enumerate() {
            for (feature, slot) in row.iter_mut().enumerate() {
                let at = 26 + (arm * CONTEXT_DIM + feature) * 8;
                let value = i64::from_le_bytes(array_at(bytes, at)?);
                if !(-WEIGHT_BOUND..=WEIGHT_BOUND).contains(&value) {
                    return Err(PolicyError::WeightOutOfBounds {
                        arm,
                        feature,
                        value,
                    });
                }
                *slot = value;
            }
        }
        Ok(Self {
            weights,
            rng: SplitMix64::new(rng_state),
            steps,
        })
    }

    /// Read at most [`POLICY_BYTE_LEN`] plus one byte from `reader`, then [`Self::from_bytes`].
    ///
    /// # Errors
    ///
    /// A [`PolicyError`]; a failing reader gives [`PolicyError::Io`].
    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, PolicyError> {
        let mut buf = Vec::with_capacity(POLICY_BYTE_LEN + 1);
        reader
            .by_ref()
            .take(POLICY_BYTE_LEN as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|e| PolicyError::Io(e.to_string()))?;
        Self::from_bytes(&buf)
    }
}

/// `N` bytes of `bytes` from `at`, or the truncation error.
fn array_at<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], PolicyError> {
    let truncated = || PolicyError::Truncated {
        expected: POLICY_BYTE_LEN,
        actual: bytes.len(),
    };
    let slice = bytes.get(at..at + N).ok_or_else(truncated)?;
    slice.try_into().map_err(|_| truncated())
}

/// Length, magic, version and shape of serialized policy bytes.
fn check_header(bytes: &[u8]) -> Result<(), PolicyError> {
    let actual = bytes.len();
    if actual < POLICY_BYTE_LEN {
        return Err(PolicyError::Truncated {
            expected: POLICY_BYTE_LEN,
            actual,
        });
    }
    if actual > POLICY_BYTE_LEN {
        return Err(PolicyError::Oversized {
            expected: POLICY_BYTE_LEN,
            actual,
        });
    }
    if bytes[0..4] != POLICY_MAGIC {
        return Err(PolicyError::InvalidMagic);
    }
    let version = u16::from_le_bytes(array_at(bytes, 4)?);
    if version != POLICY_FORMAT_VERSION {
        return Err(PolicyError::UnsupportedVersion {
            expected: POLICY_FORMAT_VERSION,
            actual: version,
        });
    }
    let arms = u16::from_le_bytes(array_at(bytes, 6)?);
    let dim = u16::from_le_bytes(array_at(bytes, 8)?);
    if usize::from(arms) != ARMS || usize::from(dim) != CONTEXT_DIM {
        return Err(PolicyError::ShapeMismatch {
            expected_arms: ARMS as u16,
            expected_dim: CONTEXT_DIM as u16,
            actual_arms: arms,
            actual_dim: dim,
        });
    }
    Ok(())
}

/// Train a fresh policy over the recorded rounds: each round chooses an arm for its
/// script with the policy's next step seed and learns the recorded reward for it.
///
/// The result is a pure function of `rounds` and `seed`.
#[must_use]
pub fn train(rounds: &[RecordedRound], seed: u64) -> BanditPolicy {
    let mut policy = BanditPolicy::new(seed);
    for round in rounds {
        let context = featurize(&round.script);
        let arm = policy.select_arm(&context);
        policy.observe_reward(&context, arm, round.reward);
    }
    policy
}

/// Serialize a policy; identical policies give identical bytes.
#[must_use]
pub fn serialize(policy: &BanditPolicy) -> Vec<u8> {
    policy.to_bytes()
}

/// Read a policy from the bytes [`serialize`] wrote.
///
/// # Errors
///
/// A [`PolicyError`] naming the first fault.
pub fn deserialize(bytes: &[u8]) -> Result<BanditPolicy, PolicyError> {
    BanditPolicy::from_bytes(bytes)
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// selfplay-policy-v1 "The policy choice is a valid arm": for every table of eight scores, the arm that
    /// `choose` takes when it does not explore (`lowest_best_arm`) is below `ARMS`, no arm scores above it and
    /// no lower arm ties it (the lowest arm of highest score); and for every seed the explored arm `pick(seed)`
    /// is below `ARMS` and names a pass set. Slice only: the dot products (`score`, i128 arithmetic) are not
    /// modelled, because a harness over `choose` itself with symbolic weights returned no verdict in 900 s;
    /// the glue of `choose` (explore or take the best arm) is not proven.
    #[kani::proof]
    #[kani::unwind(10)]
    fn verify_chosen_arm_is_valid_and_is_the_lowest_best() {
        let scores: [i128; ARMS] = kani::any();
        let arm = lowest_best_arm(&scores);
        assert!(arm < ARMS);
        let mut other = 0;
        while other < ARMS {
            assert!(scores[other] <= scores[arm]);
            if other < arm {
                assert!(scores[other] < scores[arm]);
            }
            other += 1;
        }

        let seed: u64 = kani::any();
        let picked = pick(seed);
        assert!(picked < ARMS);
        assert!(arm_passes(picked).is_some());
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use std::fs;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};

    use proptest::prelude::*;
    use proptest::test_runner::TestRunner;
    use sha2::{Digest, Sha256};

    use super::*;

    // ---- reference implementations, written from the contract alone ----

    /// `SplitMix64` as published (Vigna), on a plain `u64` state.
    fn ref_splitmix(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn ref_score(w: &[i64; CONTEXT_DIM], x: &Context) -> i128 {
        (0..CONTEXT_DIM)
            .map(|i| i128::from(w[i]) * i128::from(x[i]))
            .sum()
    }

    /// `choose` as the formula of the contract states it, from `x`, `W` and `seed` alone.
    fn ref_choose(x: &Context, w: &Weights, seed: u64) -> usize {
        let mut state = seed;
        let d1 = ref_splitmix(&mut state);
        let d2 = ref_splitmix(&mut state);
        if d1 % 100 < 10 {
            return (d2 % 8) as usize;
        }
        let scores: Vec<i128> = (0..8).map(|a| ref_score(&w[a], x)).collect();
        let top = *scores.iter().max().expect("eight arms");
        (0..8).find(|&a| scores[a] == top).expect("a max exists")
    }

    /// One weight of `update` as the formula states it.
    fn ref_new_weight(w: i64, x_i: i32, score: i128, r: i64, norm_sq: i128) -> i64 {
        let pred = score.clamp(0, 1_000_000);
        let numerator = (i128::from(r) - pred) * i128::from(x_i);
        let denominator = 8 * norm_sq.max(1);
        // truncate toward zero: divide magnitudes, restore the sign
        let magnitude = numerator.abs() / denominator;
        let step = if numerator < 0 { -magnitude } else { magnitude };
        let bound = i128::from(100_000_000_i64);
        (i128::from(w) + step).clamp(-bound, bound) as i64
    }

    fn ref_update(w: &Weights, x: &Context, a: usize, r: i64) -> Weights {
        let mut out = *w;
        let score = ref_score(&w[a], x);
        let norm_sq: i128 = x.iter().map(|&v| i128::from(v) * i128::from(v)).sum();
        for i in 0..CONTEXT_DIM {
            out[a][i] = ref_new_weight(w[a][i], x[i], score, r, norm_sq);
        }
        out
    }

    // ---- strategies ----

    fn arb_context() -> impl Strategy<Value = Context> {
        let value = prop_oneof![-3_i32..=3, any::<i32>()];
        prop::array::uniform8(value)
    }

    fn arb_weight() -> impl Strategy<Value = i64> {
        prop_oneof![
            -5_i64..=5,
            -WEIGHT_BOUND..=WEIGHT_BOUND,
            Just(WEIGHT_BOUND),
            Just(-WEIGHT_BOUND),
            Just(FP_ONE),
        ]
    }

    fn arb_weights() -> impl Strategy<Value = Weights> {
        // Built from a Vec: the 64 nested value trees of an array-of-arrays strategy
        // overflow the 2 MiB test-thread stack in a debug build.
        prop::collection::vec(arb_weight(), ARMS * CONTEXT_DIM).prop_map(|flat| {
            let mut w: Weights = [[0; CONTEXT_DIM]; ARMS];
            for (i, v) in flat.into_iter().enumerate() {
                w[i / CONTEXT_DIM][i % CONTEXT_DIM] = v;
            }
            w
        })
    }

    fn arb_rounds() -> impl Strategy<Value = Vec<RecordedRound>> {
        let round = (any::<String>(), 0_i64..=FP_ONE).prop_map(|(script, ppm)| RecordedRound {
            script,
            reward: FixedReward::from_ppm(ppm),
        });
        prop::collection::vec(round, 0..=12)
    }

    /// Run `body` over the strategy with the fixed seed of `TestRunner::deterministic`.
    fn run_cases<S: Strategy>(strategy: &S, body: impl Fn(S::Value) -> Result<(), TestCaseError>) {
        let mut runner = TestRunner::deterministic();
        if let Err(e) = runner.run(strategy, body) {
            panic!("{e}");
        }
    }

    fn seed_where(explores: bool) -> u64 {
        (0_u64..10_000)
            .find(|&s| {
                let mut st = s;
                (ref_splitmix(&mut st) % 100 < 10) == explores
            })
            .expect("such a seed exists below 10000")
    }

    // ---- F-SPP-001 ----

    /// F-SPP-001 (PO-001): valid, deterministic choice, equal to the formula.
    #[test]
    fn test_SPP_001_valid_deterministic_choice() {
        // The reference generator is the published SplitMix64: pin its first outputs
        // from state 0 so a wrong constant in either copy is caught.
        let mut st = 0_u64;
        assert_eq!(ref_splitmix(&mut st), 0xE220_A839_7B1D_CDAF);
        assert_eq!(ref_splitmix(&mut st), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(ref_splitmix(&mut st), 0x06C4_5D18_8009_454F);
        let mut generator = SplitMix64::new(0);
        assert_eq!(generator.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(generator.state(), 0x9E37_79B9_7F4A_7C15);

        let calm = seed_where(false);
        let wild = seed_where(true);
        let x: Context = [1, 2, 0, -1, 3, 0, 1, 0];
        let zeros: Weights = [[0; CONTEXT_DIM]; ARMS];
        assert_eq!(choose(&x, &zeros, calm), 0, "all weights 0, no exploration");

        let mut tied = zeros;
        tied[2][0] = 500_000;
        tied[5][0] = 500_000;
        tied[1][0] = 499_999;
        assert_eq!(choose(&x, &tied, calm), 2, "arms 2 and 5 tie, lowest wins");

        let mut other = zeros;
        other[7][0] = WEIGHT_BOUND;
        let mut st = wild;
        let _ = ref_splitmix(&mut st);
        let explored = (ref_splitmix(&mut st) % 8) as usize;
        assert_eq!(choose(&x, &tied, wild), explored);
        assert_eq!(choose(&x, &other, wild), explored, "exploration ignores W");
        assert_eq!(choose(&[0; CONTEXT_DIM], &other, wild), explored, "and x");

        run_cases(
            &(arb_context(), arb_weights(), any::<u64>()),
            |(x, w, seed)| {
                let a = choose(&x, &w, seed);
                prop_assert!(a < ARMS);
                prop_assert_eq!(a, ref_choose(&x, &w, seed));
                prop_assert_eq!(a, choose(&x, &w, seed));
                Ok(())
            },
        );
    }

    // ---- F-SPP-002 ----

    /// F-SPP-002 (PO-002): local, finite update, equal to the formula, at the bound too.
    #[test]
    fn test_SPP_002_local_finite_update() {
        // w[3][0] sits at the bound and the formula pushes it higher: it must stay.
        let mut w: Weights = [[0; CONTEXT_DIM]; ARMS];
        w[3][0] = WEIGHT_BOUND;
        w[3][1] = -WEIGHT_BOUND;
        w[6][2] = 123_456;
        let x: Context = [1, 1, 0, 0, 0, 0, 0, 0];
        // score 0, r = FP_ONE, sum of squares 2: step 1000000 / 16 = 62500 for both.
        assert_eq!(ref_update(&w, &x, 3, FP_ONE)[3][0], WEIGHT_BOUND);
        let w2 = update(&w, &x, 3, FixedReward::ONE);
        assert_eq!(
            w2[3][0], WEIGHT_BOUND,
            "pushed above the bound, stays at it"
        );
        assert_eq!(w2[3][1], -WEIGHT_BOUND + 62_500);
        assert!(weights_in_bounds(&w2));
        for b in (0..ARMS).filter(|&b| b != 3) {
            assert_eq!(w2[b], w[b], "arm {b} must be bit-identical");
        }
        // a weight at the bottom bound that the formula moves up leaves the bound
        let mut low: Weights = [[0; CONTEXT_DIM]; ARMS];
        low[0][0] = -WEIGHT_BOUND;
        let y: Context = [-1, 0, 0, 0, 0, 0, 0, 0];
        // score = WEIGHT_BOUND, clamp = FP_ONE, r = 0: step = -1000000 * -1 / 8 = +125000
        let moved = update(&low, &y, 0, FixedReward::ZERO);
        assert_eq!(moved[0][0], -WEIGHT_BOUND + 125_000);
        // the bottom bound: a weight at -WEIGHT_BOUND pushed lower stays there
        let mut floor: Weights = [[0; CONTEXT_DIM]; ARMS];
        floor[0][0] = -WEIGHT_BOUND;
        floor[0][1] = WEIGHT_BOUND;
        let z: Context = [1, 2, 0, 0, 0, 0, 0, 0];
        // score = WEIGHT_BOUND, clamp = FP_ONE, r = 0, sum of squares 5: step_0 = -1000000 / 40 = -25000
        assert_eq!(ref_update(&floor, &z, 0, 0)[0][0], -WEIGHT_BOUND);
        let held = update(&floor, &z, 0, FixedReward::ZERO);
        assert_eq!(
            held[0][0], -WEIGHT_BOUND,
            "pushed below the bound, stays at it"
        );
        assert_eq!(held[0][1], WEIGHT_BOUND - 50_000);
        // an arm outside the domain changes nothing
        assert_eq!(update(&w, &x, ARMS, FixedReward::ONE), w);

        run_cases(
            &(arb_weights(), arb_context(), 0..ARMS, 0_i64..=FP_ONE),
            |(w, x, a, r)| {
                let w2 = update(&w, &x, a, FixedReward::from_ppm(r));
                prop_assert!(weights_in_bounds(&w2));
                prop_assert_eq!(w2, ref_update(&w, &x, a, r));
                for b in (0..ARMS).filter(|&b| b != a) {
                    prop_assert_eq!(w2[b], w[b]);
                }
                Ok(())
            },
        );
    }

    // ---- F-SPP-003 ----

    fn rules_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../rash/src/linter/rules")
    }

    /// `source` with every `/* ... */` comment removed; an unclosed one runs to the end.
    fn without_block_comments(source: &str) -> String {
        let mut kept = String::new();
        let mut rest = source;
        while let Some(start) = rest.find("/*") {
            kept.push_str(&rest[..start]);
            rest = match rest[start + 2..].find("*/") {
                Some(end) => &rest[start + 2 + end + 2..],
                None => "",
            };
        }
        kept.push_str(rest);
        kept
    }

    /// Whether the lint rule `code` exists in the rules directory `dir`: its module
    /// is declared there and its source builds at least one automatic fix.
    fn rule_offers_fix(dir: &Path, code: &str) -> bool {
        let module = code.to_ascii_lowercase();
        let declaration = format!("pub mod {module};");
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        let mut declared = false;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "rs") && !declared {
                let text = fs::read_to_string(&path).unwrap_or_default();
                declared = text.lines().any(|l| l.trim() == declaration);
            }
        }
        let source = fs::read_to_string(dir.join(format!("{module}.rs"))).unwrap_or_default();
        // Only rule code counts: drop block comments, stop at the first line that
        // starts a `#[cfg(test)]` item, drop `//` comments.
        let builds_fix = without_block_comments(&source)
            .lines()
            .take_while(|l| !l.trim_start().starts_with("#[cfg(test)]"))
            .any(|l| {
                l.split("//")
                    .next()
                    .unwrap_or_default()
                    .contains(".with_fix(")
            });
        declared && builds_fix
    }

    /// F-SPP-003 (PO-003): every pass of every arm is a lint rule of the purifier with a fix.
    #[test]
    fn test_SPP_003_arms_are_existing_passes() {
        let dir = rules_dir();
        assert!(dir.is_dir(), "rules directory {dir:?} must exist");
        assert_eq!(ARM_TABLE.len(), ARMS);
        for arm in 0..ARMS {
            let passes = arm_passes(arm).expect("every arm below ARMS has passes");
            assert!(!passes.is_empty(), "arm {arm} names no pass");
            let mut seen = passes.to_vec();
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len(), passes.len(), "arm {arm} repeats a pass");
            for pass in passes {
                let code = pass.rule_code();
                assert!(
                    rule_offers_fix(&dir, code),
                    "arm {arm}: pass {pass:?} (rule {code}) is not a rule with a fix"
                );
            }
        }
        assert!(arm_passes(ARMS).is_none());
        for pass in ALL_PASSES {
            assert!(rule_offers_fix(&dir, pass.rule_code()), "{pass:?}");
        }
        // the check itself must be able to refuse
        assert!(
            !rule_offers_fix(&dir, "NOSUCH999"),
            "an unknown rule is refused"
        );
        assert!(
            !rule_offers_fix(&dir, "sc2155"),
            "a rule without a fix is refused"
        );
        assert!(!rule_offers_fix(&dir.join("absent"), "SC2086"));
        let planted = tempfile::tempdir().expect("temp dir");
        fs::write(planted.path().join("mod.rs"), "pub mod x1;\n").expect("write");
        fs::write(planted.path().join("x1.rs"), "fn check() {}\n").expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "declared, but no fix"
        );
        fs::write(planted.path().join("x1.rs"), "// d.with_fix(f);\n").expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "a fix named only in a comment is not a fix"
        );
        fs::write(
            planted.path().join("x1.rs"),
            "fn check() {}\n#[cfg(test)]\nmod tests { fn t() { d.with_fix(f); } }\n",
        )
        .expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "a fix built only in test code is not a fix"
        );
        fs::write(
            planted.path().join("x1.rs"),
            "fn check() {}\n/* d.with_fix(f); */\n/*\n d.with_fix(f);\n*/\n",
        )
        .expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "a fix named only in a block comment is not a fix"
        );
        fs::write(
            planted.path().join("x1.rs"),
            "fn check() {}\n#[cfg(test)] mod tests { fn t() { d.with_fix(f); } }\n",
        )
        .expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "a test module opened on the attribute line is still test code"
        );
        fs::write(
            planted.path().join("x1.rs"),
            "/* note */ d.with_fix(f); /* note */\n",
        )
        .expect("write");
        assert!(
            rule_offers_fix(planted.path(), "X1"),
            "code between two block comments still counts"
        );
        fs::write(planted.path().join("x1.rs"), "d.with_fix(f);\n").expect("write");
        assert!(rule_offers_fix(planted.path(), "X1"));
        fs::write(planted.path().join("mod.rs"), "// nothing\n").expect("write");
        assert!(
            !rule_offers_fix(planted.path(), "X1"),
            "fix, but not declared"
        );
    }

    // ---- F-SPP-004 ----

    fn sample_rounds() -> Vec<RecordedRound> {
        let round = |script: &str, ppm: i64| RecordedRound {
            script: script.to_string(),
            reward: FixedReward::from_ppm(ppm),
        };
        vec![
            round("cat a.txt | grep foo | wc -l\n", 750_000),
            round("if [[ $x == 1 ]]; then echo `date`; fi\n", 0),
            round("mkdir /tmp/work\nrm /tmp/work/a\n", 400_000),
            round("printf '%s\\n' \"$1\"\n", FP_ONE),
            round("echo $RANDOM >> out.log\n", 250_000),
        ]
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// F-SPP-004 (PO-005): same rounds and seed give the same weight bytes, in any process.
    #[test]
    fn test_SPP_004_same_seed_same_weights() {
        let rounds = sample_rounds();
        let first = serialize(&train(&rounds, 0xCAFE_1272));
        let second = serialize(&train(&rounds, 0xCAFE_1272));
        assert_eq!(first, second);
        assert_eq!(first.len(), POLICY_BYTE_LEN);
        assert_ne!(
            first,
            serialize(&train(&rounds, 0xCAFE_1273)),
            "the seed matters"
        );
        // A digest fixed in the source is what a second process must reproduce.
        assert_eq!(
            hex(&Sha256::digest(&first)),
            GOLDEN_SHA256,
            "serialized weights changed; if intended, update GOLDEN_SHA256"
        );
        let mut sink = Vec::new();
        train(&rounds, 0xCAFE_1272)
            .write_to(&mut sink)
            .expect("writing to memory succeeds");
        assert_eq!(sink, first);
        let back = BanditPolicy::read_from(&mut Cursor::new(&sink)).expect("reads back");
        assert_eq!(back, train(&rounds, 0xCAFE_1272));

        run_cases(&(arb_rounds(), any::<u64>()), |(rounds, seed)| {
            let a = serialize(&train(&rounds, seed));
            let b = serialize(&train(&rounds, seed));
            prop_assert_eq!(&a, &b);
            prop_assert_eq!(deserialize(&a).expect("decodes"), train(&rounds, seed));
            Ok(())
        });
    }

    const GOLDEN_SHA256: &str = "f5777c14193d67e8bfa471cd0488fbf59e92097fd48d2450b4fb9fbceb2a7b31";

    // ---- F-SPP-005 ----

    /// F-SPP-005 (PO-004): a reward of 0 never raises the chosen arm's score.
    #[test]
    fn test_SPP_005_zero_reward_never_raises_score() {
        assert_eq!(FP_ONE, 1_000_000);

        // Example 1 of the contract.
        let mut w: Weights = [[0; CONTEXT_DIM]; ARMS];
        w[0][0] = FP_ONE;
        let x: Context = [1, 0, 0, 0, 0, 0, 0, 0];
        let after = update(&w, &x, 0, FixedReward::ZERO);
        assert_eq!(after[0][0], 875_000);
        assert_eq!(&after[0][1..], &[0; CONTEXT_DIM - 1]);
        assert_eq!(score(&w[0], &x), 1_000_000);
        assert_eq!(score(&after[0], &x), 875_000);

        // Example 2 of the contract.
        let mut w: Weights = [[0; CONTEXT_DIM]; ARMS];
        w[4][0] = WEIGHT_BOUND;
        w[4][1] = -WEIGHT_BOUND;
        let x: Context = [1, -3, 0, 0, 0, 0, 0, 0];
        let after = update(&w, &x, 4, FixedReward::ZERO);
        assert_eq!(after[4][0], WEIGHT_BOUND - 12_500);
        assert_eq!(after[4][1], -WEIGHT_BOUND + 37_500);
        assert_eq!(&after[4][2..], &[0; CONTEXT_DIM - 2]);
        let bound = i128::from(WEIGHT_BOUND);
        assert_eq!(score(&w[4], &x), 4 * bound);
        assert_eq!(score(&after[4], &x), 4 * bound - 125_000);

        run_cases(&(arb_weights(), arb_context(), 0..ARMS), |(w, x, a)| {
            let after = update(&w, &x, a, FixedReward::ZERO);
            prop_assert!(score(&after[a], &x) <= score(&w[a], &x));
            Ok(())
        });
    }

    // ---- supporting tests ----

    #[test]
    fn test_policy_bytes_refuse_every_kind_of_corruption() {
        let valid = serialize(&BanditPolicy::new(99));
        for len in [0, 1, 4, 10, 25, POLICY_BYTE_LEN - 1] {
            assert!(
                matches!(
                    deserialize(&valid[..len]),
                    Err(PolicyError::Truncated { actual, .. }) if actual == len
                ),
                "length {len}"
            );
        }
        let mut longer = valid.clone();
        longer.push(0);
        assert!(matches!(
            BanditPolicy::read_from(&mut Cursor::new(&longer)),
            Err(PolicyError::Oversized { .. })
        ));
        let mut bad = valid.clone();
        bad[0] = b'X';
        assert_eq!(deserialize(&bad), Err(PolicyError::InvalidMagic));
        let mut bad = valid.clone();
        bad[4..6].copy_from_slice(&2_u16.to_le_bytes());
        assert!(matches!(
            deserialize(&bad),
            Err(PolicyError::UnsupportedVersion { actual: 2, .. })
        ));
        let mut bad = valid.clone();
        bad[6..8].copy_from_slice(&9_u16.to_le_bytes());
        assert!(matches!(
            deserialize(&bad),
            Err(PolicyError::ShapeMismatch { actual_arms: 9, .. })
        ));
        let mut bad = valid.clone();
        bad[8..10].copy_from_slice(&9_u16.to_le_bytes());
        assert!(matches!(
            deserialize(&bad),
            Err(PolicyError::ShapeMismatch { actual_dim: 9, .. })
        ));
        let mut bad = valid.clone();
        bad[26..34].copy_from_slice(&(WEIGHT_BOUND + 1).to_le_bytes());
        assert!(matches!(
            deserialize(&bad),
            Err(PolicyError::WeightOutOfBounds {
                arm: 0,
                feature: 0,
                ..
            })
        ));
        let last = POLICY_BYTE_LEN - 8;
        let mut bad = valid;
        bad[last..].copy_from_slice(&(-WEIGHT_BOUND - 1).to_le_bytes());
        assert!(matches!(
            deserialize(&bad),
            Err(PolicyError::WeightOutOfBounds {
                arm: 7,
                feature: 7,
                ..
            })
        ));
    }

    #[test]
    fn test_policy_read_from_reports_a_failing_reader() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk"))
            }
        }
        assert_eq!(
            BanditPolicy::read_from(&mut Broken),
            Err(PolicyError::Io("disk".to_string()))
        );
    }

    #[test]
    fn test_policy_fixed_reward_clamps_into_range() {
        assert_eq!(FixedReward::from_ppm(-7).ppm(), 0);
        assert_eq!(FixedReward::from_ppm(0).ppm(), 0);
        assert_eq!(FixedReward::from_ppm(1).ppm(), 1);
        assert_eq!(FixedReward::from_ppm(FP_ONE - 1).ppm(), FP_ONE - 1);
        assert_eq!(FixedReward::from_ppm(FP_ONE).ppm(), FP_ONE);
        assert_eq!(FixedReward::from_ppm(i64::MAX), FixedReward::ONE);
    }

    #[test]
    fn test_policy_explore_and_pick_follow_the_two_draws() {
        for seed in [0_u64, 1, 7, 99, u64::MAX] {
            let mut st = seed;
            let d1 = ref_splitmix(&mut st);
            let d2 = ref_splitmix(&mut st);
            assert_eq!(explore(seed), d1 % 100 < 10);
            assert_eq!(pick(seed), (d2 % 8) as usize);
        }
        let explores = (0..2_000_u64).filter(|&s| explore(s)).count();
        assert!((100..=300).contains(&explores), "about 10%: {explores}");
    }

    #[test]
    fn test_policy_featurize_counts_known_scripts() {
        assert_eq!(featurize(""), [1, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(featurize("# comment\n\n"), [1, 0, 0, 0, 0, 0, 0, 0]);
        // two pipes, one `$(`, two unquoted `$`, one bashism line, three lines
        let script = "cat f | grep x | wc -l\nx=$(date) $y\n[[ -n \"$z\" ]]\n";
        assert_eq!(featurize(script), [1, 3, 2, 1, 2, 0, 3, 0]);
        assert_eq!(featurize("a || b")[1], 0, "`||` is not a pipe");
        assert_eq!(featurize("echo `date` `id`")[5], 2);
        assert_eq!(featurize("echo '$x' \"$y\"")[2], 0, "quoted dollars");
        assert_eq!(featurize("mkdir d\nrm f\necho a >> b\n")[7], 3);
        assert_eq!(featurize("mkdir -p d\nrm -f f\n")[7], 0);
        assert_eq!(featurize("function f {\nsource x\n}\n")[3], 2);
        let long = "a | b\n".repeat(400);
        let capped = featurize(&long);
        assert_eq!((capped[1], capped[4], capped[6]), (64, 1, 256));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn prop_policy_featurize_is_deterministic_and_bounded(script in any::<String>()) {
            let c = featurize(&script);
            prop_assert_eq!(c, featurize(&script));
            prop_assert_eq!(c[0], 1);
            for &v in &c[1..] {
                prop_assert!((0..=256).contains(&v));
            }
        }

        #[test]
        fn prop_policy_update_keeps_reward_in_range(ppm in any::<i64>()) {
            let r = FixedReward::from_ppm(ppm).ppm();
            prop_assert!((0..=FP_ONE).contains(&r));
        }

        #[test]
        fn prop_policy_bytes_roundtrip(rounds in arb_rounds(), seed in any::<u64>()) {
            let policy = train(&rounds, seed);
            prop_assert_eq!(BanditPolicy::from_bytes(&policy.to_bytes()), Ok(policy));
        }
    }
}
