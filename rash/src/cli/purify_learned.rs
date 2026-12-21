//! `bashrs purify --learned` (GH-1275, contract `selfplay-learned-v1`): glue between the purify
//! command and `bashrs_oracle::selfplay_learned`.
//!
//! The text of `purify` is the rules-only output. With `--learned` the printed text is that output
//! or one verified rewrite of it, chosen by `choose_output`. This function never fails: a missing
//! container runtime, a missing `SELFPLAY_IMAGE`, an image that is not digest-pinned, an unreadable
//! or wrong-version policy file, an oracle error or a timeout each give the rules-only output, the
//! same exit code as without the flag, and one reason line on stderr. Nothing runs on the host.
//!
//! Stated limit: the sandbox has no second-run primitive yet (GH-1309), so the idempotency gate is
//! false and no candidate can be accepted through the real container until it exists.

use std::path::Path;

/// The text to print for `--learned`: `rules_only`, or a verified rewrite of it. One line on stderr
/// says why whenever the text is the rules-only output, and which arm was accepted otherwise.
#[cfg(feature = "oracle")]
pub(super) fn apply(rules_only: String, policy_path: Option<&Path>) -> String {
    match decide(&rules_only, policy_path) {
        Ok(result) => {
            eprintln!("purify --learned: {}", result.reason);
            if result.accepted {
                result.output
            } else {
                rules_only
            }
        }
        Err(reason) => {
            eprintln!("purify --learned: using the rules-only output: {reason}");
            rules_only
        }
    }
}

/// Without the `oracle` feature there is no oracle to verify with: say so, print the rules-only output.
#[cfg(not(feature = "oracle"))]
pub(super) fn apply(rules_only: String, _policy_path: Option<&Path>) -> String {
    eprintln!(
        "purify --learned: unavailable in this build (compiled without the `oracle` feature); \
         using the rules-only output"
    );
    rules_only
}

#[cfg(feature = "oracle")]
fn decide(
    rules_only: &str,
    policy_path: Option<&Path>,
) -> Result<bashrs_oracle::selfplay_learned::LearnedResult, String> {
    use super::self_play_commands::{findings, rewrite, IMAGE_ENV};
    use bashrs_oracle::selfplay_learned::{learned_purify, load_policy_bytes};
    use bashrs_oracle::selfplay_loop::Environment;
    use bashrs_oracle::selfplay_oracle::OracleSpec;
    use bashrs_oracle::selfplay_sandbox::{ProductionRunner, SystemLookup};

    let bytes = match policy_path {
        Some(path) => Some(
            std::fs::read(path)
                .map_err(|e| format!("cannot read the policy file {}: {e}", path.display()))?,
        ),
        None => None,
    };
    let policy = load_policy_bytes(bytes.as_deref())
        .map_err(|e| format!("the policy file is not usable: {e}"))?;
    let image = std::env::var(IMAGE_ENV).map_err(|_| {
        format!("{IMAGE_ENV} is not set (a digest-pinned image <name>@sha256:<64 hex> is needed)")
    })?;
    let spec = OracleSpec {
        image,
        work_dir: format!("/tmp/selfplay-learned-{}", std::process::id()),
        timeout_secs: 10,
        memory_mb: 256,
        pids_limit: 64,
        include_zsh: false,
    };
    let env = Environment::new(&spec, &SystemLookup, &ProductionRunner);
    Ok(learned_purify(
        true, rules_only, &policy, &env, &findings, &rewrite,
    ))
}
