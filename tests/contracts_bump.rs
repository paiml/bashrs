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

/// Four cases below plant a file that its user cannot open, with mode bits.
/// Root is not stopped by mode bits, and the CI container runs tests as root
/// (#1253). As root, those cases give the planted tree to this user and run
/// the script as this user, so the kernel refuses the open there too.
const PLAIN_USER: u32 = 65534;

fn is_root() -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata("/proc/self").unwrap().uid() == 0
}

/// As root, gives `path` and everything under it to `PLAIN_USER`.
fn hand_over(path: &Path) {
    if !is_root() {
        return;
    }
    std::os::unix::fs::chown(path, Some(PLAIN_USER), Some(PLAIN_USER)).unwrap();
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            hand_over(&entry.unwrap().path());
        }
    }
}

/// What the script is run from when a test plants an unwritable file.
/// As root it is a copy of the script and a temp directory, both owned by
/// `PLAIN_USER`: a CI checkout is closed to other users (#1253), and so may
/// be the inherited temp directory.
struct Stage {
    dir: Option<tempfile::TempDir>,
}

impl Stage {
    fn new() -> Self {
        if !is_root() {
            return Self { dir: None };
        }
        let dir = tempfile::tempdir().unwrap();
        fs::copy(repo().join(SCRIPT), dir.path().join("contracts-bump.sh")).unwrap();
        fs::create_dir(dir.path().join("tmp")).unwrap();
        let open = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        fs::set_permissions(dir.path(), open).unwrap();
        hand_over(dir.path());
        let stage = Self { dir: Some(dir) };
        // That user must be able to run the script at all: a script it cannot
        // read also "fails", and would pass a case without testing anything.
        refused(stage.script().assert());
        stage
    }

    /// The script, run as `PLAIN_USER` when the tests run as root.
    fn script(&self) -> Command {
        let mut sh = std::process::Command::new("sh");
        match &self.dir {
            Some(dir) => {
                use std::os::unix::process::CommandExt;
                sh.uid(PLAIN_USER).gid(PLAIN_USER);
                sh.arg(dir.path().join("contracts-bump.sh"));
                sh.env("TMPDIR", dir.path().join("tmp"));
            }
            None => {
                sh.arg(repo().join(SCRIPT));
            }
        }
        Command::from_std(sh)
    }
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
    // A manifest outside the workspace is not touched.
    assert_eq!(read("fuzz/Cargo.toml"), OUTSIDE_MANIFEST);
    // This one was outside of it until #1406.
    assert_eq!(
        read("rash-mcp/Cargo.toml"),
        OUTSIDE_MANIFEST.replace("=0.82.0", "=0.83.1")
    );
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
    // Read as a wildcard it would be a pin at the current version and be rewritten.
    // Read as written it is a pin at another version, which is refused.
    refused(bump(root, "0.83.0"));
    assert_eq!(
        fs::read_to_string(root.join("rash/Cargo.toml")).unwrap(),
        extra
    );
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
    for member in ["rash/Cargo.toml", "rash-mcp/Cargo.toml"] {
        fs::write(root.join(member), "[dependencies]\nserde = \"=0.82.0\"\n").unwrap();
    }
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

// Review round 1 on PR #1245 (lane 2 at 14194a2).

fn append(path: &Path, text: &str) {
    let mut all = fs::read_to_string(path).unwrap();
    all.push_str(text);
    fs::write(path, all).unwrap();
}

#[test]
fn test_CE_002_bump_pin_of_another_crate_with_an_aprender_comment_is_kept() {
    let dir = plant(TOOLCHAIN, 0);
    let other = "serde2 = \"=0.82.0\"  # aprender tooling\n# aprender-x = \"=0.82.0\"\n";
    append(&dir.path().join("rash/Cargo.toml"), other);
    bump(dir.path(), "0.83.0").success();
    let after = fs::read_to_string(dir.path().join("rash/Cargo.toml")).unwrap();
    assert!(after.ends_with(other), "{after}");
    assert!(after.contains("version = \"=0.83.0\""), "{after}");
}

#[test]
fn test_CE_002_bump_root_with_glob_characters_edits_only_that_tree() {
    let parent = tempfile::tempdir().unwrap();
    let mut before = Vec::new();
    for name in ["g[x]", "gx"] {
        let root = parent.path().join(name);
        fs::create_dir_all(root.join("contracts")).unwrap();
        fs::create_dir_all(root.join("rash")).unwrap();
        fs::write(root.join("contracts/TOOLCHAIN"), TOOLCHAIN).unwrap();
        fs::write(root.join("Cargo.toml"), ROOT_MANIFEST).unwrap();
        fs::write(root.join("rash/Cargo.toml"), MEMBER_MANIFEST).unwrap();
        before.push(fs::read(root.join("Cargo.toml")).unwrap());
    }
    let run = Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--to", "0.83.0", "--root"])
        .arg(parent.path().join("g[x]"))
        .env("CARGO", "true")
        .assert()
        .success();
    assert_eq!(last_line(&run), "status=bumped from=0.82.0 to=0.83.0");
    let read = |p: &str| fs::read_to_string(parent.path().join(p)).unwrap();
    assert!(!read("g[x]/Cargo.toml").contains("0.82.0\"\naprender-contracts-macros"));
    assert!(read("g[x]/Cargo.toml").contains("\"=0.83.0\""));
    assert!(read("g[x]/rash/Cargo.toml").contains("\"=0.83.0\""));
    assert_eq!(
        fs::read(parent.path().join("gx/Cargo.toml")).unwrap(),
        before[1]
    );
    assert_eq!(read("gx/rash/Cargo.toml"), MEMBER_MANIFEST);
    assert_eq!(read("gx/contracts/TOOLCHAIN"), TOOLCHAIN);
}

#[test]
fn test_CE_002_bump_lock_created_by_a_failing_cargo_is_removed() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    fs::remove_file(root.join("Cargo.lock")).unwrap();
    let fake = "#!/bin/sh\necho made > \"$(dirname \"$0\")/../Cargo.lock\"\nexit 1\n";
    fs::write(root.join("bin/cargo"), fake).unwrap();
    let run = bump(root, "0.83.0").success();
    assert_eq!(last_line(&run), "status=unavailable to=0.83.0");
    assert!(!root.join("Cargo.lock").exists());
    assert_eq!(
        fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        ROOT_MANIFEST
    );
}

