#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #795: JUnit output must escape `<` and `&` (and quotes) in test names,
// failure messages and skip reasons, so the XML stays well-formed.
// Uses assert_cmd (MANDATORY per CLAUDE.md)

use assert_cmd::Command;
use std::fs;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

#[test]
fn junit_failure_message_is_escaped() {
    let dir = TempDir::new().expect("temp dir");
    let script = dir.path().join("f.sh");
    fs::write(
        &script,
        "test_a() {\n  echo \"a<b & c\" >&2\n  return 1\n}\n",
    )
    .unwrap();

    let out = bashrs_cmd()
        .arg("test")
        .arg(&script)
        .arg("--format")
        .arg("junit")
        .output()
        .expect("run bashrs test");
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert!(
        stdout.contains("a&lt;b &amp; c"),
        "failure message must be XML-escaped, got:\n{stdout}"
    );
    assert!(
        !stdout.contains("a<b & c"),
        "raw < and & must not reach the XML, got:\n{stdout}"
    );
}
