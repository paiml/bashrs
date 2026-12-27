#![allow(clippy::unwrap_used)]
use super::*;

fn checked(source: &str) -> Vec<(usize, String)> {
    checked_names(&Script::new(source))
}

/// `case $f in` with these arms, `esac`, and what follows it.
fn guard(arms: &str, rest: &str) -> String {
    format!("case $f in\n{arms}\nesac{rest}\n")
}

fn holds(source: &str) -> bool {
    !checked(source).is_empty()
}

#[test]
fn test_1471_a_guard_that_holds() {
    assert_eq!(
        checked("ls\ncase $1 in\n02 | 05) ;;\n*) exit 1 ;;\nesac\ncp \"$1\" o\n"),
        [(4, "1".to_string())]
    );
    for head in ["$f", "\"$f\"", "${f}", "\"${f}\""] {
        let source = format!("case {head} in a) ;; *) exit ;; esac");
        assert_eq!(checked(&source), [(0, "f".to_string())], "{source}");
    }
    assert_eq!(checked("case $a_1 in b) ;; *) exit ;; esac")[0].1, "a_1");
    for arms in [
        "a) x=1; echo b ;;\n*) echo bad >&2; exit 2 ;;",
        "(a | 'b' | \"c-1.2\") ;;\n(*) exit 1",
        "a) exit 3 ;;\nb) ;;\n*) if x; then y; fi; exit 1 ;;",
        "a) ;;\n*) exit 0 ;;",
    ] {
        assert!(holds(&guard(arms, "")), "{arms}");
    }
    for rest in [
        ";",
        " # done",
        "\nf=$2",
        "\nshift; set -- a",
        "\ng() { h=1; }",
        "\nread -r g",
        "\ntrap \"g_f=1; h=\\$f\" EXIT",
        "\nwhile a; do ff=$2; g=\"x$f\"; done",
        "\nwhile a; do b $f; done",
    ] {
        assert!(holds(&guard("a) ;;\n*) exit 1 ;;", rest)), "{rest}");
    }
}

#[test]
fn test_1471_an_arm_that_is_no_check() {
    for arms in [
        "a) ;;",
        "",
        "a) ;;\n*) echo no ;;",
        "*) echo no ;;\n*) exit 1 ;;",
        "a) ;;\n*) return 1 ;;",
        "a) ;;\n*) [ -n \"$g\" ] || exit 1 ;;",
        "a) ;;\n*) if x; then exit 1; fi ;;",
        "a) ;;\n*) (exit 1) ;;",
        "a) ;;\n*) echo | exit 1 ;;",
        "a) ;;\n*) exit 1 & ;;",
        "a) ;;\n*) { exit 1; } & ;;",
        "a) ;;\n*) echo 'exit 1' ;;",
        "a) ;;\n*) echo \"$(exit 1)\" ;;",
        "a) ;;\n*) case $g in b) ;; *) exit 1 ;; esac ;;",
        "a) case $g in b) ;; *) exit 1 ;; esac ;;",
        "*) exit 1 ;;\na) ;;",
        "a*) ;;\n*) exit 1 ;;",
        "$g) ;;\n*) exit 1 ;;",
        "a/b) ;;\n*) exit 1 ;;",
        ".) ;;\n*) exit 1 ;;",
        "'') ;;\n*) exit 1 ;;",
        "a) ;; ..) ;;\n*) exit 1 ;;",
    ] {
        assert!(!holds(&guard(arms, "")), "{arms}");
    }
}

#[test]
fn test_1471_a_value_that_can_change() {
    for arm in [
        "f=$2",
        "f+=/$2",
        "shift",
        "set -- \"$2\"",
        "read -r f",
        "read -r \"$g\"",
        "printf -v f %s \"$2\"",
        "printf -vf %s \"$2\"",
        "mapfile -t f",
        "getopts ab f",
        "eval \"$2\"",
        ". ./x",
        "source x",
        "for f in *; do :; done",
        "declare -n g=f",
        "local f=$2",
        "declare \"f=$2\"",
        "declare \"$2\"",
        "trap \"x; f=\\$2\" EXIT",
    ] {
        let source = guard(&format!("a) {arm} ;;\n*) exit 1 ;;"), "");
        assert!(!holds(&source), "{source}");
        // A loop or a function can do it before the use, wherever it stands.
        let ok = "a) ;;\n*) exit 1 ;;";
        for rest in [
            format!("\nwhile x; do cp \"$f\" o; {arm}; done"),
            format!("\ng() {{ {arm}; }}\ng\ncp \"$f\" o"),
        ] {
            assert!(!holds(&guard(ok, &rest)), "{rest}");
        }
    }
    let ok = "a) ;;\n*) exit 1 ;;";
    for rest in ["\nread f", "\nx && f=$2", "\nx || shift", "\nf=$2 | x"] {
        assert!(!holds(&guard(ok, rest)), "{rest}");
    }
}

#[test]
fn test_1471_a_case_that_may_not_run() {
    let case = "case $f in a) ;; *) exit 1 ;; esac";
    for source in [
        format!("if x; then {case}; fi"),
        format!("while x; do\n{case}\ndone"),
        format!("g() {{\n{case}\n}}"),
        format!("({case})"),
        format!("(\n{case}\n)"),
        format!("x && {case}"),
        format!("x | {case}"),
        format!("{case} | x"),
        "case $f in a) ;; *) exit 1\nesac | x".to_string(),
        format!("{case} &"),
        format!("{case} || x"),
        format!("{case}; cp \"$f\" o"),
        format!("echo '\n{case}\n'"),
        format!("cat <<E\n{case}\nE"),
        format!("x=$({case})"),
        "case $f$g in a) ;; *) exit 1 ;; esac".to_string(),
        "case x$f in a) ;; *) exit 1 ;; esac".to_string(),
        "case ${f:-a} in a) ;; *) exit 1 ;; esac".to_string(),
        "case $(f) in a) ;; *) exit 1 ;; esac".to_string(),
        "case $# in a) ;; *) exit 1 ;; esac".to_string(),
        "case $@ in a) ;; *) exit 1 ;; esac".to_string(),
        "case $REPLY in a) ;; *) exit 1 ;; esac".to_string(),
        "case f in a) ;; *) exit 1 ;; esac".to_string(),
    ] {
        assert!(!holds(&source), "{source}");
    }
}