#[test]
fn test_CE_002_bump_pins_it_cannot_rewrite_are_refused() {
    // An aprender pin at another exact version, and the table form of a dependency.
    let stale = "aprender-old = \"=0.81.0\"\n";
    let table = "\n[dependencies.aprender-update]\nversion = \"=0.82.0\"\n";
    for extra in [stale, table] {
        let dir = plant(TOOLCHAIN, 0);
        append(&dir.path().join("rash/Cargo.toml"), extra);
        let before = snapshot(dir.path());
        refused(bump(dir.path(), "0.83.0"));
        assert_eq!(snapshot(dir.path()), before, "{extra}");
        assert_eq!(cargo_calls(dir.path()), "", "{extra}");
    }
}

// Review round 2 on PR #1245 (lane 2 at 6966bf7).
#[test]
fn test_CE_002_bump_glob_root_with_a_file_error_midway_restores_only_that_tree() {
    let parent = tempfile::tempdir().unwrap();
    for name in ["h[x]", "hx"] {
        let root = parent.path().join(name);
        fs::create_dir_all(root.join("contracts")).unwrap();
        fs::create_dir_all(root.join("rash")).unwrap();
        fs::write(root.join("contracts/TOOLCHAIN"), TOOLCHAIN).unwrap();
        fs::write(root.join("Cargo.toml"), ROOT_MANIFEST).unwrap();
        fs::write(root.join("rash/Cargo.toml"), MEMBER_MANIFEST).unwrap();
    }
    append(&parent.path().join("hx/Cargo.toml"), "# sibling\n");
    let locked = parent.path().join("h[x]/rash/Cargo.toml");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o444);
    fs::set_permissions(&locked, mode).unwrap();
    hand_over(parent.path());
    let stage = Stage::new();
    let run = stage
        .script()
        .args(["--to", "0.83.0", "--root"])
        .arg(parent.path().join("h[x]"))
        .env("CARGO", "true")
        .assert()
        .failure();
    // The planted refusal and no other failure (review round 4 on #1253).
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    let planted = err.contains("could not restore") && err.contains("h[x]/rash/Cargo.toml");
    assert!(planted, "{err}");
    let read = |p: &str| fs::read_to_string(parent.path().join(p)).unwrap();
    assert_eq!(read("hx/Cargo.toml"), format!("{ROOT_MANIFEST}# sibling\n"));
    assert_eq!(read("hx/rash/Cargo.toml"), MEMBER_MANIFEST);
    assert_eq!(read("h[x]/Cargo.toml"), ROOT_MANIFEST);
    assert_eq!(read("h[x]/rash/Cargo.toml"), MEMBER_MANIFEST);
    assert_eq!(read("h[x]/contracts/TOOLCHAIN"), TOOLCHAIN);
}

