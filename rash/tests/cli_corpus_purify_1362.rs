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

/// A list of two fetched scripts, and the directory that holds them.
fn fetched() -> (tempfile::TempDir, [String; 4]) {
    let dir = tempfile::tempdir().unwrap();
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let scripts = [
        (
            "text.sh",
            "#!/bin/bash\n[[ $1 == *.txt ]] && echo text\n",
            "5c897f4dbea373e0880c527d24ed24502c9a2a4265b6f96bb2a50cdfe2cab0cf",
        ),
        (
            "files.sh",
            "#!/bin/bash\nfiles=(a b)\n",
            "14e890117c6bcb1176bf2d5d031c77f549f0b3d7e6a3fab3af9c5fcc29f91966",
        ),
    ];
    let tool = dir.path().join("owner/tool");
    std::fs::create_dir_all(&tool).unwrap();
    let mut list = String::from("# a list\n");
    for (name, text, sum) in scripts {
        std::fs::write(tool.join(name), text).unwrap();
        let url = "https://github.com/owner/tool";
        list.push_str(&format!("{url}\t{commit}\t{name}\tMIT\t{sum}\n"));
    }
    let manifest = dir.path().join("list.tsv");
    std::fs::write(&manifest, list).unwrap();
    let path = |p: &std::path::Path| p.display().to_string();
    let args = [
        "--wild-manifest".to_owned(),
        path(&manifest),
        "--wild-dir".to_owned(),
        path(dir.path()),
    ];
    (dir, args)
}

#[test]
fn test_1362_corpus_purify_reports_real_scripts_apart() {
    let (_dir, args) = fetched();
    let args = args.each_ref().map(String::as_str);
    corpus_purify(&args).success().stdout(
        predicate::str::contains("real scripts, not run: 2 scripts\n")
            .and(predicate::str::contains("owner/tool/files.sh: refused: ")),
    );
    let json = corpus_purify(&[&args[..], &["--format", "json"]].concat()).success();
    let json: serde_json::Value =
        serde_json::from_slice(&json.get_output().stdout).expect("valid JSON");
    assert_eq!(json["real"]["purified"], 1);
    assert_eq!(json["real"]["refused"], 1);
    assert_eq!(json["real"]["scripts"][0]["path"], "owner/tool/text.sh");
    assert_eq!(json["written"]["wrong"], 0);
    assert_eq!(json["generated"]["wrong"], 0);
}

#[test]
fn test_1362_corpus_purify_refuses_a_changed_real_script() {
    let (dir, args) = fetched();
    std::fs::write(dir.path().join("owner/tool/text.sh"), "echo other\n").unwrap();
    corpus_purify(&args.each_ref().map(String::as_str))
        .failure()
        .stderr(predicate::str::contains("owner/tool/text.sh"));
}

#[test]
fn test_1362_corpus_purify_needs_both_wild_options() {
    corpus_purify(&["--wild-dir", "x"])
        .failure()
        .stderr(predicate::str::contains("--wild-manifest"));
}
