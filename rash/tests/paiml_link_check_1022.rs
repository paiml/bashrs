//! Issue #1022: C8 of #718. A CI check fails when https://paiml.com does not return 200.
//! The check is `scripts/check-paiml-link.sh`; it runs in the nightly workflow, not on PRs.

use assert_cmd::Command;
use std::path::PathBuf;

fn script_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("scripts")
        .join("check-paiml-link.sh")
}

#[test]
fn test_1022_paiml_link_script_exists() {
    assert!(
        script_path().is_file(),
        "missing {}",
        script_path().display()
    );
}

#[test]
fn test_1022_paiml_link_non_200_fails() {
    // Port 9 (discard) refuses connections, so the URL cannot return 200.
    let out = Command::new("sh")
        .arg(script_path())
        .arg("http://127.0.0.1:9/")
        .output()
        .expect("run check-paiml-link.sh");
    assert_eq!(
        out.status.code(),
        Some(1),
        "a non-200 URL must exit 1; stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn test_1022_paiml_link_default_url_is_paiml() {
    // With no argument the script checks https://paiml.com and names it in its report.
    let out = Command::new("sh")
        .arg(script_path())
        .env("PAIML_LINK_TIMEOUT", "1")
        .output()
        .expect("run check-paiml-link.sh");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("https://paiml.com"),
        "default URL must be https://paiml.com: {stdout}"
    );
}