#[test]
fn test_CE_002_bump_pin_text_inside_a_comment_is_kept() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let line = "aprender-x = { version = \"=0.82.0\" } # was \"=0.82.0\", see \"a#b\"\n";
    append(&root.join("rash/Cargo.toml"), line);
    bump(root, "0.83.0").success();
    let got = fs::read_to_string(root.join("rash/Cargo.toml")).unwrap();
    let want = "aprender-x = { version = \"=0.83.0\" } # was \"=0.82.0\", see \"a#b\"\n";
    assert!(got.ends_with(want), "{got}");
}

#[test]
fn test_CE_002_bump_hash_inside_a_string_does_not_hide_a_pin() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let line = "aprender-h = { git = \"https://example.invalid/x#frag\", version = \"=0.82.0\" }\n";
    append(&root.join("rash/Cargo.toml"), line);
    bump(root, "0.83.0").success();
    let got = fs::read_to_string(root.join("rash/Cargo.toml")).unwrap();
    assert!(got.ends_with(&line.replace("0.82.0", "0.83.0")), "{got}");
    assert!(!got.contains("0.82.0"), "{got}");
}

#[test]
fn test_CE_002_bump_exact_pins_in_another_spelling_are_refused() {
    let odd = [
        "aprender-q = '=0.82.0'\n",
        "aprender-s = \"= 0.82.0\"\n",
        "aprender-t = { version = '=0.81.0' }\n",
        "aprender-u = \"=0.82.0\"",
    ];
    for line in odd {
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        append(&root.join("rash/Cargo.toml"), line);
        let before = snapshot(root);
        refused(bump(root, "0.83.0"));
        assert_eq!(snapshot(root), before, "{line:?}");
        assert_eq!(cargo_calls(root), "", "{line:?}");
    }
}

/// `[profile.dev.package.aprender-core]` says how to compile a crate. It holds no version.
#[test]
fn test_1408_bump_leaves_a_profile_section_alone() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let section = "\n[profile.dev.package.aprender-core]\nopt-level = 3\n";
    append(&root.join("rash/Cargo.toml"), section);
    bump(root, "0.83.0").success();
    let got = fs::read_to_string(root.join("rash/Cargo.toml")).unwrap();
    assert!(got.ends_with(section), "{got}");
    assert!(!got.contains("0.82.0"), "{got}");
}

#[test]
fn test_CE_002_bump_committed_manifests_are_all_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut pins = 0;
    let mut copied = Vec::new();
    let top = fs::read_dir(repo()).unwrap().map(|e| e.unwrap().path());
    for path in top.filter(|p| p.join("Cargo.toml").is_file()) {
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        fs::create_dir(root.join(&name)).unwrap();
        copied.push(format!("{name}/Cargo.toml"));
    }
    copied.push("Cargo.toml".to_string());
    fs::create_dir(root.join("contracts")).unwrap();
    for file in &copied {
        fs::copy(repo().join(file), root.join(file)).unwrap();
    }
    let toolchain = fs::read_to_string(repo().join("contracts/TOOLCHAIN")).unwrap();
    fs::write(root.join("contracts/TOOLCHAIN"), &toolchain).unwrap();
    let cur = toolchain
        .lines()
        .find_map(|l| l.strip_prefix("version = "))
        .unwrap();
    let run = Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--to", "999.0.0", "--root", root.to_str().unwrap()])
        .env("CARGO", "true")
        .assert()
        .success();
    assert_eq!(
        last_line(&run),
        format!("status=bumped from={cur} to=999.0.0")
    );
    for file in &copied {
        let before = fs::read_to_string(repo().join(file)).unwrap();
        let after = fs::read_to_string(root.join(file)).unwrap();
        let outside = file.starts_with("fuzz/");
        let old = format!("\"={cur}\"");
        let want = match outside {
            true => before.clone(),
            false => before.replace(&old, "\"=999.0.0\""),
        };
        assert_eq!(after, want, "{file}");
        pins += before.matches(&old).count() * usize::from(!outside);
    }
    assert!(
        pins >= 6,
        "{pins} pins in the committed workspace manifests"
    );
}

