//! CE-2 (#1233): `scripts/contracts-bump.sh` and the scheduled bump workflow.
//!
//! Contract: `.pmat-work/1233/contract.json` (BUMP-001 to BUMP-006).
//!
//! Run with: `cargo test --test contracts_bump`
#![allow(non_snake_case, clippy::unwrap_used, clippy::expect_used)]

use assert_cmd::Command;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const SCRIPT: &str = "scripts/contracts-bump.sh";
const WORKFLOW: &str = ".github/workflows/contracts-bump.yml";

const TOOLCHAIN: &str = "# One exact version.\n\nversion = 0.82.0\n";
const ROOT_MANIFEST: &str = "[package]\nname = \"specs\"\nversion = \"0.82.0\"\n\n[dev-dependencies]\naprender-contracts = \"=0.82.0\"\naprender-contracts-macros = \"=0.82.0\"\nserde = \"=0.82.0\"\n";
const MEMBER_MANIFEST: &str = "[dependencies]\naprender = { package = \"aprender-core\", version = \"=0.82.0\", default-features = false }\nentrenar = { package = \"aprender-train\", version = \"=0.82.0\", optional = true }  # aprender\naprender-update = \"=0.82.0\"\n";
const OUTSIDE_MANIFEST: &str = "[dependencies]\naprender-contracts = \"=0.82.0\"\n";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A planted tree and a fake cargo that exits with `cargo_rc`.
fn plant(toolchain: &str, cargo_rc: i32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for sub in ["contracts", "rash", "fuzz", "rash-mcp", "bin"] {
        fs::create_dir(root.join(sub)).unwrap();
    }
    fs::write(root.join("contracts/TOOLCHAIN"), toolchain).unwrap();
    fs::write(root.join("Cargo.toml"), ROOT_MANIFEST).unwrap();
    fs::write(root.join("Cargo.lock"), "# lock\n").unwrap();
    fs::write(root.join("rash/Cargo.toml"), MEMBER_MANIFEST).unwrap();
    fs::write(root.join("fuzz/Cargo.toml"), OUTSIDE_MANIFEST).unwrap();
    fs::write(root.join("rash-mcp/Cargo.toml"), OUTSIDE_MANIFEST).unwrap();
    let fake = format!("#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/calls\"\nexit {cargo_rc}\n");
    fs::write(root.join("bin/cargo"), fake).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(root.join("bin/cargo"), mode).unwrap();
    dir
}

/// Every file of the tree except the fake cargo and its call log.
fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let files = [
        "contracts/TOOLCHAIN",
        "Cargo.toml",
        "Cargo.lock",
        "rash/Cargo.toml",
        "fuzz/Cargo.toml",
        "rash-mcp/Cargo.toml",
    ];
    for file in files {
        out.insert(file.to_string(), fs::read(root.join(file)).unwrap());
    }
    let listed =
        fs::read_dir(root).unwrap().count() + fs::read_dir(root.join("rash")).unwrap().count();
    out.insert("entries".into(), listed.to_string().into_bytes());
    out
}

fn bump(root: &Path, to: &str) -> assert_cmd::assert::Assert {
    Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--root", root.to_str().unwrap(), "--to", to])
        .env("CARGO", root.join("bin/cargo"))
        .assert()
}

/// Exit code 2 with a message from the script itself (a missing script also exits 2).
fn refused(assert: assert_cmd::assert::Assert) {
    let assert = assert.code(2);
    let err = String::from_utf8_lossy(&assert.get_output().stderr).to_string();
    assert!(err.starts_with("contracts-bump: "), "{err}");
}

fn last_line(assert: &assert_cmd::assert::Assert) -> String {
    let out = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    out.lines().last().unwrap_or_default().to_string()
}

fn cargo_calls(root: &Path) -> String {
    fs::read_to_string(root.join("bin/calls")).unwrap_or_default()
}

#[test]
fn test_CE_002_bump_current_version_changes_nothing() {
    let dir = plant(TOOLCHAIN, 0);
    let before = snapshot(dir.path());
    let run = bump(dir.path(), "0.82.0").success();
    assert_eq!(last_line(&run), "status=current version=0.82.0");
    assert_eq!(snapshot(dir.path()), before);
    assert_eq!(cargo_calls(dir.path()), "", "cargo must not run");
}

