//! `bashrs corpus purify` (#1362)
#![allow(clippy::unwrap_used)]
#![allow(non_snake_case)]

use assert_cmd::Command;
use predicates::prelude::*;

fn corpus_purify(args: &[&str]) -> assert_cmd::assert::Assert {
    #[allow(deprecated)] // the repo's other CLI tests find the binary the same way
    let mut command = Command::cargo_bin("bashrs").unwrap();
    command.args(["corpus", "purify"]).args(args).assert()
}

#[test]
fn test_1362_corpus_purify_reports_no_wrong_script() {
    corpus_purify(&[]).success().stdout(
        predicate::str::is_match(r"random scripts: \d+ scripts\n.*\n.*\n  wrong +0\n$").unwrap(),
    );
}

#[test]
fn test_1362_corpus_purify_json_holds_one_set() {
    let output = corpus_purify(&["--format", "json", "--set", "heldout"]).success();
    let json: serde_json::Value =
        serde_json::from_slice(&output.get_output().stdout).expect("valid JSON");
    let scripts = json["written"]["scripts"].as_array().unwrap();
    assert!(!scripts.is_empty());
    assert_eq!(json["generated"]["scripts"].as_array().unwrap().len(), 0);
    assert!(scripts.iter().all(|s| s["set"] == "heldout"));
}

#[test]
fn test_1362_corpus_purify_refuses_an_unknown_set() {
    corpus_purify(&["--set", "other"])
        .failure()
        .stderr(predicate::str::contains("heldout"));
}

/// A directory with two scripts and three other files
fn real_scripts() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let files: [(&str, &[u8]); 5] = [
        (
            ".github/text",
            b"#!/bin/bash\n[[ $1 == *.txt ]] && echo text\n",
        ),
        ("files.sh", b"#!/bin/bash\nfiles=(a b)\n"),
        ("notes.txt", b"echo a\n"),
        ("picture.png", &[0x89, b'P', 0xff]),
        (".git/hooks/pre-commit.sh", b"echo a\n"),
    ];
    for (name, text) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn test_1362_corpus_purify_reports_real_scripts_apart() {
    let dir = real_scripts();
    let args = ["--real", dir.path().to_str().unwrap()];
    corpus_purify(&args).success().stdout(
        predicate::str::contains("real scripts, not run: 2 scripts\n  purified        1\n")
            .and(predicate::str::contains("  files.sh: refused: ")),
    );
    let json = corpus_purify(&[&args[..], &["--format", "json"]].concat()).success();
    let json: serde_json::Value =
        serde_json::from_slice(&json.get_output().stdout).expect("valid JSON");
    assert_eq!(json["real"]["purified"], 1);
    assert_eq!(json["real"]["refused"], 1);
    assert_eq!(json["real"]["scripts"][0]["path"], ".github/text");
    assert_eq!(json["written"]["wrong"], 0);
    assert_eq!(json["generated"]["wrong"], 0);
}

#[test]
fn test_1362_corpus_purify_needs_a_real_script_that_it_can_read() {
    let dir = tempfile::tempdir().unwrap();
    let real = || corpus_purify(&["--real", dir.path().to_str().unwrap()]).failure();
    real().stderr(predicate::str::contains("no shell script below"));
    // One readable script does not hide one that is left out, whatever its name
    std::fs::write(dir.path().join("a.sh"), "echo a\n").unwrap();
    for (name, text) in [
        ("latin.sh", &b"# \xe9\n"[..]),
        ("install", &b"#!/bin/bash\n# \xe9\n"[..]),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        real().stderr(predicate::str::contains(name).and(predicate::str::contains("UTF-8")));
        std::fs::remove_file(&path).unwrap();
    }
    corpus_purify(&["--real", dir.path().to_str().unwrap()]).success();
}

#[cfg(unix)]
#[test]
fn test_1362_corpus_purify_names_a_file_that_it_may_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.sh"), "echo a\n").unwrap();
    let path = dir.path().join("install");
    std::fs::write(&path, "#!/bin/sh\necho b\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        return; // root reads every file
    }
    let real = || corpus_purify(&["--real", dir.path().to_str().unwrap()]).failure();
    real().stderr(predicate::str::contains("install"));
    std::fs::remove_file(&path).unwrap();

    let closed = dir.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    let allow = |mode| {
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    real().stderr(predicate::str::contains("closed"));
    allow(0o700); // so that it can be removed
}
