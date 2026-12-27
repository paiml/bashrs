//! 8.3.1, "no false error" (#1492 and the tickets named below). Each pair is a correct line that
//! was reported, and a real defect of the same form that must keep its finding.
#![allow(clippy::unwrap_used)]

use super::{lint_shell, Severity};
use proptest::prelude::*;

fn worst(script: &str, code: &str) -> Option<Severity> {
    let found = lint_shell(script).diagnostics.into_iter();
    found
        .filter(|d| d.code == code)
        .map(|d| d.severity)
        .max_by_key(|s| match s {
            Severity::Error => 2,
            Severity::Warning => 1,
            _ => 0,
        })
}

fn silent(code: &str, body: &str) {
    for shell in ["sh", "bash"] {
        let script = format!("#!/bin/{shell}\n{body}\n");
        assert_eq!(worst(&script, code), None, "{code} on {script}");
    }
}

fn fires(code: &str, severity: Severity, body: &str) {
    let script = format!("#!/bin/sh\n{body}\n");
    assert_eq!(worst(&script, code), Some(severity), "{code} on {script}");
}

fn error(code: &str, body: &str) {
    fires(code, Severity::Error, body);
}

fn warning(code: &str, body: &str) {
    fires(code, Severity::Warning, body);
}

// ---------------------------------------------------------------- #1492

#[test]
fn test_1492_sec009_reads_the_query_not_the_substitution_around_it() {
    silent("SEC009", r#"[ "$(sqlite3 :memory: "select 1+1")" = 2 ]"#);
    silent("SEC009", r#"[ "$(sqlite3 :memory: "select 1+1")" = "$2" ]"#);
    error("SEC009", r#"sqlite3 db "select * from t where a = $x""#);
    error("SEC009", r#"[ "$(sqlite3 db "select $1")" = 2 ]"#);
    error("SEC009", r#"[ "$(sqlite3 db "select $(cat q)")" = 2 ]"#);
    error(
        "SEC009",
        r#"sqlite3 a "insert into t values ('$(sqlite3 b "select 1")')""#,
    );
    error("SEC009", r#"r=$(echo "select $1" | sqlite3 db)"#);
}

#[test]
fn test_1492_sec003_braces_that_are_an_argument_are_safe() {
    silent(
        "SEC003",
        r#"sh -c 'cd "$1" && find . -type f -exec sh -c "$3" "$2" {} +' _ a b 'for f; do cmp -s "$f" "$0/$f"; done'"#,
    );
    error("SEC003", r#"find . -exec sh -c "cat {}" \;"#);
    error("SEC003", r#"sh -c 'find . -exec sh -c "rm {}" \;'"#);
    error(
        "SEC003",
        r#"sh -c 'find . -exec sh -c "$1" {} + ; find . -exec sh -c "rm {}" \;' _ x"#,
    );
    error("SEC003", r#"find . -exec sh -c "sudo -- {}" \;"#);
}

#[test]
fn test_1492_sec022_a_constant_key_added_once_is_a_warning() {
    let key = r#"key="ssh-ed25519 AAAA me"; "#;
    let add = r#"grep -qxF "$key" ~/.ssh/authorized_keys || printf "%s\n" "$key" >> ~/.ssh/authorized_keys"#;
    warning("SEC022", &format!("{key}{add}"));
    warning(
        "SEC022",
        "grep -qF 'ssh-ed25519 A me' ~/.ssh/authorized_keys || echo 'ssh-ed25519 A me' >> ~/.ssh/authorized_keys",
    );
    error(
        "SEC022",
        "curl -s https://example.org/key >> ~/.ssh/authorized_keys",
    );
    for body in [
        // The key comes from outside.
        add.to_string(),
        format!("key=$1; {add}"),
        format!("{key}key=$1; {add}"),
        format!(r#"key="$(curl -s https://example.org/key)"; {add}"#),
        // Nothing asks whether the key is there, or another key or file is asked for.
        format!(r#"{key}echo "$key" >> ~/.ssh/authorized_keys"#),
        format!(
            r#"{key}grep -qxF other ~/.ssh/authorized_keys || echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        format!(r#"{key}grep -qxF "$key" /tmp/f || echo "$key" >> ~/.ssh/authorized_keys"#),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys && echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        format!(
            r#"{key}grep -xF "$key" ~/.ssh/authorized_keys || echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        // Something else is added too.
        format!("{key}{add}; curl -s https://example.org/key >> ~/.ssh/authorized_keys"),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys || echo "$key" `cat k` >> ~/.ssh/authorized_keys"#
        ),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys || cat "$key" >> ~/.ssh/authorized_keys"#
        ),
    ] {
        error("SEC022", &body);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// NEST-001
    #[test]
    fn prop_1492_skip_is_total(text in "[a\\\\\"'`$(){}\\[\\] ;é]{0,40}", at in 0usize..41) {
        let bytes = text.as_bytes();
        if let Some(end) = super::nesting::skip(bytes, at) {
            prop_assert!(end > at && end <= bytes.len());
        }
    }
}
