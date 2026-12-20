#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Provable Contract Tests: dogfood-selflint-v1.yaml (F-DOG-001..005)
//!
//! The subject is the ratchet comparison in `scripts/dogfood/selflint.sh`.
//! `dogfood_selflint_gate.rs` runs it with the built `bashrs` as the oracle,
//! which needs `CARGO_BIN_EXE_bashrs` and so cannot run in the `--lib` target.
//! These tests run the same script with a stub linter that reports one
//! ERROR-severity diagnostic per line starting with `>`, so the verdicts here
//! depend on the comparison and not on what a given `bashrs` build reports.
//!
//! Each scenario has its own temporary root, and `GIT_CEILING_DIRECTORIES`
//! stops git from finding a repository above it: the script lists tracked
//! files when its root is inside a work tree, and a stray `.git` above the
//! temp directory would otherwise change the verdict.

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const STUB: &str = r#"#!/bin/sh
# usage: stub lint --format json FILE
n=$(grep -c '^>' "$4" || true)
printf '{"diagnostics":['
i=0
while [ "$i" -lt "$n" ]; do
  [ "$i" -gt 0 ] && printf ','
  printf '{"severity":"error","code":"SC2188"}'
  i=$((i + 1))
done
printf ']}\n'
"#;

fn selflint_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rash/ has a parent directory")
        .join("scripts")
        .join("dogfood")
        .join("selflint.sh")
}

/// A root holding `ratchet_rows` as the ratchet, the named `.sh` fixtures
/// (each with `n` error lines) and the stub linter at `<root>/stub-bashrs`.
fn fixture(ratchet_rows: &[(usize, &str)], sh_files: &[(&str, usize)]) -> TempDir {
    let tmp = TempDir::new().expect("create tempdir");
    let dir = tmp.path().join("scripts").join("dogfood");
    fs::create_dir_all(&dir).expect("create scripts/dogfood/");
    let rows: String = ratchet_rows
        .iter()
        .map(|(errors, path)| format!("{errors}\t{path}\n"))
        .collect();
    fs::write(dir.join("selflint-ratchet.tsv"), rows).expect("write ratchet");
    for (name, errors) in sh_files {
        let body = format!("#!/bin/sh\n{}", ">\n".repeat(*errors));
        fs::write(tmp.path().join(name), body).expect("write fixture script");
    }
    let stub = tmp.path().join("stub-bashrs");
    fs::write(&stub, STUB).expect("write stub");
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("chmod stub");
    tmp
}

/// Run the gate over `tmp` with `linter` as the oracle.
fn run_gate(tmp: &TempDir, linter: &Path) -> assert_cmd::assert::Assert {
    let ceiling = tmp.path().parent().expect("temp root has a parent");
    Command::new("bash")
        .arg(selflint_script())
        .env("SELFLINT_ROOT", tmp.path())
        .env("BASHRS_BIN", linter)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .assert()
}

#[test]
fn falsify_DOG_001_a_file_at_its_ratchet_passes() {
    let tmp = fixture(&[(2, "ok.sh")], &[("ok.sh", 2)]);
    run_gate(&tmp, &tmp.path().join("stub-bashrs"))
        .success()
        .stdout(predicates::str::contains("GATE S PASS"));
}

#[test]
fn falsify_DOG_002_a_file_over_its_ratchet_fails() {
    let tmp = fixture(&[(2, "bad.sh")], &[("bad.sh", 3)]);
    run_gate(&tmp, &tmp.path().join("stub-bashrs"))
        .failure()
        .stdout(
            predicates::str::contains("GATE S FAIL")
                .and(predicates::str::contains("bad.sh"))
                .and(predicates::str::contains('3'))
                .and(predicates::str::contains('2')),
        );
}

#[test]
fn falsify_DOG_003_a_file_under_its_ratchet_passes_and_is_reported_improved() {
    let tmp = fixture(&[(2, "better.sh")], &[("better.sh", 1)]);
    run_gate(&tmp, &tmp.path().join("stub-bashrs"))
        .success()
        .stdout(
            predicates::str::contains("GATE S PASS")
                .and(predicates::str::contains("improved"))
                .and(predicates::str::contains("better.sh")),
        );
}

#[test]
fn falsify_DOG_004_a_new_file_with_errors_and_no_row_fails() {
    let tmp = fixture(&[], &[("new.sh", 1)]);
    run_gate(&tmp, &tmp.path().join("stub-bashrs"))
        .failure()
        .stdout(
            predicates::str::contains("GATE S FAIL")
                .and(predicates::str::contains("new.sh"))
                .and(predicates::str::contains("new file")),
        );
}

#[test]
fn falsify_DOG_005_a_missing_linter_is_unmeasured_and_never_a_pass() {
    let tmp = fixture(&[(2, "ok.sh")], &[("ok.sh", 2)]);
    run_gate(&tmp, &tmp.path().join("no-such-bashrs"))
        .failure()
        .stdout(
            predicates::str::contains("GATE S FAIL")
                .and(predicates::str::contains("UNMEASURED"))
                .and(predicates::str::contains("GATE S PASS").not()),
        );
}
