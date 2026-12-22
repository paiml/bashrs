#![allow(clippy::unwrap_used)]
#![allow(non_snake_case)]
//! CLI tests for `bashrs showcase` (#1361).

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use std::time::Duration;

const FILES: [&str; 4] = [
    "bashrs_showcase.js",
    "bashrs_showcase_bg.wasm",
    "boot.js",
    "index.html",
];

fn showcase() -> Command {
    let mut command = Command::cargo_bin("bashrs").unwrap();
    command.arg("showcase");
    command
}

fn names(dir: &std::path::Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<_> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn test_1361_showcase_writes_the_page_to_its_default_folder() {
    let dir = tempfile::tempdir().unwrap();
    showcase()
        .current_dir(dir.path())
        .assert()
        .success()
        .stdout(contains("bashrs-showcase-page").and(contains("--serve")));
    assert_eq!(names(dir.path()), ["bashrs-showcase-page"]);
    assert_eq!(names(&dir.path().join("bashrs-showcase-page")), FILES);
}

#[test]
fn test_1361_showcase_writes_the_same_bytes_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("a/page");
    let read = || FILES.map(|name| std::fs::read(page.join(name)).unwrap());
    showcase().arg(&page).assert().success();
    let first = read();
    showcase().arg(&page).assert().success();
    assert!(first == read());
}

#[test]
fn test_1361_showcase_keeps_a_file_it_did_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("index.html");
    std::fs::write(&index, "mine").unwrap();
    showcase()
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(contains("index.html").and(contains("nothing was written")));
    assert_eq!(std::fs::read_to_string(index).unwrap(), "mine");
    assert_eq!(names(dir.path()), ["index.html"]);
}

#[test]
fn test_1361_showcase_serve_and_folder_do_not_go_together() {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["page", "--serve"][..], &["--port", "9"]] {
        showcase()
            .current_dir(dir.path())
            .args(args)
            .assert()
            .code(2);
    }
    assert!(names(dir.path()).is_empty());
}

#[test]
fn test_1361_showcase_serve_prints_a_loopback_address_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    // The server runs until it is stopped
    showcase()
        .current_dir(dir.path())
        .args(["--serve", "--port", "0"])
        .timeout(Duration::from_secs(2))
        .assert()
        .interrupted()
        .stdout(contains("http://127.0.0.1:"));
    assert!(names(dir.path()).is_empty());
}

#[test]
fn test_1361_showcase_serve_says_when_the_port_is_taken() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    showcase()
        .args(["--serve", "--port", &port])
        .timeout(Duration::from_secs(20))
        .assert()
        .code(2);
}
