//! paiml/bashrs#1069: `bashrs action build <contract> -o <script>` writes the
//! work-step script that `action_build::generate` returns for a valid contract.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const GOOD: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: sh\n    args: [-c, 'exit 0']\n    timeout_s: 10\nguarded_by: [ship-gate]\n";

/// Same contract with `guarded_by` emptied: the contract is refused.
const NO_GUARD: &str = "schema: action-contract/v1\ndoes: build the bundle\nsteps:\n  - id: build\n    bin: sh\n    args: [-c, 'exit 0']\n    timeout_s: 10\nguarded_by: []\n";

fn contract(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn build(c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    bashrs_cmd()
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
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "bundle.yaml", GOOD);
    let out = d.path().join("bundle.sh");
    build(&c, &out).success();
    let want =
        bashrs::action_build::generate(&bashrs::action_contract::parse(GOOD).unwrap()).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), want);
    assert_eq!(entries(d.path()), ["bundle.sh", "bundle.yaml"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
}

#[test]
fn test_1069_empty_guard_refused_with_named_problem_and_no_file() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "bundle.yaml", NO_GUARD);
    let out = d.path().join("bundle.sh");
    build(&c, &out)
        .failure()
        .stderr(predicates::str::contains("guarded_by"))
        .stderr(predicates::str::contains("error: "))
        .stderr(predicates::str::contains("bundle.yaml"));
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["bundle.yaml"]);
}

#[test]
fn test_1069_missing_contract_refused_with_no_file() {
    let d = TempDir::new().unwrap();
    let out = d.path().join("bundle.sh");
    build(&d.path().join("nope.yaml"), &out)
        .failure()
        .stderr(predicates::str::contains("error: "))
        .stderr(predicates::str::contains("nope.yaml"));
    assert!(!out.exists());
    assert!(entries(d.path()).is_empty());
}

#[test]
fn test_1069_refusal_leaves_existing_output_untouched() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "bundle.yaml", NO_GUARD);
    let out = d.path().join("bundle.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(&c, &out)
        .failure()
        .stderr(predicates::str::contains("guarded_by"));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
}
