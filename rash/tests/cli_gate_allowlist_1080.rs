//! paiml/bashrs#1080: `bashrs gate build` enforces `contracts/gates/allowlist.yaml`
//! (relative to the current directory) before generating (slice 5 of #1068).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const ALLOWLIST: &str = "schema: gate-allowlist/v1\nbins:\n  m: {flags: [\"-x\"]}\n  git:\n    subcommands:\n      rev-parse: {flags: [\"--short\"]}\n";

fn root(allowlist: Option<&str>) -> TempDir {
    let r = TempDir::new().unwrap();
    if let Some(text) = allowlist {
        let dir = r.path().join("contracts").join("gates");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("allowlist.yaml"), text).unwrap();
    }
    r
}

fn contract(dir: &Path, bin: &str, args: &str) -> std::path::PathBuf {
    let p = dir.join("g.yaml");
    let text = format!(
        "schema: gate-contract/v1\nid: g\nasks: Is it small?\nparams: []\nmeasure:\n  - {{id: s, bin: {bin}, args: {args}, timeout_s: 1}}\nextract:\n  - {{id: v, from: s, source: stdout, as: integer}}\npredicate: {{id: p, left: v, op: le, right: 10}}\nunmeasured:\n  - when: step-nonzero-exit\nfalsifier: {{target: T, patch: x}}\n"
    );
    std::fs::write(&p, text).unwrap();
    p
}

fn build(cwd: &Path, c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    bashrs_cmd()
        .current_dir(cwd)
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
fn test_1080_allowed_contract_builds() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "m", r#"["-x", a]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out).success();
    assert!(out.exists());
}

#[test]
fn test_1080_missing_allowlist_refused() {
    let r = root(None);
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "m", r#"["a"]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("allowlist.yaml"));
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["g.yaml"]);
}

#[test]
fn test_1080_malformed_allowlist_refused() {
    let r = root(Some("schema: gate-allowlist/v1\nbins: [\n"));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "m", r#"["a"]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("allowlist"));
    assert!(!out.exists());
}

#[test]
fn test_1080_unlisted_bin_names_step_and_bin() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "curl", r#"["x"]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("step `s`"))
        .stderr(predicates::str::contains("curl"));
    assert!(!out.exists());
}

#[test]
fn test_1080_unlisted_subcommand_refused() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "git", r#"["push"]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("push"));
    assert!(!out.exists());
}

#[test]
fn test_1080_listed_subcommand_cannot_run_a_program() {
    let r = root(Some(
        "schema: gate-allowlist/v1\nbins:\n  git:\n    subcommands:\n      bisect: {flags: []}\n",
    ));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "git", r#"[bisect, run, curl, x]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("runs a program"));
    assert!(!out.exists());
}

#[test]
fn test_1080_unlisted_flag_refused() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "m", r#"["--evil", a]"#);
    let out = d.path().join("g.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("--evil"));
    assert!(!out.exists());
}

#[test]
fn test_1080_refusal_leaves_existing_output_byte_identical() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), "curl", r#"["x"]"#);
    let out = d.path().join("g.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(r.path(), &c, &out).failure();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
    assert_eq!(entries(d.path()), ["g.sh", "g.yaml"]);
}
