#![allow(clippy::unwrap_used)]
//! Found by trying the packages of 8.1.0 before the release (paiml/bashrs#1430): commands that said
//! that all is well, and lost lines or had not looked.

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
}

#[test]
fn test_1430_audit_reads_the_script() {
    let folder = folder_with(&[
        ("bad.sh", "#!/bin/sh\nif then fi (((\n"),
        ("good.sh", "#!/bin/sh\necho \"hello\"\n"),
    ]);
    bashrs(folder.path(), &["audit", "bad.sh"])
        .failure()
        .stdout(predicate::str::contains("bashrs cannot read the script"))
        .stdout(predicate::str::contains("line 2: "))
        .stdout(predicate::str::contains("Valid bash syntax").not());
    bashrs(folder.path(), &["audit", "bad.sh", "--format", "json"])
        .failure()
        .stdout(predicate::str::contains("\"success\": false"))
        .stdout(predicate::str::contains("\"overall_pass\": false"));
    bashrs(folder.path(), &["audit", "bad.sh", "--format", "sarif"])
        .failure()
        .stdout(predicate::str::contains("PARSE-001"));
    bashrs(folder.path(), &["audit", "good.sh"])
        .success()
        .stdout(predicate::str::contains("Valid bash syntax"));
}

#[test]
fn test_1430_explain_does_not_say_that_a_script_works() {
    let folder = folder_with(&[("a.sh", "#!/bin/sh\necho hello\n")]);
    bashrs(folder.path(), &["explain", "a.sh"])
        .success()
        .stdout(predicate::str::contains("ready for deployment").not())
        .stdout(predicate::str::contains(
            "does not show that the script works",
        ));
}

#[test]
fn test_1430_comply_report_has_no_grade_for_nothing() {
    let folder = folder_with(&[]);
    for path in [".", "not-there"] {
        bashrs(
            folder.path(),
            &["comply", "report", "-p", path, "-o", "report.md"],
        )
        .failure()
        .stdout(predicate::str::contains("A+").not())
        .stderr(predicate::str::contains("no verdict: 0 artifacts found"));
    }
    assert!(!folder.path().join("report.md").exists());
}

#[test]
fn test_1430_docker_options_say_that_nothing_is_built() {
    let folder = folder_with(&[("Dockerfile", "FROM ubuntu:24.04\nRUN apt-get update\n")]);
    for option in ["--verify", "--docker-verify"] {
        bashrs(
            folder.path(),
            &["dockerfile", "size-check", "Dockerfile", option],
        )
        .success()
        .stderr(predicate::str::contains(format!(
            "`{option}` has no effect"
        )));
    }
    bashrs(
        folder.path(),
        &["dockerfile", "profile", "Dockerfile", "--full"],
    )
    .success()
    .stdout(predicate::str::contains("Not measured").count(3))
    .stderr(predicate::str::contains("no image is built or run"));
}

/// Only the human format looked at the limit.
#[test]
fn test_1430_a_strict_size_limit_holds_in_every_format() {
    let folder = folder_with(&[("Dockerfile", "FROM ubuntu:24.04\nRUN apt-get update\n")]);
    for format in ["human", "json", "markdown"] {
        let check = [
            "dockerfile",
            "size-check",
            "Dockerfile",
            "--format",
            format,
            "--max-size",
        ];
        let with = |more: &[&str]| bashrs(folder.path(), &[&check[..], more].concat());
        with(&["1MB", "--strict"])
            .failure()
            .stderr(predicate::str::contains("exceeds limit"));
        with(&["1MB"]).success();
        with(&["9GB", "--strict"]).success();
    }
}

#[test]
fn test_1430_format_leaves_ignored_files() {
    let messy = "#!/bin/sh\nif true; then\necho a\nfi\n";
    let folder = folder_with(&[
        ("a.sh", messy),
        ("b.sh", messy),
        (".bashrs-fmt.toml", "ignore_patterns = [\"a.*\"]\n"),
    ]);
    let read = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
    bashrs(folder.path(), &["format", "a.sh", "b.sh"])
        .success()
        .stderr(predicate::str::contains("a.sh is left as it is"));
    assert_eq!(read("a.sh"), messy);
    assert_ne!(read("b.sh"), messy);

    fs::write(
        folder.path().join(".bashrs-fmt.toml"),
        "ignore_patterns = [\"a[\"]\n",
    )
    .unwrap();
    bashrs(folder.path(), &["format", "a.sh"])
        .failure()
        .stderr(predicate::str::contains("ignore_patterns: `a[`"));
    assert_eq!(read("a.sh"), messy);
}

/// The README shows this command as the one that lists the places.
#[test]
fn test_1430_the_readme_example_of_mutate_lists_the_places() {
    let folder = folder_with(&[("script.sh", "#!/bin/sh\n[ \"$1\" -eq 1 ] && echo a\n")]);
    let readme = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../README.md")).unwrap();
    let example = readme
        .lines()
        .find(|line| line.starts_with("bashrs mutate "))
        .unwrap();
    let arguments: Vec<&str> = example.split_whitespace().skip(1).collect();
    bashrs(folder.path(), &arguments)
        .success()
        .stdout(predicate::str::contains("Line 2: "));
}
