//! `mkdir` and `rm` where the script looks at the result (#1405).

use super::handed_on_tests::others;
use super::purify_source;

/// The folder `d` is there already, so `mkdir d` fails and `mkdir -p d` does not.
const SAME: &str = r#"
mkdir d; mkdir d 2>/dev/null || echo busy
mkdir d; mkdir d 2>/dev/null && echo got
mkdir d; true && mkdir d 2>/dev/null || echo busy
mkdir d; ! mkdir d 2>/dev/null && echo busy
mkdir d; if mkdir d 2>/dev/null; then echo got; else echo busy; fi
mkdir d; if ! mkdir d 2>/dev/null; then echo busy; fi
mkdir d; if false; then :; elif mkdir d 2>/dev/null; then echo got; else echo busy; fi
mkdir d; until mkdir d 2>/dev/null; do echo busy; rmdir d; done; echo got
mkdir d; while ! mkdir d 2>/dev/null; do echo busy; rmdir d; done; echo got
mkdir d; mkdir d 2>/dev/null; echo $?
mkdir d; mkdir d 2>/dev/null; rc=$?; echo "$rc"
mkdir d; mkdir d 2>/dev/null; if [ $? -ne 0 ]; then echo busy; fi
mkdir d; mkdir d 2>/dev/null; case $? in 0) echo got ;; *) echo busy ;; esac
mkdir d; command mkdir d 2>/dev/null || echo busy
mkdir d; take() { mkdir d 2>/dev/null; }; take || echo busy
mkdir d; take() { mkdir "$1" 2>/dev/null; return; }; if take d; then echo got; else echo busy; fi
mkdir d; take() { mkdir d 2>/dev/null; return $?; }; take || echo busy
mkdir d; take() { mkdir d 2>/dev/null; }; take; echo $?
mkdir d; take() { mkdir d 2>/dev/null; }; again() { take; }; again || echo busy
mkdir d; again() { take; }; take() { mkdir d 2>/dev/null; }; again || echo busy
mkdir d; run() { "$@"; }; take() { mkdir d 2>/dev/null; }; run take || echo busy
mkdir d; take() { if [ -n "$1" ]; then mkdir "$1" 2>/dev/null; fi; }; take d || echo busy
mkdir d; x=$(mkdir d 2>/dev/null) || echo busy
mkdir d; x="$(mkdir d 2>/dev/null)" || echo busy
mkdir d; x=`mkdir d 2>/dev/null` || echo busy
mkdir d; x=`mkdir d 2>/dev/null; echo $?`; echo "$x"
mkdir d; take() { mkdir d 2>/dev/null; }; x=$(take) || echo busy
mkdir d; eval 'mkdir d 2>/dev/null' || echo busy
mkdir d; f() { eval 'mkdir d 2>/dev/null'; }; f || echo busy
mkdir d; sh -c 'mkdir d 2>/dev/null' || echo busy
mkdir d; f() { eval 'if true; then mkdir d 2>/dev/null; fi'; }; f; echo $?
mkdir d; eval 'take() { mkdir d 2>/dev/null; }'; take || echo busy
mkdir d; take() { mkdir d 2>/dev/null; }; eval 'take || echo busy'
mkdir d; take() { mkdir d 2>/dev/null; }; trap 'take || echo busy' EXIT
mkdir d; take() { mkdir d 2>/dev/null; }; cb=take; $cb || echo busy
mkdir d; take() { mkdir d 2>/dev/null; }; x=d; eval "take $x" || echo busy
mkdir d; run() { "$@"; }; run mkdir d 2>/dev/null || echo busy
mkdir d; run() { if "$@"; then echo got; else echo busy; fi; }; take() { mkdir d 2>/dev/null; }; run take
mkdir d; mkdir d 2>/dev/null & wait $! || echo busy
mkdir d; while [ $? -eq 0 ]; do mkdir d 2>/dev/null; done; echo busy
mkdir d; mkdir d 2>/dev/null; { echo $?; }
mkdir d; show() { echo $?; }; mkdir d 2>/dev/null; show
cat <<EOF\nmkdir d$(mkdir d; mkdir d 2>/dev/null || echo busy)\nEOF
mkdir d; for i in $(mkdir d 2>/dev/null || echo busy); do echo "$i"; done
mkdir d; case $(mkdir d 2>/dev/null || echo busy) in busy) echo busy ;; esac
mkdir d; [[ $(mkdir d 2>/dev/null || echo busy) == busy ]] && echo busy
mkdir d; echo "${x:-$(mkdir d 2>/dev/null || echo busy)}"
mkdir d; echo "$(($(mkdir d 2>/dev/null; echo $?) + 1))"
mkdir d; echo busy > "$(mkdir d 2>/dev/null || echo out)"; ls
rm x 2>/dev/null || echo none
rm x 2>/dev/null; echo $?
if rm x 2>/dev/null; then echo removed; else echo none; fi
gone() { rm x 2>/dev/null; }; gone || echo none
"#;

