//! GH-1273: `bashrs self-play teacher|student|run`, the two-process self-play loop.
//!
//! Contract: `contracts/selfplay-loop-v1.yaml`. The loop's rules (rounds, held-out isolation,
//! promotion, determinism) are tested in `bashrs-oracle` (`selfplay_loop_tests.rs`) against an
//! in-memory runner. These tests drive the real binary on the refusals that need no container.
//!
//! Not covered here: a full round. The sandbox `Runner` trait is sealed, so the CLI can only
//! build the production runner (containers), and no test may run a script on the host or start a
//! container image that is not ours. A full round is therefore not tested through the CLI.
//!
//! Run with `cargo test -p bashrs --features oracle --test cli_self_play_1273`.
#![cfg(feature = "oracle")]
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use bashrs_oracle::selfplay_loop::hello_of;
use bashrs_oracle::selfplay_policy::BanditPolicy;
use bashrs_oracle::selfplay_protocol::{write_message, Hash32, Message};
use bashrs_oracle::selfplay_sandbox::{select_runtime, SystemLookup};

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// A well-formed digest-pinned reference. The image does not exist; no test gets as far as
/// starting it.
const IMAGE: &str =
    "selfplay-test@sha256:0000000000000000000000000000000000000000000000000000000000000000";

fn hello_bytes(edit: impl FnOnce(&mut bashrs_oracle::selfplay_protocol::Hello)) -> Vec<u8> {
    let mut hello = hello_of(&BanditPolicy::new(1));
    edit(&mut hello);
    let mut bytes = Vec::new();
    write_message(&mut bytes, &Message::Hello(hello)).unwrap();
    bytes
}

#[test]
fn test_SPL_101_help_lists_the_three_modes() {
    let out = bashrs_cmd()
        .args(["self-play", "--help"])
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout).to_string();
    for mode in ["teacher", "student", "run"] {
        assert!(text.contains(mode), "{mode} missing from: {text}");
    }
    bashrs_cmd()
        .args(["self-play", "run", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--rounds"))
        .stdout(predicates::str::contains("--seed"));
}

#[test]
fn test_SPL_102_run_without_an_image_exits_non_zero_and_names_what_is_needed() {
    bashrs_cmd()
        .args(["self-play", "run", "--rounds", "1", "--seed", "1"])
        .env_remove("SELFPLAY_IMAGE")
        .assert()
        .failure()
        .stdout(predicates::str::is_empty())
        .stderr(predicates::str::contains("SELFPLAY_IMAGE is not set"))
        .stderr(predicates::str::contains("no host fallback"));
}

#[test]
fn test_SPL_103_an_image_that_is_not_digest_pinned_is_refused_by_every_mode() {
    // The runtime check comes first: on a host without podman or docker every mode refuses for
    // the missing runtime and never reads the image. Either way nothing runs and stdout is empty.
    let expected = if select_runtime(&SystemLookup).is_ok() {
        "invalid image reference"
    } else {
        "no container runtime"
    };
    for args in [
        vec!["self-play", "run", "--rounds", "1"],
        vec!["self-play", "teacher", "--rounds", "1"],
        vec!["self-play", "student"],
    ] {
        bashrs_cmd()
            .args(&args)
            .env("SELFPLAY_IMAGE", "alpine:latest")
            .write_stdin("")
            .assert()
            .failure()
            .stdout(predicates::str::is_empty())
            .stderr(predicates::str::contains(expected))
            .stderr(predicates::str::contains("no host fallback"));
    }
}

/// The reason a student with a valid image gives for refusing a teacher hello: the runtime check
/// comes first, so on a host without podman or docker the reason is the missing runtime.
fn student_refusal_reason(field: &str) -> String {
    if select_runtime(&SystemLookup).is_ok() {
        format!("hello mismatch in {field}")
    } else {
        "no container runtime".to_string()
    }
}

#[test]
fn test_SPL_104_a_student_refuses_a_teacher_hello_that_does_not_match_and_writes_nothing() {
    type Edit = fn(&mut bashrs_oracle::selfplay_protocol::Hello);
    let cases: [(&str, Edit); 3] = [
        ("protocol", |h| h.protocol += 1),
        ("contract", |h| h.contract.push('x')),
        ("model_hash", |h| h.model_hash = Hash32([7; 32])),
    ];
    for (field, edit) in cases {
        let expected = student_refusal_reason(field);
        bashrs_cmd()
            .args(["self-play", "student", "--seed", "1"])
            .env("SELFPLAY_IMAGE", IMAGE)
            .write_stdin(hello_bytes(edit))
            .assert()
            .failure()
            .stdout(predicates::str::is_empty())
            .stderr(predicates::str::contains(expected));
    }
}

#[test]
fn test_SPL_105_a_student_started_with_another_seed_refuses_the_teacher() {
    let expected = student_refusal_reason("model_hash");
    bashrs_cmd()
        .args(["self-play", "student", "--seed", "2"])
        .env("SELFPLAY_IMAGE", IMAGE)
        .write_stdin(hello_bytes(|_| {}))
        .assert()
        .failure()
        .stdout(predicates::str::is_empty())
        .stderr(predicates::str::contains(expected));
}
