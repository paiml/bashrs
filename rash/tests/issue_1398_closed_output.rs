//! #1398: `bashrs … | head -1` ends quietly.
//!
//! Contract: `.pmat-work/1398/contract.json`.
#![cfg(unix)]
#![allow(clippy::unwrap_used, deprecated)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Command, Stdio};

/// `assert_cmd` cannot hand over a closed pipe, so this one starts the program itself.
fn bashrs() -> Command {
    Command::new(assert_cmd::cargo::cargo_bin("bashrs"))
}

/// The exit status and stderr of `bashrs`, whose output nobody reads.
fn unread(dir: &std::path::Path, args: &[&str]) -> (Option<i32>, String) {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut command = bashrs();
    let command = command.current_dir(dir).env("RUST_LOG", "off").args(args);
    let run = command
        .stdin(Stdio::null())
        .stdout(writer)
        .output()
        .unwrap();
    (run.status.code(), String::from_utf8(run.stderr).unwrap())
}

#[test]
fn test_1398_a_closed_output_ends_the_program_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("a.sh", "#!/bin/bash\nx=$1\necho $x\nrm -r $x\n");
    write("Makefile", "all:\n\trm -r $x\n");
    write("Dockerfile", "FROM debian\nRUN echo a\n");
    for args in [
        &["score", "a.sh"][..],
        &["audit", "a.sh"],
        &["purify", "a.sh"],
        &["parse", "a.sh"],
        &["lint", "a.sh"],
        &["lint", "--format", "json", "a.sh"],
        &["lint", "a.sh", "a.sh"],
        &["make", "lint", "Makefile"],
        &["make", "purify", "Makefile"],
        &["dockerfile", "lint", "Dockerfile"],
        &["corpus", "show", "B-001"],
    ] {
        let (code, error) = unread(dir.path(), args);
        assert_eq!(code, Some(141), "{args:?} {error}");
        let is_quiet = ["panic", "Broken pipe", "error["]
            .iter()
            .all(|text| !error.contains(text));
        assert!(is_quiet, "{args:?} {error}");
    }
}

#[test]
fn test_1398_another_error_is_as_loud_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let (code, error) = unread(dir.path(), &["lint", "missing.sh"]);
    assert_eq!(code, Some(2));
    assert!(error.contains("missing.sh"), "{error}");
}

#[test]
fn test_1398_the_server_goes_on_when_a_client_disconnects() {
    let mut command = bashrs();
    let command = command.args(["showcase", "--serve", "--port", "0"]);
    let mut server = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let address = lines.find_map(|line| {
        let line = line.unwrap();
        let (_, rest) = line.split_once("http://")?;
        Some(rest.split(['/', ' ']).next().unwrap().to_string())
    });
    let address = address.unwrap();
    let request = format!("GET / HTTP/1.1\r\nHost: {address}\r\n\r\n");
    for _ in 0..5 {
        let mut client = TcpStream::connect(&address).unwrap();
        client.write_all(request.as_bytes()).unwrap();
        client.shutdown(Shutdown::Both).unwrap();
    }
    let mut client = TcpStream::connect(&address).unwrap();
    client.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap();
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
}
