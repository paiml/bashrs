//! Runs the publish step of `.github/workflows/release.yml` against a stub `gh`.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const WORKFLOW: &str = include_str!("../../.github/workflows/release.yml");

/// The `run: |` script of the named step.
fn step_script(name: &str) -> String {
    let step = WORKFLOW.split(name).nth(1).expect("step exists");
    let run = step.split("run: |\n").nth(1).expect("step has a script");
    run.lines()
        .take_while(|l| l.is_empty() || l.starts_with("          "))
        .map(|l| l.trim_start_matches("          "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Publishes `tag` when `released` are the published releases; returns the `gh` writes.
fn publish(tag: &str, released: &str, exists: bool) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let gh = dir.path().join("gh");
    let view = if exists { 0 } else { 1 };
    fs::write(
        &gh,
        format!(
            "#!/bin/sh\ncase \"$2\" in\n  list) printf '%s' \"$RELEASED\" ;;\n  view) exit {view} ;;\n  *) echo \"$*\" >> \"$LOG\" ;;\nesac\n"
        ),
    )
    .expect("write stub");
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod");
    let log = dir.path().join("log");
    let path = format!("{}:{}", dir.path().display(), env!("PATH"));
    let status = Command::new("bash")
        .args([
            "-c",
            &step_script("Ensure GitHub Release exists and is Latest"),
        ])
        .env("PATH", path)
        .env("TAG", tag)
        .env("RELEASED", released)
        .env("LOG", &log)
        .status()
        .expect("bash runs");
    assert!(status.success(), "publish step exits 0");
    fs::read_to_string(&log).expect("gh was called")
}

#[test]
fn newest_tag_becomes_latest() {
    let calls = publish("v7.10.0", "v7.9.0\nv7.5.0\n", false);
    assert_eq!(
        calls,
        "release create v7.10.0 --latest=true --title v7.10.0 --generate-notes\n"
    );
}

#[test]
fn first_release_becomes_latest() {
    let calls = publish("v1.0.0", "", false);
    assert!(calls.contains("--latest=true"), "{calls}");
}

#[test]
fn older_tag_is_created_without_taking_latest() {
    let calls = publish("v7.4.5", "v7.5.0\n", false);
    assert_eq!(
        calls,
        "release create v7.4.5 --latest=false --title v7.4.5 --generate-notes\n"
    );
}

#[test]
fn rerun_of_an_older_release_does_not_take_latest() {
    let calls = publish("v7.4.5", "v7.5.0\nv7.4.5\n", true);
    assert_eq!(
        calls,
        "release edit v7.4.5 --draft=false --latest=false --prerelease=false\n"
    );
}

#[test]
fn non_stable_release_names_are_ignored() {
    let calls = publish("v7.5.0", "nightly\nv8.0.0-rc.1\n", true);
    assert_eq!(
        calls,
        "release edit v7.5.0 --draft=false --latest=true --prerelease=false\n"
    );
}

#[test]
fn main_ci_lookups_keep_their_filters() {
    let script = step_script("Verify tagged SHA is on main and passed clean-room CI");
    assert!(script.contains(r#".event != "pull_request""#));
    assert!(script.contains(r#".app.slug == "github-actions""#));
}
