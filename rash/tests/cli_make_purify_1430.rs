#![allow(clippy::unwrap_used)]
//! CLI integration tests for `make purify` lost-line refusal and split-text warnings (paiml/bashrs#1430).

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Runs in `folder`, which is the home folder too.
fn bashrs(folder: &Path, arguments: &[&str]) -> assert_cmd::assert::Assert {
    Command::new(assert_cmd::cargo::cargo_bin!("bashrs"))
        .current_dir(folder)
        .env("HOME", folder)
        .args(arguments)
        .assert()
}

fn folder_with(files: &[(&str, &str)]) -> TempDir {
    let folder = TempDir::new().unwrap();
    for (name, text) in files {
        fs::write(folder.path().join(name), text).unwrap();
    }
    folder
}

#[test]
fn test_1430_make_purify_refuses_a_line_it_would_lose() {
    let source = "V := hi\nexport V\nall:\n\t@printenv V\n";
    let folder = folder_with(&[("Makefile", source)]);
    let path = folder.path();
    for arguments in [
        &["make", "purify", "Makefile"][..],
        &["make", "purify", "Makefile", "--fix"][..],
        &["make", "purify", "Makefile", "-o", "new.mk"][..],
    ] {
        bashrs(path, arguments)
            .failure()
            .stdout("")
            .stderr(predicate::str::contains("Makefile:2: "))
            .stderr(predicate::str::contains("`export V`"));
    }
    assert_eq!(fs::read_to_string(path.join("Makefile")).unwrap(), source);
    assert_eq!(fs::read_dir(path).unwrap().count(), 1, "no other file");
}

#[test]
fn test_1430_make_purify_names_a_text_that_was_split() {
    let source = "all:\n\techo \"one \\\n\t   two\"\n";
    let folder = folder_with(&[("Makefile", source)]);
    bashrs(folder.path(), &["make", "purify", "Makefile"])
        .success()
        .stdout(predicate::str::contains("\techo \"one two\"\n"))
        .stderr(predicate::str::contains("warning: Makefile:2:"));
    bashrs(
        folder.path(),
        &["make", "purify", "Makefile", "--skip-consolidation"],
    )
    .success()
    .stdout(predicate::str::contains("\techo \"one \\\n\t   two\"\n"))
    .stderr(predicate::str::contains("warning").not());
}

#[test]
fn test_1430_make_purify_splits_no_text() {
    let source = "all:\n\techo one two three four # a  comment that is longer than 20\n";
    let folder = folder_with(&[("Makefile", source)]);
    let arguments = ["make", "purify", "Makefile", "--max-line-length", "20"];
    bashrs(folder.path(), &arguments)
        .success()
        .stdout(predicate::str::contains(
            "\techo one two three \\\n\t four \\\n\t # a  comment that is longer than 20\n",
        ));

    let inline_comment = "all: ; @# x := $(wildcard *.c)\n";
    let folder2 = folder_with(&[("Makefile", inline_comment)]);
    bashrs(
        folder2.path(),
        &["make", "purify", "Makefile", "--max-line-length", "32"],
    )
    .success()
    .stdout(predicate::str::contains(
        "all: \\\n ; @# x := $(sort $(wildcard *.c))\n",
    ));
}

#[test]
fn test_1430_make_purify_refusal_emits_no_report_or_crlf_warning() {
    let crlf_src = "V := hi\r\nexport V\r\nall:\r\n\t@printenv V\r\n";
    let folder = folder_with(&[("Makefile", crlf_src)]);
    bashrs(
        folder.path(),
        &["make", "purify", "Makefile", "--fix", "--report"],
    )
    .failure()
    .stdout("")
    .stderr(predicate::str::contains("CR LF").not())
    .stderr(predicate::str::contains("Makefile:2: "));
    assert_eq!(
        fs::read_to_string(folder.path().join("Makefile")).unwrap(),
        crlf_src
    );

    let out_src = "\n\n\n\nexport V\nall:\n\t@true\n";
    let folder2 = folder_with(&[("Makefile", out_src)]);
    bashrs(
        folder2.path(),
        &["make", "purify", "Makefile", "--report", "-o", "out.mk"],
    )
    .failure()
    .stdout("")
    .stderr(predicate::str::contains("Makefile:5: "))
    .stderr(predicate::str::contains("Nothing was written"));
    assert!(!folder2.path().join("out.mk").exists());
}
