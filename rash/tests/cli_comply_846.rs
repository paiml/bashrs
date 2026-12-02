// Regression test for paiml/bashrs#846: an empty input set is "no verdict" and exits 2,
// never 0. Covers UG-11f (exit codes 0 pass, 1 fail, 2 no verdict, 3 contract broken).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn test_846_comply_check_empty_input_exits_2() {
    let dir = TempDir::new().expect("tempdir");
    bashrs_cmd()
        .arg("comply")
        .arg("check")
        .arg("--path")
        .arg(dir.path())
        .assert()
        .code(2);
}

#[test]
fn test_846_comply_check_strict_empty_input_exits_2() {
    let dir = TempDir::new().expect("tempdir");
    bashrs_cmd()
        .arg("comply")
        .arg("check")
        .arg("--path")
        .arg(dir.path())
        .arg("--strict")
        .assert()
        .code(2);
}
