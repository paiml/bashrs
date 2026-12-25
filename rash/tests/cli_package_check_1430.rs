#![allow(clippy::unwrap_used)]
//! Found by trying the packages of 8.1.0 before the release (paiml/bashrs#1430): commands that said
//! that all is well when they had not looked.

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
    let folder = folder_with(&[
        ("a.sh", "#!/bin/sh\necho hello\n"),
        (
            "Makefile",
            ".SUFFIXES:\n.DELETE_ON_ERROR:\n.PHONY: all\nall:\n\t@echo ok\n",
        ),
        (
            "Dockerfile",
            "FROM ubuntu@sha256:0000000000000000000000000000000000000000000000000000000000000000\nUSER nobody\nCMD [\"echo\", \"ok\"]\n",
        ),
    ]);
    bashrs(folder.path(), &["explain", "a.sh"])
        .success()
        .stdout(predicate::str::contains("ready for deployment").not())
        .stdout(predicate::str::contains(
            "does not show that the script works",
        ))
        .stdout(predicate::str::contains("bash -n"));
    bashrs(folder.path(), &["explain", "Makefile"])
        .success()
        .stdout(predicate::str::contains("bash -n").not())
        .stdout(predicate::str::contains("make -n"));
    bashrs(folder.path(), &["explain", "Dockerfile"])
        .success()
        .stdout(predicate::str::contains("bash -n").not())
        .stdout(predicate::str::contains("build and test the image"));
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

#[test]
fn test_1430_format_ignores_absolute_and_parent_paths_and_fails_missing() {
    let messy = "#!/bin/sh\nif true; then\necho a\nfi\n";
    let folder = folder_with(&[
        ("a.sh", messy),
        (
            ".bashrs-fmt.toml",
            "ignore_patterns = [\"vendor/**\", \"*.bats\"]\nquote_variables = true\n",
        ),
    ]);
    fs::create_dir_all(folder.path().join("vendor")).unwrap();
    let vendor_file = folder.path().join("vendor/x.sh");
    fs::write(&vendor_file, messy).unwrap();

    // Absolute path to ignored file is left untouched
    let abs = vendor_file.to_string_lossy().into_owned();
    bashrs(folder.path(), &["format", &abs])
        .success()
        .stderr(predicate::str::contains("is left as it is"));
    assert_eq!(fs::read_to_string(&vendor_file).unwrap(), messy);

    // ../<dirname>/vendor/x.sh path to ignored file is left untouched
    let dir_name = folder.path().file_name().unwrap().to_string_lossy();
    let dotdot = format!("../{dir_name}/vendor/x.sh");
    bashrs(folder.path(), &["format", &dotdot])
        .success()
        .stderr(predicate::str::contains("is left as it is"));
    assert_eq!(fs::read_to_string(&vendor_file).unwrap(), messy);

    // Unused-setting note is printed once per formatted file, not twice
    bashrs(folder.path(), &["format", "a.sh"])
        .success()
        .stderr(predicate::str::contains("`quote_variables` has no effect").count(1));

    // Nonexistent file matching ignore_patterns still fails (both normal and --check)
    for args in [
        &["format", "nothere.bats"][..],
        &["format", "--check", "nothere.bats"][..],
        &["format", "vendor/nothere.sh"][..],
    ] {
        bashrs(folder.path(), args)
            .failure()
            .stderr(predicate::str::contains("Failed to read"));
    }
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
