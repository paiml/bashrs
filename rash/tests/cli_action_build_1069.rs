//! paiml/bashrs#1069: `bashrs action build <contract> -o <script>` writes the
//! work-step script that `action_build::generate` returns for a valid contract.
//!
//! `action build` checks every step against `contracts/gates/allowlist.yaml`
//! (#1129), relative to the working directory. Each test therefore runs from a
//! temp root that holds its own allowlist, and the contract and output live in
//! `root/work`, so the directory listings stay exact.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// `jq` is listed with `-r`; `sh` is a runner and can never be listed.
const ALLOWLIST: &str = "schema: gate-allowlist/v1\nbins:\n  jq: {flags: [\"-r\"]}\n";

const GOOD: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: jq\n    args: [-r, .a]\n    timeout_s: 10\nguarded_by: [ship-gate]\n";

/// Same contract with `guarded_by` emptied: the contract is refused.
const NO_GUARD: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: jq\n    args: [-r, .a]\n    timeout_s: 10\nguarded_by: []\n";

/// A temp root with `contracts/gates/allowlist.yaml` and an empty `work` dir.
/// Returns the root (the working directory) and the `work` dir.
fn root_with_allowlist() -> (TempDir, PathBuf) {
    let root = TempDir::new().unwrap();
    let gates = root.path().join("contracts").join("gates");
    std::fs::create_dir_all(&gates).unwrap();
    std::fs::write(gates.join("allowlist.yaml"), ALLOWLIST).unwrap();
    let work = root.path().join("work");
    std::fs::create_dir(&work).unwrap();
    (root, work)
}

fn contract(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn build(cwd: &Path, c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    bashrs_cmd()
        .current_dir(cwd)
        .args(["action", "build"])
        .arg(c)
        .arg("-o")
        .arg(out)
        .assert()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn test_1069_valid_contract_writes_the_generated_script() {
    let (root, work) = root_with_allowlist();
    let c = contract(&work, "bundle.yaml", GOOD);
    let out = work.join("bundle.sh");
    build(root.path(), &c, &out).success();
    let want =
        bashrs::action_build::generate(&bashrs::action_contract::parse(GOOD).unwrap()).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), want);
    assert_eq!(entries(&work), ["bundle.sh", "bundle.yaml"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
}

#[test]
fn test_1069_empty_guard_refused_with_named_problem_and_no_file() {
    let (root, work) = root_with_allowlist();
    let c = contract(&work, "bundle.yaml", NO_GUARD);
    let out = work.join("bundle.sh");
    build(root.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("guarded_by"))
        .stderr(predicates::str::contains("error: "))
        .stderr(predicates::str::contains("bundle.yaml"));
    assert!(!out.exists());
    assert_eq!(entries(&work), ["bundle.yaml"]);
}

#[test]
fn test_1069_missing_contract_refused_with_no_file() {
    let (root, work) = root_with_allowlist();
    let out = work.join("bundle.sh");
    build(root.path(), &work.join("nope.yaml"), &out)
        .failure()
        .stderr(predicates::str::contains("error: "))
        .stderr(predicates::str::contains("nope.yaml"));
    assert!(!out.exists());
    assert!(entries(&work).is_empty());
}

#[test]
fn test_1069_refusal_leaves_existing_output_untouched() {
    let (root, work) = root_with_allowlist();
    let c = contract(&work, "bundle.yaml", NO_GUARD);
    let out = work.join("bundle.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(root.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("guarded_by"));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
}
