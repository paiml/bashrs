//! #1495, #1496, #1500, #1501, #1502: rules that looked at the line, not at the command.
//!
//! Contract: `.pmat-work/1495/contract.json`.
#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;
use proptest::prelude::*;

fn has(rule: &str, script: &str) -> bool {
    lint_shell(script)
        .diagnostics
        .iter()
        .any(|d| d.code == rule)
}

fn check(rule: &str, clean: &[&str], faulty: &[&str]) {
    for script in clean {
        assert!(!has(rule, script), "false {rule}: {script}");
    }
    for script in faulty {
        assert!(has(rule, script), "lost {rule}: {script}");
    }
}

#[test]
fn test_1495_sec009_looks_at_the_database_command() {
    check(
        "SEC009",
        &[
            "sqlite3 shop.db 'select sum(price) from items'; echo \"$HOME\"",
            "sqlite3 shop.db 'select a from b' && echo \"$HOME\"",
            "sqlite3 shop.db 'select a from b' || echo \"$HOME\"",
            "sqlite3 shop.db 'select a from b' | while read -r x; do echo \"$x\"; done",
            "echo \"$HOME\"; sqlite3 shop.db 'select a from b'",
            "[ -n \"$1\" ] && mysql -e 'select a from b'",
        ],
        &[
            "sqlite3 shop.db \"select name from items where id = $1\"",
            "sqlite3 shop.db \"select name from items where id = $1\"; echo done",
            "echo a; sqlite3 shop.db \"select a; from b where id = $1\"",
            "echo \"select a from b where id = $1\" | mysql",
            "echo \"select a from b where id = $1\" | sudo mysql",
            "{ echo \"select a from b where id = $1\"; echo x; } | mysql",
            "q=\"select a from b where id = $1\"; mysql -e \"$q\"",
            "x=$(mysql -e \"select a from b where id = $1\"); echo ok",
            "sqlite3 shop.db >&2 \"select a from b where id = $1\"",
            "sqlite3 shop.db >| f \"select a from b where id = $1\"",
            "sqlite3 shop.db &> f \"select a from b where id = $1\"",
            "mysql <<< \"select a from b where id = $1\"",
        ],
    );
}

#[test]
fn test_1496_sc2135_accepts_what_the_shell_reads() {
    check(
        "SC2135",
        &[
            "for s in a b; do if [ \"$s\" = a ]; then n+=(\"$s\"); fi; done",
            "f() {\n  for s in a; do if [[ $s == @(a|b) ]]; then n=(\"$s\"); fi; done\n}",
            "while read -r x; do if ((x > 1)); then n[x]=1; fi; done < f",
            "for s in a;\n\ndo if b; then n+=(1); fi; done",
            "for s in a; do if b > c>d; then n+=(1); fi; done",
            "for s in a; do if b | c; then n+=(1); fi; done",
            "for s in a; do ( if a; then b; fi ); done",
            "bash <<E\nfor s in a; do if b; then n+=(1); fi; done\nE",
            "sh -c 'for s in a; do if b; then c; fi; done'",
        ],
        &[
            "for s in a b; then echo \"$s\"; done",
            "for s in a b; then n+=(\"$s\"); done",
            "while true; then n+=(1); done",
            "for s in a; do if b; then n+=(1); done",
            "sh -c 'for s in a; then b; done'",
            "for s in a; do if b; then n+=(1); fi > 2>x; done",
            "for s in a; ;; do if b; then n+=(1); fi; done",
            "for s in a; ; do if b; then n+=(1); fi; done",
            "for s in a;; do if b; then n+=(1); fi; done",
            "for s in a; do if x | ! y; then n+=(1); fi; done",
            "ssh h 'for s in a; then b; done'",
            "bash <<E\nfor s in a; then b; done\nE",
            "x=1; docker exec c sh -c 'while a; then b; done'",
        ],
    );
}

#[test]
fn test_1500_sc2089_needs_a_stored_quote() {
    check(
        "SC2089",
        &[
            "H=\"${d}/h\" G=1 \"${d}/run\" a >/dev/null 2>\"${d}/g\"",
            "a=\"x\" b='y'",
            "a=\"$(basename \"$1\")\"",
            "export a=\"x\" b=\"y\"",
            "a=\"x\"; echo \"b\"",
            "a=\"x\" # the 'name'",
        ],
        &[
            "a=\"-name '*.txt'\"\nfind . $a",
            "a='-name \"*.txt\"'\nfind . $a",
            "a=\"-name \\\"*.txt\\\"\"\nfind . $a",
            "export a=\"-name '*.txt'\"",
            "a=\"$b -name '*.txt'\"; find . $a",
        ],
    );
}

