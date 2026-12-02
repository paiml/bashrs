// Regression test for paiml/bashrs#756: `installer run` accepted a path to installer.toml in
// help text, but then looked for installer.toml inside that file path and failed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

#[test]
fn test_756_installer_run_accepts_toml_file_path() {
    let temp_dir = TempDir::new().unwrap();
    let project_path = temp_dir.path().join("installer");
    assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["installer", "init"])
        .arg(&project_path)
        .assert()
        .success();

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["installer", "run"])
        .arg(project_path.join("installer.toml"))
        .arg("--dry-run")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "run with a installer.toml path must succeed, stderr:\n{stderr}"
    );
}
