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

fn contract(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

const ALLOW: &str = "schema: gate-allowlist/v1\nbins:\n  m:\n    flags: []\n";

/// Run `gate build` in a fresh cwd holding `contracts/gates/allowlist.yaml`
/// (`None` = no allowlist file at all).
fn build_with(allow: Option<&str>, c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    let cwd = TempDir::new().unwrap();
    if let Some(text) = allow {
        std::fs::create_dir_all(cwd.path().join("contracts/gates")).unwrap();
        std::fs::write(cwd.path().join("contracts/gates/allowlist.yaml"), text).unwrap();
    }
    bashrs_cmd()
        .current_dir(cwd.path())
        .args(["gate", "build"])
        .arg(c)
        .arg("-o")
        .arg(out)
        .assert()
}

fn build(c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    build_with(Some(ALLOW), c, out)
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
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("g.sh");
    build(&c, &out).success();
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
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    build(&c, &d.path().join("a.sh")).success();
    build(&c, &d.path().join("b.sh")).success();
    assert_eq!(
        std::fs::read(d.path().join("a.sh")).unwrap(),
        std::fs::read(d.path().join("b.sh")).unwrap()
    );
}

#[test]
fn test_1076_invalid_contract_refused_with_typed_error() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", &format!("{GOOD}bogus: 1\n"));
    let out = d.path().join("g.sh");
    build(&c, &out)
        .failure()
        .stderr(predicates::str::contains("bogus"));
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["g.yaml"]);
}

#[test]
fn test_1076_id_must_equal_file_stem() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "other.yaml", GOOD);
    let out = d.path().join("o.sh");
    build(&c, &out).failure();
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["other.yaml"]);
}

#[test]
fn test_1076_missing_contract_refused() {
    let d = TempDir::new().unwrap();
    let out = d.path().join("g.sh");
    build(&d.path().join("nope.yaml"), &out).failure();
    assert!(entries(d.path()).is_empty());
}

#[test]
fn test_1076_refusal_leaves_existing_output_untouched() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", &format!("{GOOD}bogus: 1\n"));
    let out = d.path().join("g.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(&c, &out).failure();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}

#[test]
fn test_1076_unwritable_output_dir_refused_cleanly() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("no-such-dir").join("g.sh");
    build(&c, &out).failure();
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
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", GOOD);
    let out = d.path().join("g.sh");
    std::fs::create_dir(&out).unwrap();
    build(&c, &out).failure();
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}

// paiml/bashrs#1080: the allowlist is enforced before anything is written.

fn refused(allow: Option<&str>, contract_text: &str, needle: &str) {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", contract_text);
    let out = d.path().join("g.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build_with(allow, &c, &out)
        .failure()
        .stderr(predicates::str::contains("allowlist.yaml"))
        .stderr(predicates::str::contains(needle));
    assert_eq!(std::fs::read(&out).unwrap(), b"keep\n");
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}

#[test]
fn test_1080_missing_allowlist_refused() {
    refused(None, GOOD, "cannot read");
}

#[test]
fn test_1080_malformed_allowlist_refused() {
    refused(Some("bins: [\n"), GOOD, "allowlist");
}

#[test]
fn test_1080_unlisted_bin_refused() {
    let allow = "schema: gate-allowlist/v1\nbins:\n  other:\n    flags: []\n";
    refused(Some(allow), GOOD, "step `s`: bin `m`");
}

#[test]
fn test_1080_unlisted_subcommand_refused() {
    let allow = "schema: gate-allowlist/v1\nbins:\n  m:\n    subcommands:\n      b: {flags: []}\n";
    refused(Some(allow), GOOD, "step `s` arg 0");
}

#[test]
fn test_1080_unlisted_flag_refused() {
    let c = GOOD.replace(r#"["a"]"#, r#"["-q"]"#);
    refused(Some(ALLOW), &c, "flag `-q`");
}

#[test]
fn test_1080_allowed_contract_builds_with_listed_flag() {
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "g.yaml", &GOOD.replace(r#"["a"]"#, r#"["-q"]"#));
    let allow = "schema: gate-allowlist/v1\nbins:\n  m:\n    flags: [\"-q\"]\n";
    build_with(Some(allow), &c, &d.path().join("g.sh")).success();
    assert!(d.path().join("g.sh").exists());
}
