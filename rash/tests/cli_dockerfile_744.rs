// Regression test for paiml/bashrs#744: `dockerfile purify --fix` built its backup name with
// with_extension("bak"), so Dockerfile.dev and Dockerfile.prod both backed up to Dockerfile.bak
// and the second run overwrote the first backup.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_744_purify_fix_backup_keeps_suffix() {
    let dir = TempDir::new().expect("tempdir");
    let dev = dir.path().join("Dockerfile.dev");
    let prod = dir.path().join("Dockerfile.prod");
    let dev_src = "FROM alpine:3.19\nCMD [\"sh\"]\n";
    let prod_src = "FROM debian:12\nCMD [\"sh\"]\n";
    fs::write(&dev, dev_src).expect("write dev");
    fs::write(&prod, prod_src).expect("write prod");

    for file in [&dev, &prod] {
        let out = assert_cmd::cargo_bin_cmd!("bashrs")
            .args(["dockerfile", "purify", "--fix"])
            .arg(file)
            .output()
            .expect("run bashrs dockerfile purify");
        assert!(
            out.status.success(),
            "purify --fix failed for {}: {}",
            file.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let dev_bak = dir.path().join("Dockerfile.dev.bak");
    let prod_bak = dir.path().join("Dockerfile.prod.bak");
    assert_eq!(
        fs::read_to_string(&dev_bak).expect("Dockerfile.dev.bak must exist"),
        dev_src,
        "Dockerfile.dev.bak must hold the original dev contents"
    );
    assert_eq!(
        fs::read_to_string(&prod_bak).expect("Dockerfile.prod.bak must exist"),
        prod_src,
        "Dockerfile.prod.bak must hold the original prod contents"
    );
    assert!(
        !dir.path().join("Dockerfile.bak").exists(),
        "both files must not share the Dockerfile.bak backup"
    );
}
