//! `bashrs purify --learned`: a model rewrite is used only when it is verified (GH-1275,
//! `contracts/selfplay-learned-v1.yaml`).
//!
//! The only learner is the bandit policy of `selfplay_policy`. With the flag, the policy chooses an
//! arm for the features of the rules-only output, the passes of that arm rewrite the output, and the
//! container oracle runs both texts. The result is EITHER the rules-only output OR that one candidate,
//! and the candidate only when the flag is on and the four reward gates of `selfplay_reward` and the
//! stderr gate of `selfplay_loop` all hold, each read with the rules-only output as the original
//! (never the dirty input: a candidate that is not better than what plain `purify` prints has no
//! reason to replace it). The decision is [`choose_output`], six booleans, mirrored by
//! `LearnedRewrite.lean`.
//!
//! # No host run, no error
//!
//! This module starts no process: every run goes through `selfplay_loop::observe` and so through the
//! sealed sandbox runner. [`learned_purify`] returns no error. No container runtime, an image that is
//! not digest-pinned, an oracle error or timeout, a receipt that cannot be read, a script that does
//! not parse: each gives the rules-only output and a [`LearnedReason`] the caller prints.
//!
//! # Stated limit: no second run in production
//!
//! The idempotency gate reads a second run of the candidate in the work directory the first run left.
//! The sandbox cannot start one yet (`selfplay_loop`, module docs; GH-1309), so an [`Environment`]
//! from [`Environment::new`] has no second run, the gate is false, and `--learned` cannot accept a
//! candidate through the real container until the sandbox gains that primitive. The code does not
//! change when it does: an environment that supplies second runs makes the same call accept (the
//! tests show this with the loop's in-memory test environment). The first run is never passed off as
//! the second.

use std::fmt;

use crate::selfplay_loop::{
    observe, preflight, stderr_preserved, task_id_of, to_case_receipts, Environment, Lint, Rewrite,
};
use crate::selfplay_policy::{featurize, BanditPolicy, PolicyError};
use crate::selfplay_reward::{evaluate_candidate, measure, InputSet, Linted, Runs};

/// The flag and the five gates, as six booleans. No float.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Verdict {
    /// `--learned` was given.
    pub learned: bool,
    /// Reward gate 1: no safety regression against the rules-only output.
    pub safety: bool,
    /// Reward gate 2: the candidate behaves as the rules-only output, in every shell, on every input.
    pub parity: bool,
    /// Reward gate 3: a second run changes nothing and exits 0. False without a second run.
    pub idempotent: bool,
    /// Reward gate 4: strictly fewer forks, or equal forks and fewer bytes, than the rules-only output.
    pub win: bool,
    /// The loop's stderr gate: the candidate writes to stderr what the rules-only output writes.
    pub stderr_ok: bool,
}

impl Verdict {
    /// The verdict of a call that did not look at a candidate: the flag as given, no gate true.
    #[must_use]
    pub const fn unverified(learned: bool) -> Self {
        Self {
            learned,
            safety: false,
            parity: false,
            idempotent: false,
            win: false,
            stderr_ok: false,
        }
    }

    /// The four reward gates and the stderr gate all hold.
    #[must_use]
    pub const fn all_gates(self) -> bool {
        self.safety && self.parity && self.idempotent && self.win && self.stderr_ok
    }
}

/// The output of `purify --learned`: the candidate only when the flag is on and all five gates hold,
/// the rules-only output in each of the 63 other cases.
#[must_use]
#[contract("selfplay-learned-v1", equation = "choose_output")]
pub fn choose_output<'a>(rules_only: &'a str, candidate: &'a str, verdict: Verdict) -> &'a str {
    if verdict.learned && verdict.all_gates() {
        candidate
    } else {
        rules_only
    }
}

/// Why the output is what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearnedReason {
    /// The flag was not given.
    FlagOff,
    /// The chosen arm leaves the text as it is: there is nothing to verify.
    NoChange,
    /// No container runtime, an image that is not digest-pinned, or an oracle failure.
    OracleUnavailable(String),
    /// The receipts of the oracle cannot be read as evidence.
    ReceiptUnreadable(String),
    /// One of the two scripts does not parse, so its forks cannot be counted.
    Unparseable,
    /// The candidate failed at least one gate.
    GateFailed(Verdict),
    /// The candidate passed every gate; `arm` is the arm of the policy that made it.
    Accepted {
        /// The arm the policy chose.
        arm: usize,
    },
}

impl fmt::Display for LearnedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FlagOff => write!(f, "--learned is off"),
            Self::NoChange => write!(f, "the policy's rewrite changes nothing"),
            Self::OracleUnavailable(why) => write!(f, "the container oracle is unavailable: {why}"),
            Self::ReceiptUnreadable(why) => write!(f, "the oracle's receipts cannot be read: {why}"),
            Self::Unparseable => write!(f, "a script does not parse, so it cannot be measured"),
            Self::GateFailed(v) => write!(
                f,
                "the rewrite failed a gate (safety={}, parity={}, idempotent={}, win={}, stderr={})",
                v.safety, v.parity, v.idempotent, v.win, v.stderr_ok
            ),
            Self::Accepted { arm } => write!(f, "accepted the verified rewrite of arm {arm}"),
        }
    }
}