#[test]
fn test_CE_002_bump_newer_version_rewrites_only_the_pins() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let run = bump(root, "0.83.1").success();
    assert_eq!(last_line(&run), "status=bumped from=0.82.0 to=0.83.1");
    let read = |f: &str| fs::read_to_string(root.join(f)).unwrap();
    assert_eq!(
        read("contracts/TOOLCHAIN"),
        TOOLCHAIN.replace("0.82.0", "0.83.1")
    );
    // The package version and the serde pin are not aprender pins and stay.
    let want_root = ROOT_MANIFEST
        .replace("contracts = \"=0.82.0\"", "contracts = \"=0.83.1\"")
        .replace("macros = \"=0.82.0\"", "macros = \"=0.83.1\"");
    assert_eq!(read("Cargo.toml"), want_root);
    assert!(
        want_root.contains("version = \"0.82.0\"") && want_root.contains("serde = \"=0.82.0\"")
    );
    assert_eq!(
        read("rash/Cargo.toml"),
        MEMBER_MANIFEST.replace("=0.82.0", "=0.83.1")
    );
    // Manifests outside the workspace are not touched.
    assert_eq!(read("fuzz/Cargo.toml"), OUTSIDE_MANIFEST);
    assert_eq!(read("rash-mcp/Cargo.toml"), OUTSIDE_MANIFEST);
    let calls = cargo_calls(root);
    assert_eq!(calls.lines().count(), 1, "one cargo call: {calls}");
    assert!(
        calls.starts_with("update --workspace --manifest-path "),
        "{calls}"
    );
}

#[test]
fn test_CE_002_bump_a_dot_in_the_version_is_not_a_wildcard() {
    // `0.82.0` as a regular expression also matches `0x82y0`.
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let extra = format!("{MEMBER_MANIFEST}aprender-x = \"=0x82y0\"\n");
    fs::write(root.join("rash/Cargo.toml"), &extra).unwrap();
    bump(root, "0.83.0").success();
    let got = fs::read_to_string(root.join("rash/Cargo.toml")).unwrap();
    assert!(got.contains("aprender-x = \"=0x82y0\""), "{got}");
}

#[test]
fn test_CE_002_bump_refusals_change_nothing() {
    let targets = [
        ("0.81.9", "older patch"),
        ("0.9.0", "older minor, compared as numbers not text"),
        ("0.82", "two parts"),
        ("0.82.0.1", "four parts"),
        ("v0.83.0", "prefix"),
        ("0.83.0-rc1", "pre-release"),
        ("0.083.0", "leading zero"),
        ("0.83.0\n0.84.0", "two lines"),
        ("0.83.0 ", "trailing space"),
        ("", "empty"),
    ];
    for (target, why) in targets {
        let dir = plant(TOOLCHAIN, 0);
        let before = snapshot(dir.path());
        refused(bump(dir.path(), target));
        assert_eq!(snapshot(dir.path()), before, "{why}");
        assert_eq!(cargo_calls(dir.path()), "", "{why}: cargo must not run");
    }
}

#[test]
fn test_CE_002_bump_numeric_order_accepts_a_longer_number() {
    let dir = plant(TOOLCHAIN, 0);
    let run = bump(dir.path(), "0.100.0").success();
    assert_eq!(last_line(&run), "status=bumped from=0.82.0 to=0.100.0");
}

#[test]
fn test_CE_002_bump_malformed_toolchain_is_refused() {
    let cases = [
        ("# nothing\n", "no version line"),
        ("version = 0.82.0\nversion = 0.82.0\n", "two version lines"),
        ("version = 0.82\n", "two parts"),
        (" version = 0.82.0\n", "indented"),
        ("version = 0.82.0 # note\n", "trailing text"),
    ];
    for (toolchain, why) in cases {
        let dir = plant(toolchain, 0);
        let before = snapshot(dir.path());
        refused(bump(dir.path(), "0.83.0"));
        assert_eq!(snapshot(dir.path()), before, "{why}");
    }
    let dir = plant(TOOLCHAIN, 0);
    fs::remove_file(dir.path().join("contracts/TOOLCHAIN")).unwrap();
    refused(bump(dir.path(), "0.83.0"));
}

#[test]
fn test_CE_002_bump_tree_without_a_pin_is_refused() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"specs\"\n").unwrap();
    fs::write(
        root.join("rash/Cargo.toml"),
        "[dependencies]\nserde = \"=0.82.0\"\n",
    )
    .unwrap();
    let before = snapshot(root);
    refused(bump(root, "0.83.0"));
    assert_eq!(snapshot(root), before);
}