/// F-PURIFY-029
#[test]
fn falsify_PURIFY_029_a_result_that_the_script_looks_at_is_the_same() {
    let others = others(&[("same", SAME)]);
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// Every construct that hands on the result of its last command, in each other one.
#[test]
fn test_1405_the_result_is_followed_through_nested_constructs() {
    let around = [
        "( @ )",
        "{ true; @; }",
        "true && @",
        "true | @",
        "if true; then @; fi",
        "if false; then :; else @; fi",
        "case a in a) @ ;; esac",
        "for i in 1; do @; done",
        "{ f() { @; }; f; }",
        "{ @; } >out",
        "eval '@'",
    ];
    let looks = ["if @; then echo got; else echo busy; fi", "@; echo $?"];
    let mut scripts = String::new();
    for outer in around {
        for inner in around
            .iter()
            .filter(|i| !(i.contains('\'') && outer.contains('\'')))
        {
            // The function of the inner construct needs a name of its own
            let inner = inner.replace("f()", "g()").replace("; f;", "; g;");
            let command = outer.replace('@', &inner.replace('@', "mkdir d 2>/dev/null"));
            for look in looks {
                scripts += &format!("mkdir d; {}\n", look.replace('@', &command));
            }
        }
    }
    assert_eq!(scripts.lines().count(), 240);
    let others = others(&[("same", &scripts)]);
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// The last line of the purified script, and its warnings
fn purified(script: &str) -> (String, Vec<String>) {
    let purified = purify_source(&format!("#!/bin/bash\n{script}\n")).expect(script);
    let last = purified.code.lines().last().map(str::to_string);
    let warnings = purified.warnings.into_iter().map(|w| w.message);
    (last.expect("a line"), warnings.collect())
}

#[test]
fn test_1405_elsewhere_a_second_run_does_not_fail() {
    for (script, expected) in [
        ("mkdir a", "mkdir -p a"),
        ("rm a", "rm -f a"),
        ("mkdir a; mkdir b", "mkdir -p a; mkdir -p b"),
        ("mkdir a; true; b=$?", "mkdir -p a; true; b=$?"),
        ("[ -d a ] || mkdir a", "[ -d a ] || mkdir -p a"),
        ("[ -f a ] && rm a", "[ -f a ] && rm -f a"),
        ("if b; then mkdir a; fi", "if b; then mkdir -p a; fi"),
        ("if mkdir a; b; then c; fi", "if mkdir -p a; b; then c; fi"),
        ("mkdir a | cat || b", "mkdir -p a | cat || b"),
        ("f() { mkdir a; }; f", "f() { mkdir -p a; }; f"),
        (
            "f() { mkdir a; b; }; f || c",
            "f() { mkdir -p a; b; }; f || c",
        ),
        ("eval 'rm a'", "eval 'rm -f a'"),
        ("a=`mkdir b; c`", "a=\"$(mkdir -p b; c)\""),
        ("mkdir a & wait", "mkdir -p a & wait"),
    ] {
        assert_eq!(purified(script), (expected.to_string(), vec![]), "{script}");
    }
}

/// Nobody can see that `set -e` is meant to end the script here.
#[test]
fn test_1405_a_folder_that_may_be_a_lock_gives_a_warning() {
    for script in [
        "mkdir lock",
        "mkdir \"$LOCKDIR\"",
        "mkdir /tmp/app.lock",
        "mkdir a my-lock",
    ] {
        let (_, warnings) = purified(script);
        assert!(
            warnings.iter().any(|w| w.contains("|| exit 1")),
            "{script}: {warnings:?}"
        );
    }
    for script in [
        "mkdir blocks",
        "mkdir clock",
        "mkdir -p lock",
        "mkdir lock || exit 1",
        "rm lock",
    ] {
        let (_, warnings) = purified(script);
        assert!(warnings.is_empty(), "{script}: {warnings:?}");
    }
}
