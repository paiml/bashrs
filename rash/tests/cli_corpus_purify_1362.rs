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
    corpus_purify(&[])
        .success()
        .stdout(predicate::str::is_match(r"wrong +0\n$").unwrap());
}

#[test]
fn test_1362_corpus_purify_json_holds_one_set() {
    let output = corpus_purify(&["--format", "json", "--set", "heldout"]).success();
    let json: serde_json::Value =
        serde_json::from_slice(&output.get_output().stdout).expect("valid JSON");
    let scripts = json["scripts"].as_array().unwrap();
    assert!(!scripts.is_empty());
    assert!(scripts.iter().all(|s| s["set"] == "heldout"));
}

#[test]
fn test_1362_corpus_purify_refuses_an_unknown_set() {
    corpus_purify(&["--set", "other"])
        .failure()
        .stderr(predicate::str::contains("heldout"));
}
