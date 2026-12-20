#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Provable Contract Test: purification-pipeline-v1.yaml, F-PURIFY-005 through the process.
//!
//! This test starts the built `bashrs` binary, so it can only be an integration test
//! (`CARGO_BIN_EXE_bashrs` is set for those and for nothing else). It was moved here
//! unchanged from `purification_contract_tests.rs`, which is also compiled into the
//! `bashrs` library test target that `ci / test` runs (CE-6, #1237). The same rule is
//! checked in-process by `falsify_PURIFY_005_posix_shebang_generated`, which is the
//! test the contract binds.

/// F-PURIFY-005: CLI purify replaces #!/bin/bash → #!/bin/sh
/// NOTE: The library API (purify_bash) preserves shebangs; the CLI layer
/// performs the replacement. This test validates via CLI.
#[test]
fn falsify_PURIFY_005_posix_shebang_cli() {
    use std::io::Write;
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"#!/bin/bash\necho hello\n").unwrap();
    f.flush().unwrap();

    let output = assert_cmd::Command::cargo_bin("bashrs")
        .unwrap()
        .arg("purify")
        .arg(f.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains("#!/bin/sh"),
        "F-PURIFY-005: CLI purify must emit #!/bin/sh, got:\n{}",
        stdout
    );
    assert!(
        !stdout.contains("#!/bin/bash"),
        "F-PURIFY-005: CLI purify must replace #!/bin/bash"
    );
}