#[test]
fn test_CE_002_bump_manifest_without_a_pin_is_not_rewritten() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let bare = "[package]\nname = \"aprender-free\" # \"=0.82.0\"";
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/Cargo.toml"), bare).unwrap();
    bump(root, "0.83.0").success();
    assert_eq!(
        fs::read_to_string(root.join("other/Cargo.toml")).unwrap(),
        bare
    );
}

// Review round 3 on PR #1245 (lane 2 at 09c279e).

#[test]
fn test_CE_002_bump_read_only_lock_with_a_failing_cargo_still_restores_the_manifests() {
    let dir = plant(TOOLCHAIN, 1);
    let root = dir.path();
    fs::write(root.join("Cargo.lock"), "# lock\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o444);
    fs::set_permissions(root.join("Cargo.lock"), mode).unwrap();
    let before = snapshot(root);
    hand_over(root);
    let stage = Stage::new();
    let run = stage
        .script()
        .args(["--root", root.to_str().unwrap(), "--to", "0.83.0"])
        .env("CARGO", root.join("bin/cargo"))
        .assert()
        .failure();
    assert_eq!(snapshot(root), before);
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(err.contains("could not restore"), "{err}");
    assert!(!err.contains("files restored"), "{err}");
    assert!(
        !last_line(&run).starts_with("status="),
        "{}",
        last_line(&run)
    );
}

#[test]
fn test_CE_002_bump_root_with_a_line_break_is_refused() {
    let parent = tempfile::tempdir().unwrap();
    let outside = parent.path().join("nl");
    fs::write(&outside, "aprender-n = \"=0.82.0\"\n").unwrap();
    let root = parent.path().join("nl\nx");
    fs::create_dir_all(root.join("contracts")).unwrap();
    fs::write(root.join("contracts/TOOLCHAIN"), TOOLCHAIN).unwrap();
    fs::write(root.join("Cargo.toml"), ROOT_MANIFEST).unwrap();
    let run = Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--to", "0.83.0", "--root"])
        .arg(&root)
        .env("CARGO", "true")
        .current_dir(parent.path())
        .assert();
    refused(run);
    assert_eq!(
        fs::read_to_string(&outside).unwrap(),
        "aprender-n = \"=0.82.0\"\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        ROOT_MANIFEST
    );
}

#[test]
fn test_CE_002_bump_symbolic_links_are_refused() {
    for link in [
        "rash/Cargo.toml",
        "contracts/TOOLCHAIN",
        "Cargo.lock",
        "rash",
    ] {
        let outside = tempfile::tempdir().unwrap();
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        fs::write(root.join("Cargo.lock"), "# lock\n").unwrap();
        let target = outside.path().join("moved");
        fs::rename(root.join(link), &target).unwrap();
        std::os::unix::fs::symlink(&target, root.join(link)).unwrap();
        let file = if target.is_dir() {
            target.join("Cargo.toml")
        } else {
            target.clone()
        };
        let before = fs::read(&file).unwrap();
        refused(bump(root, "0.83.0"));
        assert_eq!(fs::read(&file).unwrap(), before, "{link}");
        assert_eq!(
            fs::read_to_string(root.join("Cargo.toml")).unwrap(),
            ROOT_MANIFEST
        );
        assert_eq!(cargo_calls(root), "", "{link}");
    }
}

#[test]
fn test_CE_002_bump_pins_the_line_reader_cannot_follow_are_refused() {
    let odd = [
        "[dependencies.foo]\npackage = \"aprender-x\"\nversion = \"=0.82.0\"\n",
        "aprender-e = \"\\u003d0.82.0\"\n",
        "\"\\u0061prender-f\" = \"=0.82.0\"\n",
        "aprender-z = \"=0.82.0\"\nd = \"nul\0 x\"\n",
    ];
    for text in odd {
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        append(&root.join("rash/Cargo.toml"), text);
        let before = snapshot(root);
        refused(bump(root, "0.83.0"));
        assert_eq!(snapshot(root), before, "{text:?}");
        assert_eq!(cargo_calls(root), "", "{text:?}");
    }
}

// Review round 4 on PR #1245 (lane 2 at fe17e11).
#[test]
fn test_CE_002_bump_package_keys_in_any_spelling_are_refused() {
    let odd = [
        "foo.package = \"aprender-x\"\nfoo.version = \"=0.82.0\"\n",
        "foo . package = \"aprender-x\"\nfoo.version = \"=0.82.0\"\n",
        "[dependencies.foo]\n\"package\" = \"aprender-x\"\nversion = \"=0.82.0\"\n",
        "[dependencies.foo]\n'package' = 'aprender-x'\nversion = \"=0.82.0\"\n",
        "foo.\"package\" = \"aprender-x\"\nfoo.version = \"=0.82.0\"\n",
        "note = \"\"\"\naprender-x = \"=0.82.0\"\n\"\"\"\n",
        "note = '''\naprender-x = \"=0.82.0\"\n'''\n",
    ];
    for text in odd {
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        append(&root.join("rash/Cargo.toml"), text);
        let before = snapshot(root);
        refused(bump(root, "0.83.0"));
        assert_eq!(snapshot(root), before, "{text:?}");
        assert_eq!(cargo_calls(root), "", "{text:?}");
    }
}

#[test]
fn test_CE_002_bump_backslashes_that_are_not_unicode_escapes_are_bumped() {
    let fine = [
        "note = \"C:\\\\user\\\\cache\"\n",
        "note = 'C:\\users\\Up'\n",
        "note = \"a\\\\\\\\u\" # \\u in a comment\n",
        "note = \"a'''b\"\n",
        "note = 'a\"\"\"b' # \"\"\"\n",
    ];
    for text in fine {
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        append(&root.join("rash/Cargo.toml"), text);
        let assert = bump(root, "0.83.0").success();
        assert_eq!(
            last_line(&assert),
            "status=bumped from=0.82.0 to=0.83.0",
            "{text:?}"
        );
        let member = fs::read_to_string(root.join("rash/Cargo.toml")).unwrap();
        assert!(
            member.ends_with(text) && !member.contains("=0.82.0"),
            "{member}"
        );
    }
    // A real escape is still refused, also after an escaped backslash.
    let dir = plant(TOOLCHAIN, 0);
    append(
        &dir.path().join("rash/Cargo.toml"),
        "aprender-e = \"\\\\\\u003d0.82.0\"\n",
    );
    refused(bump(dir.path(), "0.83.0"));
}

#[test]
fn test_CE_002_bump_manifest_directory_with_a_line_break_is_refused() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    fs::write(root.join("x"), "").unwrap();
    fs::create_dir(root.join("x\ny")).unwrap();
    fs::write(root.join("x\ny/Cargo.toml"), MEMBER_MANIFEST).unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("y")).unwrap();
    fs::write(outside.path().join("y/Cargo.toml"), MEMBER_MANIFEST).unwrap();
    let before = snapshot(root);
    let assert = Command::new("sh")
        .arg(repo().join(SCRIPT))
        .args(["--root", root.to_str().unwrap(), "--to", "0.83.0"])
        .env("CARGO", root.join("bin/cargo"))
        .current_dir(outside.path())
        .assert();
    refused(assert);
    assert_eq!(snapshot(root), before);
    assert_eq!(
        fs::read_to_string(outside.path().join("y/Cargo.toml")).unwrap(),
        MEMBER_MANIFEST
    );
    assert_eq!(
        fs::read_to_string(root.join("x\ny/Cargo.toml")).unwrap(),
        MEMBER_MANIFEST
    );
}