/// The place of the only finding of `rule`.
fn place(rule: &str, script: &str) -> [usize; 4] {
    let result = lint_shell(script);
    let mut found = result.diagnostics.iter().filter(|d| d.code == rule);
    let span = found.next().unwrap().span;
    assert!(found.next().is_none(), "{script}");
    [span.start_line, span.start_col, span.end_line, span.end_col]
}

#[test]
fn test_1495_a_finding_stands_at_its_place() {
    assert_eq!(
        place("SC2089", "b\n  a=\"-n '*.c'\"\nfind . $a"),
        [2, 3, 2, 15]
    );
    assert_eq!(place("SEC013", "b\ncp /tmp/work c\n"), [2, 4, 2, 14]);
    assert_eq!(place("REL005", "b\ncp /tmp/work c\n"), [2, 4, 2, 13]);
    let sh = "#!/bin/sh\necho \"$((2#101))\"\n";
    assert_eq!(place("SC2303", sh), [2, 1, 2, 18]);
}

#[test]
fn test_1501_a_name_that_is_not_fixed() {
    check(
        "REL005",
        &["ls /tmp/", "ls /tmp/.x", "ls \"/tmp/$x\"", "ls /tmp/1"],
        &["ls /tmp/_x", "ls /tmp/x"],
    );
}

const AT_TMP: [&str; 13] = [
    "a=/tmp/work",
    "a=\"/tmp/work\"",
    "a='/tmp/work'",
    "a=/var/tmp/work",
    "echo a > /tmp/work",
    "echo a >/tmp/work",
    "a=${X:-/tmp/work}",
    "a=${X-/tmp/work}",
    "a=/x:/tmp/work",
    "a=1 cc -o/tmp/work b.c",
    "a=1 curl -o b file:///tmp/work",
    "a=//tmp/work",
    "cp /data/tmp/x /tmp/work",
];

#[test]
fn test_1501_a_path_in_tmp_starts_with_tmp() {
    let elsewhere = [
        "a=/data/tmp/work",
        "a=\"/data/tmp/work\"",
        "a=$ROOT/tmp/work",
        "a=\"${ROOT}/tmp/work\"",
        "a=$(pwd)/tmp/work",
        "a=./tmp/work",
        "a=~/tmp/work",
        "a=/my-var/tmp/work",
        "a=/data/var/tmp/work",
    ];
    check("REL005", &elsewhere, &AT_TMP);
    check("SEC013", &elsewhere, &AT_TMP);
    check("REL005", &["cp ab/tmp/work c", "cc -Iab/tmp/work c"], &[]);
}

#[test]
fn test_1501_the_finding_names_the_path_in_the_script() {
    let result = lint_shell("cp /data/tmp/x /var/tmp/work\n");
    let found = result
        .diagnostics
        .iter()
        .find(|d| d.code == "REL005")
        .unwrap();
    assert!(
        found.message.contains("`/var/tmp/work`"),
        "{}",
        found.message
    );
    assert_eq!((found.span.start_col, found.span.end_col), (16, 29));
}

#[test]
fn test_1502_bash_reads_a_base_everywhere() {
    check(
        "SC2303",
        &[
            "#!/usr/bin/env bash\necho \"$((2#101))\"",
            "#!/bin/bash\nif (( 16#FF )); then echo a; fi",
            "echo \"$((2#101))\"",
            "#!/bin/ksh\necho \"$((2#101))\"",
            "#!/bin/sh\necho \"$((101))\" # $((2#101))",
        ],
        &[
            "#!/bin/sh\necho \"$((2#101))\"",
            "#!/bin/sh\na=$((16#FF))",
            "#!/bin/sh -e\necho \"$((2#101))\"",
            "#!/usr/bin/env sh\necho \"$((2#101))\"",
            "# shellcheck shell=sh\necho \"$((2#101))\"",
            "#!/bin/dash\necho \"$((2#101))\"",
        ],
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn prop_1501_the_start_of_the_word_decides(folder in "(/[a-z0-9_.-]{0,6}[a-z0-9_]){1,3}", name in "[a-z][a-z0-9]{0,8}", before in "[ =:\"'>,-]") {
        prop_assume!(folder != "/var");
        let elsewhere = format!("a=1 b={folder}/tmp/{name}\n");
        prop_assert!(!has("REL005", &elsewhere) && !has("SEC013", &elsewhere), "{}", elsewhere);
        let close = if "\"'".contains(&before) { before.as_str() } else { "" };
        let there = format!("a=1 b={before}/tmp/{name}{close}\n");
        prop_assert!(has("REL005", &there) && has("SEC013", &there), "{}", there);
    }
}
