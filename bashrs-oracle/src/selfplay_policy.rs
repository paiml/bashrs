//! Deterministic fixed-point contextual bandit pass policy (GH-1272).
//!
//! Skeleton: the two equations of `contracts/selfplay-policy-v1.yaml`.

/// Number of arms (sets of purification passes) in the bandit.
pub const ARMS: usize = 8;
/// Width of the integer context vector.
pub const CONTEXT_DIM: usize = 8;
/// Fixed-point unit: 1.0 in parts per million.
pub const FP_ONE: i64 = 1_000_000;
/// Largest absolute weight value (`>= FP_ONE`).
pub const WEIGHT_BOUND: i64 = 100 * FP_ONE;
/// Exploration rate in percent.
pub const EPSILON_PERCENT: u64 = 10;

/// Context vector of one script.
pub type Context = [i32; CONTEXT_DIM];
/// Weights, one row per arm.
pub type Weights = [[i64; CONTEXT_DIM]; ARMS];

/// Choose an arm from the context, the weights and the step seed.
#[must_use]
#[contract("selfplay-policy-v1", equation = "choose")]
pub fn choose(context: &Context, weights: &Weights, seed: u64) -> usize {
    let _ = (context, weights, seed);
    0
}

/// Update the weights of the chosen arm from the reward.
#[must_use]
#[contract("selfplay-policy-v1", equation = "update")]
pub fn update(weights: &Weights, context: &Context, arm: usize, reward: i64) -> Weights {
    let _ = (context, arm, reward);
    *weights
}