#[test]
fn test_CE_002_bump_unresolvable_lock_restores_every_file() {
    let dir = plant(TOOLCHAIN, 101);
    let before = snapshot(dir.path());
    let run = bump(dir.path(), "0.83.0").success();
    assert_eq!(last_line(&run), "status=unavailable to=0.83.0");
    assert_eq!(snapshot(dir.path()), before);
    assert_eq!(cargo_calls(dir.path()).lines().count(), 1);
}

#[test]
fn test_CE_002_bump_unknown_argument_is_refused() {
    let dir = plant(TOOLCHAIN, 0);
    let before = snapshot(dir.path());
    refused(
        Command::new("sh")
            .arg(repo().join(SCRIPT))
            .args([
                "--root",
                dir.path().to_str().unwrap(),
                "--to",
                "0.83.0",
                "--force",
            ])
            .assert(),
    );
    refused(Command::new("sh").arg(repo().join(SCRIPT)).assert());
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn test_CE_002_bump_script_reads_the_committed_tree_as_current() {
    // The real tree, read-only: the committed version is the current one.
    let toolchain = fs::read_to_string(repo().join("contracts/TOOLCHAIN")).unwrap();
    let version = toolchain
        .lines()
        .find_map(|l| l.strip_prefix("version = "))
        .unwrap();
    let run = Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--root", repo().to_str().unwrap(), "--to", version])
        .env("CARGO", "false")
        .assert()
        .success();
    assert_eq!(last_line(&run), format!("status=current version={version}"));
}

#[test]
fn test_CE_002_bump_script_passes_shellcheck() {
    Command::new("shellcheck")
        .args(["-s", "sh"])
        .arg(repo().join(SCRIPT))
        .assert()
        .success();
}

// --- BUMP-005: the workflow, as parsed YAML ---------------------------------

fn workflow() -> serde_json::Value {
    let text = fs::read_to_string(repo().join(WORKFLOW)).unwrap();
    serde_saphyr::from_str(&text).unwrap()
}

/// Every `run:` script of the workflow, joined.
fn run_scripts(doc: &serde_json::Value) -> String {
    let mut out = String::new();
    for job in doc["jobs"].as_object().unwrap().values() {
        for step in job["steps"].as_array().unwrap() {
            if let Some(run) = step["run"].as_str() {
                out.push_str(run);
                out.push('\n');
            }
        }
    }
    out
}

#[test]
fn test_CE_002_bump_workflow_runs_on_schedule_and_dispatch_only() {
    let doc = workflow();
    let triggers: Vec<&String> = doc["on"].as_object().unwrap().keys().collect();
    assert_eq!(triggers, ["schedule", "workflow_dispatch"]);
}

#[test]
fn test_CE_002_bump_workflow_never_merges_or_approves() {
    let runs = run_scripts(&workflow());
    assert!(
        runs.contains("gh pr create"),
        "the workflow opens a pull request"
    );
    for banned in [
        "pr merge",
        "pr review",
        "--auto",
        "--admin",
        "push --force",
        "push -f",
    ] {
        assert!(!runs.contains(banned), "workflow must not run `{banned}`");
    }
    let doc = workflow();
    for job in doc["jobs"].as_object().unwrap().values() {
        for step in job["steps"].as_array().unwrap() {
            assert!(
                step.get("uses").is_none_or(|u| {
                    let u = u.as_str().unwrap();
                    u.starts_with("actions/checkout@") && u.split('@').nth(1).unwrap().len() == 40
                }),
                "only actions/checkout, pinned to a commit: {step}"
            );
        }
    }
}

#[test]
fn test_CE_002_bump_workflow_opens_a_pr_only_for_a_bump_on_a_new_branch() {
    let doc = workflow();
    let steps = doc["jobs"]["bump"]["steps"].as_array().unwrap();
    let opens: Vec<&serde_json::Value> = steps
        .iter()
        .filter(|s| {
            s["run"]
                .as_str()
                .is_some_and(|r| r.contains("gh pr create") || r.contains("git push"))
        })
        .collect();
    assert!(!opens.is_empty());
    for step in opens {
        let cond = step["if"].as_str().unwrap_or_default();
        assert!(
            cond.contains("steps.bump.outputs.status == 'bumped'"),
            "{cond}"
        );
        assert!(
            cond.contains("steps.branch.outputs.exists == 'no'"),
            "{cond}"
        );
    }
    let runs = run_scripts(&doc);
    assert!(
        runs.contains("scripts/contracts-bump.sh"),
        "the workflow calls the tested script"
    );
    assert!(
        runs.contains("git ls-remote"),
        "the branch check reads the remote"
    );
}
