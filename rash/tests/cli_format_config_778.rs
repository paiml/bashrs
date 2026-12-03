// Regression test for paiml/bashrs#778: a broken .bashrs-fmt.toml was silently replaced
// by default settings. It must be reported, and the script must stay unchanged.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_778_format_reports_bad_config() {
    let dir = TempDir::new().expect("tempdir");
    let script = dir.path().join("a.sh");
    let config = dir.path().join(".bashrs-fmt.toml");
    fs::write(&script, "x=1\n").expect("write script");
    fs::write(&config, "indent_width = [\n").expect("write config");

    let output = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["format"])
        .arg(&script)
        .output()
        .expect("run bashrs");

    assert!(
        !output.status.success(),
        "format must fail on a broken .bashrs-fmt.toml, stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stderr.contains(".bashrs-fmt.toml") || stdout.contains(".bashrs-fmt.toml"),
        "the error must name .bashrs-fmt.toml, stderr: {stderr}"
    );
    assert_eq!(fs::read_to_string(&script).expect("read script"), "x=1\n");
}