/// What [`learned_purify`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearnedResult {
    /// The text to print: the rules-only output or the accepted candidate.
    pub output: String,
    /// The candidate was accepted.
    pub accepted: bool,
    /// The flag and the five gates as they were read.
    pub verdict: Verdict,
    /// Why.
    pub reason: LearnedReason,
}

fn rules_only_result(rules_only: &str, verdict: Verdict, reason: LearnedReason) -> LearnedResult {
    LearnedResult {
        output: rules_only.to_string(),
        accepted: false,
        verdict,
        reason,
    }
}

/// The policy of the bytes of a policy file, or the zero policy when there is no file.
///
/// # Errors
/// The [`PolicyError`] of a truncated, oversized, wrong-magic, wrong-version or out-of-bounds file.
#[contract("selfplay-learned-v1", equation = "load_policy")]
pub fn load_policy_bytes(bytes: Option<&[u8]>) -> Result<BanditPolicy, PolicyError> {
    bytes.map_or_else(|| Ok(BanditPolicy::new(0)), BanditPolicy::from_bytes)
}

/// The rules-only output, or a verified rewrite of it. Never an error, never a host run.
///
/// With `learned` false nothing is read and the oracle is not called. Otherwise the policy (a clone:
/// the caller's is not changed) chooses an arm for the features of `rules_only`, `rewrite` applies
/// the arm's passes, and a candidate that differs from `rules_only` is verified by
/// [`verify_candidate`].
#[must_use]
#[contract("selfplay-learned-v1", equation = "learned_purify")]
pub fn learned_purify(
    learned: bool,
    rules_only: &str,
    policy: &BanditPolicy,
    env: &Environment<'_>,
    lint: Lint<'_>,
    rewrite: Rewrite<'_>,
) -> LearnedResult {
    if !learned {
        return rules_only_result(
            rules_only,
            Verdict::unverified(false),
            LearnedReason::FlagOff,
        );
    }
    if let Err(error) = preflight(env) {
        return rules_only_result(
            rules_only,
            Verdict::unverified(true),
            LearnedReason::OracleUnavailable(error.to_string()),
        );
    }
    let arm = policy.clone().select_arm(&featurize(rules_only));
    let candidate = rewrite(rules_only, arm);
    if candidate == rules_only {
        return rules_only_result(
            rules_only,
            Verdict::unverified(true),
            LearnedReason::NoChange,
        );
    }
    verify_candidate(rules_only, &candidate, arm, env, lint)
}

/// Run `rules_only` and `candidate` through the oracle and read the four reward gates and the stderr
/// gate with `rules_only` as the original. The output is [`choose_output`] of the verdict; every
/// failure to measure gives the rules-only output.
#[must_use]
#[contract("selfplay-learned-v1", equation = "verify_candidate")]
pub fn verify_candidate(
    rules_only: &str,
    candidate: &str,
    arm: usize,
    env: &Environment<'_>,
    lint: Lint<'_>,
) -> LearnedResult {
    let unverified = Verdict::unverified(true);
    let observed = match observe(env, 1, &task_id_of(rules_only), rules_only, candidate) {
        Ok(observed) => observed,
        Err(error) => {
            let reason = LearnedReason::OracleUnavailable(error.to_string());
            return rules_only_result(rules_only, unverified, reason);
        }
    };
    let runs = to_case_receipts(observed.original()).and_then(|original| {
        to_case_receipts(observed.candidate()).map(|candidate| (original, candidate))
    });
    let (original_runs, candidate_runs) = match runs {
        Ok(runs) => runs,
        Err(error) => {
            let reason = LearnedReason::ReceiptUnreadable(error.to_string());
            return rules_only_result(rules_only, unverified, reason);
        }
    };
    let second_runs = env.second_runs(&candidate_runs);
    let inputs = InputSet::oracle();
    let (original_findings, candidate_findings) = (lint(rules_only), lint(candidate));
    let Some(evaluation) = measure(
        Linted {
            script: rules_only,
            findings: &original_findings,
        },
        Linted {
            script: candidate,
            findings: &candidate_findings,
        },
        Runs {
            inputs: &inputs,
            original: &original_runs,
            candidate: &candidate_runs,
            candidate_second: &second_runs,
        },
    ) else {
        return rules_only_result(rules_only, unverified, LearnedReason::Unparseable);
    };
    let gates = evaluate_candidate(&evaluation).gates();
    let verdict = Verdict {
        learned: true,
        safety: gates.safety(),
        parity: gates.parity(),
        idempotent: gates.idempotent(),
        win: gates.win(),
        stderr_ok: stderr_preserved(observed.original(), observed.candidate()),
    };
    let accepted = verdict.all_gates();
    LearnedResult {
        output: choose_output(rules_only, candidate, verdict).to_string(),
        accepted,
        verdict,
        reason: if accepted {
            LearnedReason::Accepted { arm }
        } else {
            LearnedReason::GateFailed(verdict)
        },
    }
}

#[cfg(test)]
#[path = "selfplay_learned_tests.rs"]
mod tests;