// Review round 5 on PR #1245 (lane 2 at 5faea44).
fn read_only(path: &Path, bits: u32) {
    let mode = std::os::unix::fs::PermissionsExt::from_mode(bits);
    fs::set_permissions(path, mode).unwrap();
}

#[test]
fn test_CE_002_bump_failed_backup_leaves_no_temporary_directory() {
    let dir = plant(TOOLCHAIN, 0);
    let root = dir.path();
    let rash_before = fs::read(root.join("rash/Cargo.toml")).unwrap();
    read_only(&root.join("Cargo.lock"), 0o000);
    let tmp = tempfile::tempdir().unwrap();
    hand_over(root);
    hand_over(tmp.path());
    let stage = Stage::new();
    let run = stage
        .script()
        .args(["--root", root.to_str().unwrap(), "--to", "0.83.0"])
        .env("CARGO", root.join("bin/cargo"))
        .env("TMPDIR", tmp.path())
        .assert()
        .failure();
    assert!(!last_line(&run).starts_with("status="));
    // The planted cause, not any failure: the lockfile could not be read.
    let err = String::from_utf8_lossy(&run.get_output().stderr).to_string();
    assert!(
        err.contains("Cargo.lock") && err.contains("ermission denied"),
        "{err}"
    );
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    assert_eq!(fs::read(root.join("rash/Cargo.toml")).unwrap(), rash_before);
    assert_eq!(
        fs::read_to_string(root.join("contracts/TOOLCHAIN")).unwrap(),
        TOOLCHAIN
    );
    assert_eq!(cargo_calls(root), "");
}

