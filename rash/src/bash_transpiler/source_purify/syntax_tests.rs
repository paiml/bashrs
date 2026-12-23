//! What bash cannot read is an error for `purify` too (#1357).

use super::grammar_tests::rules;
use super::purify_source;
use std::collections::BTreeSet;
use std::process::{Command, Stdio};

/// What bash 5.1 to 5.3 cannot read, one on a line
const NOT_BASH: &str = r#"
if then fi
if true; then fi
if true; then :; else fi
if true; then :; elif then :; fi
if true; then :; else :; else :; fi
if true; then :; else :; elif true; then :; fi
while do :; done
while true; do done
until do :; done
for x in a; do done
{ }
( )
f() { }
f() ( )
function f { }
{ echo a; } echo b
(echo a) echo b
(echo a)b
((1)) b
[[ a ]] b
[[ a ]] >f b
if true; then :; fi echo a
if true; then :; fi >f a
if (true) >f then :; fi
{ { echo a; } >f }
{ echo a; } { echo b; }
{ :; } x=1
f() { :; } { :; }
f() { :; } >f b
! (echo a) b
in
echo a; in
in() { :; }
]]
[[ ( a ]]
[[ ( a = b ]]
[[ -f ]]
[[ ! -z ]]
[[ -v ]]
[[ -f && a ]]
a[1=2
"#;

/// Blocks that end without a `;`, one on a line. A word such as `then` can follow
/// `)` or `}` directly.
const WITHOUT_A_SEMICOLON: &str = r#"
if (true) then :; fi
if { true; } then :; fi
while (true) do break; done
{ { echo a; } }
{ (echo a) }
{ if true; then :; fi }
for x in a; do (echo a) done
case x in a) (b) esac
case x in a) ;; esac
if true; then { b; } elif { c; } then { d; } fi
f() { a; } >f
{ a; } # c
(a)# c
{ a; }; b
{ a; } && b
{ a; } | b
in=1
echo in then do done }
"#;

fn is_purified(script: &str) -> bool {
    purify_source(&format!("#!/bin/bash\n{script}\n")).is_ok()
}

/// `bash -n` reads a script and runs nothing. For `[[ ( a ]]` or `[[ -f ]]`, bash 5.2.15 prints
/// the syntax error and still exits with 0.
fn bash_reads(script: &str) -> bool {
    let read = Command::new("bash")
        .args(["-n", "-c", script])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .expect("bash is installed");
    let said = String::from_utf8_lossy(&read.stderr);
    read.status.success() && said.lines().all(|line| line.contains("warning: "))
}

#[test]
fn test_1357_what_bash_cannot_read_is_an_error() {
    for script in NOT_BASH.trim().lines() {
        assert!(!bash_reads(script), "bash reads `{script}`");
        assert!(!is_purified(script), "purify accepts `{script}`");
    }
}

#[test]
fn test_1357_a_block_can_end_without_a_semicolon() {
    for script in WITHOUT_A_SEMICOLON.trim().lines() {
        assert!(bash_reads(script), "bash cannot read `{script}`");
        assert!(is_purified(script), "purify refuses `{script}`");
    }
}

/// F-PURIFY-022: `purify` takes nothing that bash cannot read. Each script of the
/// grammar list is tried without each of its tokens.
#[test]
fn falsify_PURIFY_022_what_bash_cannot_read_is_an_error() {
    let token = regex::Regex::new(r"\w+|&&|\|\||;;|\S").expect("a pattern");
    let mut accepted = BTreeSet::new();
    let mut tried = 0;
    for script in rules().iter().flat_map(|rule| &rule.scripts) {
        for token in token.find_iter(script) {
            let without = format!("{}{}", &script[..token.start()], &script[token.end()..]);
            tried += 1;
            if is_purified(&without) {
                accepted.insert(without);
            }
        }
    }
    let accepted: Vec<String> = accepted.into_iter().collect();
    let unread = |part: &[String]| -> Vec<String> {
        let part = part.iter().filter(|script| !bash_reads(script));
        part.cloned().collect()
    };
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let parts = accepted.chunks(accepted.len() / 4 + 1);
        let threads: Vec<_> = parts.map(|part| scope.spawn(|| unread(part))).collect();
        let found = threads
            .into_iter()
            .map(|thread| thread.join().expect("ran"));
        found.flatten().collect()
    });
    eprintln!(
        "{tried} scripts, {} accepted, {} wrong",
        accepted.len(),
        wrong.len()
    );
    assert!(accepted.len() > 1000, "{} accepted", accepted.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}
