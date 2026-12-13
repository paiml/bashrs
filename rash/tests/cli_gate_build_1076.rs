//! paiml/bashrs#1076: `bashrs gate build <contract> -o <script>` (slice 3 of #1068).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const GOOD: &str = r#"schema: gate-contract/v1
id: g
asks: Is it small?
params: []
measure:
  - {id: s, bin: m, args: ["a"], timeout_s: 1}
extract:
  - {id: v, from: s, source: stdout, as: integer}
predicate: {id: p, left: v, op: le, right: 10}
unmeasured:
  - when: step-nonzero-exit
falsifier: {target: T, patch: x}
"#;

/// `contracts/gates/allowlist.yaml` (#1080): every build is checked against it.
const ALLOWLIST: &str = "schema: gate-allowlist/v1\nbins:\n  m: {flags: []}\n";

/// A working directory holding the allowlist; `gate build` reads it from cwd.
fn root() -> TempDir {
    let r = TempDir::new().unwrap();
    let dir = r.path().join("contracts").join("gates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("allowlist.yaml"), ALLOWLIST).unwrap();
    r
}

fn contract(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn build(root: &Path, c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    bashrs_cmd()
        .current_dir(root)
        .args(["gate", "build"])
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
fn test_1076_valid_contract_writes_executable_script() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out).success();
    let text = std::fs::read_to_string(&out).unwrap();
    let want = bashrs::gate_build::generate(&bashrs::gate_contract::parse(GOOD).unwrap()).unwrap();
    assert_eq!(text, want);
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"], "no temp file left");
}

#[test]
fn test_1076_two_builds_are_byte_equal() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    build(r.path(), &c, &d.path().join("a.sh")).success();
    build(r.path(), &c, &d.path().join("b.sh")).success();
    assert_eq!(
        std::fs::read(d.path().join("a.sh")).unwrap(),
        std::fs::read(d.path().join("b.sh")).unwrap()
    );
}

#[test]
fn test_1076_invalid_contract_refused_with_typed_error() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", &format!("{GOOD}bogus: 1\n"));
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("bogus"));
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["g.yaml"]);
}

#[test]
fn test_1076_id_must_equal_file_stem() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "other.yaml", GOOD);
    let out = d.path().join("o.sh");
    build(r.path(), &c, &out).failure();
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["other.yaml"]);
}

#[test]
fn test_1076_missing_contract_refused() {
    let r = root();
    let d = TempDir::new().unwrap();
    let out = d.path().join("g.sh");
    build(r.path(), &d.path().join("nope.yaml"), &out).failure();
    assert!(entries(d.path()).is_empty());
}

#[test]
fn test_1076_refusal_leaves_existing_output_untouched() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", &format!("{GOOD}bogus: 1\n"));
    let out = d.path().join("g.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(r.path(), &c, &out).failure();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}

#[test]
fn test_1076_unwritable_output_dir_refused_cleanly() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("no-such-dir").join("g.sh");
    build(r.path(), &c, &out).failure();
    assert_eq!(entries(d.path()), ["g.yaml"]);
}

#[test]
fn test_1076_gate_help_lists_build_and_tier_still_works() {
    bashrs_cmd()
        .args(["gate", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("build"));
    bashrs_cmd()
        .args(["gate", "--tier", "99"])
        .assert()
        .failure();
}

#[test]
fn test_1076_failed_rename_leaves_no_temp_file() {
    let r = root();
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("g.sh");
    std::fs::create_dir(&out).unwrap();
    build(r.path(), &c, &out).failure();
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}