#[test]
fn test_CE_002_bump_read_only_manifest_without_a_pin_does_not_fail_the_unavailable_path() {
    let dir = plant(TOOLCHAIN, 1);
    let root = dir.path();
    fs::create_dir(root.join("plain")).unwrap();
    fs::write(
        root.join("plain/Cargo.toml"),
        "[dependencies]\nserde = \"1\"",
    )
    .unwrap();
    read_only(&root.join("plain/Cargo.toml"), 0o444);
    let before = snapshot(root);
    hand_over(root);
    let stage = Stage::new();
    let run = stage
        .script()
        .args(["--root", root.to_str().unwrap(), "--to", "0.83.0"])
        .env("CARGO", root.join("bin/cargo"))
        .assert()
        .success();
    assert_eq!(last_line(&run), "status=unavailable to=0.83.0");
    assert_eq!(snapshot(root), before);
}

#[test]
fn test_CE_002_bump_aprender_key_for_another_package_is_refused() {
    let odd = [
        "aprender-x = { package = \"other-crate\", version = \"=0.82.0\" }\n",
        "aprender-x = { version = \"=0.82.0\", package = 'other' }\n",
        "aprender-x = { \"package\" = \"other\", version = \"=0.82.0\" }\n",
    ];
    for text in odd {
        let dir = plant(TOOLCHAIN, 0);
        let root = dir.path();
        append(&root.join("rash/Cargo.toml"), text);
        let before = snapshot(root);
        refused(bump(root, "0.83.0"));
        assert_eq!(snapshot(root), before, "{text:?}");
    }
}

// Review round 6 on PR #1245 (lane 2 at 77f3e3d).
#[test]
fn test_CE_002_bump_root_ending_in_a_line_break_is_refused_and_its_sibling_untouched() {
    let parent = tempfile::tempdir().unwrap();
    for name in ["x", "x\n", "x\n\n"] {
        let tree = parent.path().join(name);
        fs::create_dir_all(tree.join("contracts")).unwrap();
        fs::write(tree.join("contracts/TOOLCHAIN"), TOOLCHAIN).unwrap();
        fs::write(tree.join("Cargo.toml"), ROOT_MANIFEST).unwrap();
    }
    for name in ["x\n", "x\n\n"] {
        let run = Command::new("sh")
            .arg(repo().join(SCRIPT))
            .args(["--to", "0.83.0", "--root"])
            .arg(parent.path().join(name))
            .env("CARGO", "true")
            .assert();
        refused(run);
    }
    for name in ["x", "x\n", "x\n\n"] {
        let tree = parent.path().join(name);
        assert_eq!(
            fs::read_to_string(tree.join("Cargo.toml")).unwrap(),
            ROOT_MANIFEST
        );
        assert_eq!(
            fs::read_to_string(tree.join("contracts/TOOLCHAIN")).unwrap(),
            TOOLCHAIN
        );
    }
}
