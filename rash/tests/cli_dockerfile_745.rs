// Regression test for paiml/bashrs#745: `dockerfile purify` appended the apt cleanup to each
// physical line of a RUN instruction, so a RUN continued with a trailing backslash got
// `\ && rm -rf ...` and broke the Dockerfile. The cleanup belongs after the last line.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use tempfile::TempDir;

#[test]
fn test_745_cleanup_follows_continued_run() {
    let dir = TempDir::new().expect("tempdir");
    let file = dir.path().join("Dockerfile");
    fs::write(
        &file,
        "FROM debian:12\nRUN apt-get update && apt-get install -y curl \\\n    && echo ok\nCMD [\"sh\"]\n",
    )
    .expect("write Dockerfile");

    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "purify"])
        .arg(&file)
        .output()
        .expect("run bashrs dockerfile purify");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");

    assert!(
        !stdout.contains("\\ && rm -rf"),
        "cleanup must not follow a line-continuation backslash:\n{stdout}"
    );
    assert_eq!(
        stdout.matches("rm -rf /var/lib/apt/lists/*").count(),
        1,
        "cleanup must appear once, got:\n{stdout}"
    );
    let last = stdout
        .lines()
        .find(|l| l.contains("echo ok"))
        .expect("continued RUN last line must be kept");
    assert!(
        last.trim_end().ends_with("rm -rf /var/lib/apt/lists/*"),
        "cleanup must end the continued RUN, got line: {last}"
    );
}
