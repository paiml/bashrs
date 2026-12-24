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
mkdir d; $(mkdir d 2>/dev/null) || echo busy
mkdir d; "$(mkdir d 2>/dev/null)" 2>/dev/null || echo busy
mkdir d; $(mkdir d 2>/dev/null); echo $?
mkdir d; if ! $(mkdir d 2>/dev/null); then echo busy; fi
$(rm x 2>/dev/null) && echo removed
mkdir d; $x$(mkdir d 2>/dev/null) || echo busy
mkdir d; `mkdir d 2>/dev/null` || echo busy
mkdir d; "`mkdir d 2>/dev/null`" 2>/dev/null || echo busy
mkdir d; `mkdir d 2>/dev/null` && echo got
mkdir d; `mkdir d 2>/dev/null`; echo $?
mkdir d; echo `mkdir d 2>/dev/null` || echo busy
mkdir d; echo "`mkdir d 2>/dev/null; echo end`" && echo got
mkdir d; x=`echo a; eval 'mkdir d 2>/dev/null'` || echo busy
mkdir d; for i in 1 2 3; do [ $? -eq 0 ] || { echo stopped; break; }; echo "$i"; mkdir d 2>/dev/null; done
mkdir d; for i in 1 2; do echo "$?"; case $i in 1) mkdir d 2>/dev/null ;; esac; done
mkdir d; cmd_up() { mkdir d 2>/dev/null; }; set -- up; "cmd_$1" || echo busy
mkdir d; app_lock() { mkdir d 2>/dev/null; }; p=app; ${p}_lock || echo busy
mkdir d; app_lock() { mkdir d 2>/dev/null; }; p=app; eval "${p}_lock" || echo busy
mkdir d; app_lock() { mkdir d 2>/dev/null; }; p=app; run() { "$@"; }; run "${p}_lock" || echo busy
trap 'echo "exit $?"' EXIT; mkdir d; mkdir d 2>/dev/null
said() { echo "exit $?"; }; trap said EXIT; mkdir d; mkdir d 2>/dev/null
said() { echo "$1 $?"; }; x=end; trap "said $x" EXIT; mkdir d; mkdir d 2>/dev/null
trap 'exit $?' EXIT; true; rm x 2>/dev/null
mkdir d; (trap 'echo "exit $?"' EXIT; echo a; mkdir d 2>/dev/null)
mkdir d; x=$(trap 'echo "exit $?"' EXIT; mkdir d 2>/dev/null); echo "$x"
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

/// A script can notice the difference in ways that nobody can list, such as the text of
/// the error. So each `-p` and each `-f` is named.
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
        let (code, warnings) = purified(script);
        assert_eq!(code, expected);
        // Two edits of one kind on a line share a warning
        assert_eq!(warnings.len(), 1, "{script}: {warnings:?}");
        assert!(warnings.iter().all(|w| w.contains("|| exit 1`")));
    }
}

#[test]
fn test_1405_no_warning_where_nothing_changes() {
    for script in [
        "mkdir -p a",
        "mkdir -m 700 -p a",
        "rm -rf a",
        "mkdir a || exit 1",
        "if ! mkdir a; then exit 1; fi",
        "rm a && echo b",
    ] {
        assert_eq!(purified(script), (script.to_string(), vec![]), "{script}");
    }
}

/// Reading the text of the error is not followed, so the warning has to say it.
#[test]
fn test_1405_a_script_that_reads_the_error_text_is_warned() {
    let scripts = r#"
mkdir d; err=$(mkdir d 2>&1; true); [ -n "$err" ] && echo busy
mkdir d; mkdir d 2>&1 | grep -q d && echo busy
mkdir d; mkdir d 2>log; [ -s log ] && echo busy
case $(rm x 2>&1; true) in *x*) echo none ;; esac
"#;
    let others = others(&[("warned", scripts)]);
    assert!(others.is_empty(), "{}", others.join("\n"));
}
