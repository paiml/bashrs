// Regression test for paiml/bashrs#743: `dockerfile purify --dry-run` printed the fixed text
// "Would add USER directive" for every input, whatever it would change.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use tempfile::TempDir;

fn dry_run_stdout(source: &str) -> String {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("Dockerfile");
    std::fs::write(&file, source).unwrap();
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "purify"])
        .arg(&file)
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn test_743_dry_run_clean_file_reports_no_changes() {
    let stdout = dry_run_stdout("FROM scratch\nUSER appuser\nCOPY a /a\n");
    assert!(
        stdout.contains("No changes"),
        "a file purify leaves alone must say so, stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("Would add USER directive"),
        "dry-run must not print the fixed text, stdout:\n{stdout}"
    );
}

#[test]
fn test_743_dry_run_lists_the_added_user_line() {
    let stdout = dry_run_stdout("FROM debian:12-slim\nCOPY a /a\nCMD [\"sh\"]\n");
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("+ ") && l.contains("USER")),
        "dry-run must list the added USER line with a + prefix, stdout:\n{stdout}"
    );
    assert!(
        !stdout.contains("Would add USER directive"),
        "dry-run must not print the fixed text, stdout:\n{stdout}"
    );
}

// #743 follow-up (bashrs#944): the dry run compared lines by text membership, so a changed line whose
// text existed elsewhere in the file was not printed. The diff is positional now.
#[test]
fn test_743_dry_run_prints_a_change_whose_text_exists_elsewhere() {
    // purify turns the ADD into a COPY; the file already holds `COPY a /a`, so text membership hid the change.
    let stdout = dry_run_stdout("FROM debian:12-slim\nCOPY a /a\nADD a /a\nCMD [\"sh\"]\n");
    assert!(
        stdout.lines().any(|l| l == "- ADD a /a"),
        "dry-run must print the removed ADD line, stdout:\n{stdout}"
    );
    assert!(
        stdout.lines().any(|l| l == "+ COPY a /a"),
        "dry-run must print the added COPY line even though its text exists elsewhere, stdout:\n{stdout}"
    );
}

#[test]
fn test_743_dry_run_prints_an_inserted_line_equal_to_an_existing_one() {
    // purify inserts `RUN groupadd -r appuser && useradd -r -g appuser appuser` before CMD; the file already
    // holds that exact line, so the inserted copy must still print with +.
    let stdout = dry_run_stdout(
        "FROM debian:12-slim\nRUN groupadd -r appuser && useradd -r -g appuser appuser\nCOPY a /a\nCMD [\"sh\"]\n",
    );
    assert!(
        stdout
            .lines()
            .any(|l| l == "+ RUN groupadd -r appuser && useradd -r -g appuser appuser"),
        "dry-run must print the inserted duplicate RUN with +, stdout:\n{stdout}"
    );
    assert!(
        !stdout.lines().any(|l| l.trim_end() == "+"),
        "an added blank line must not print a row, stdout:\n{stdout}"
    );
}

// Review on bashrs#944: a dry run must never change the Dockerfile it reads.
#[test]
fn test_743_dry_run_leaves_the_source_bytes_unchanged() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("Dockerfile");
    let source = "FROM debian:12-slim\nCOPY a /a\nADD a /a\nCMD [\"sh\"]\n";
    std::fs::write(&file, source).unwrap();
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "purify"])
        .arg(&file)
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(&file).unwrap(),
        source.as_bytes(),
        "dry-run must not change the Dockerfile"
    );
}

// Review on bashrs#944: `--output <path> --dry-run` must not create the output file.
#[test]
fn test_743_dry_run_with_output_writes_no_output_file() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("Dockerfile");
    let target = dir.path().join("purified.Dockerfile");
    std::fs::write(
        &file,
        "FROM debian:12-slim\nCOPY a /a\nADD a /a\nCMD [\"sh\"]\n",
    )
    .unwrap();
    let out = assert_cmd::cargo_bin_cmd!("bashrs")
        .args(["dockerfile", "purify"])
        .arg(&file)
        .arg("--output")
        .arg(&target)
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "dry-run with --output must succeed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !target.exists(),
        "dry-run with --output must not write {}",
        target.display()
    );
}

// Review on bashrs#944 asked for a raw string compare. Not taken: purify joins lines with a newline
// and never ends with one, so a raw compare would report a change for every clean file that ends in a
// newline and print nothing. This pins the line compare: a clean file ending in a newline says "No changes".
#[test]
fn test_743_dry_run_clean_file_ending_in_newline_says_no_changes() {
    let stdout = dry_run_stdout("FROM scratch\nUSER appuser\nCOPY a /a\n");
    assert_eq!(
        stdout.trim(),
        "No changes",
        "a clean file ending in a newline must report no changes, stdout:\n{stdout}"
    );
}
