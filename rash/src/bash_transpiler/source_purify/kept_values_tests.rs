//! F-PURIFY-027: values that a redirect sets. F-PURIFY-028: redirects that fail.

use super::option_tests::run;
use super::purify_source;

/// What makes the redirect; `R` is the place of it
const COMMANDS: [&str; 18] = [
    "cat R",
    "env true R",
    "no-such-program R 2>/dev/null",
    "\"$program\" R",
    "command cat R",
    "command cat -v R",
    "command command cat R",
    "command -v cat R",
    "command read x R",
    "R",
    "read x R",
    "echo a R",
    "f R",
    "{ cat; } R",
    "( cat ) R",
    "while read x; do echo \"$x\"; done R",
    "if read x; then echo \"$x\"; fi R",
    "exec cat R",
];

/// `V` is the value. `in` is an empty file.
const REDIRECTS: [&str; 5] = [
    "<<<\"V\"",
    "<<E\nV\nE\n",
    ">\"out.V\"",
    "2>>\"out.V\"",
    "<\"in${none-V}\"",
];

const VALUES: [&str; 9] = [
    "${v:=8}",
    "${v=8}",
    "${none:-${v:=8}}",
    "$((n++))",
    "$((--n))",
    "$((n += 2))",
    "$(((n = 3) > 1))",
    "$((n == 1 && n <= 2))",
    "${v:?none}",
];

/// `C` is the command
const PLACES: [&str; 9] = [
    "C",
    "C | cat",
    "echo a | C",
    "C & wait",
    "! C",
    "if C; then echo yes; fi",
    "( C; echo \"$v $n\" )",
    "echo \"$(C; echo \"$v $n\")\"",
    "{ C; echo \"$v $n\"; } | cat",
];

/// The command with its here-document, if any, after the rest of the line
fn script(command: &str, redirect: &str, value: &str, place: &str) -> String {
    let redirect = redirect.replace('V', value);
    let (redirect, body) = redirect.split_once('\n').unwrap_or((&redirect, ""));
    let line = place.replace('C', &command.replace('R', redirect));
    format!(
        "program=cat\nn=1\nf() {{ cat; }}\n: >in.8\n: >in1\n{line}\n{body}\
         echo \"after ${{v-}} $n\"\n"
    )
}

/// How many do the same, how many are refused or have a warning, and what differs
fn compare(scripts: &[String]) -> (usize, usize, Vec<String>) {
    let parent = tempfile::tempdir().unwrap();
    let check = |(i, part): (usize, &[String])| {
        let (mut same, mut named, mut silent) = (0, 0, Vec::new());
        let dir = parent.path().join(i.to_string());
        for script in part {
            let purified = purify_source(script).ok();
            let Some(purified) = purified.filter(|p| p.warnings.is_empty()) else {
                named += 1;
                continue;
            };
            let (bash, sh) = (run("bash", script, &dir), run("sh", &purified.code, &dir));
            if bash == sh {
                same += 1;
            } else {
                silent.push(format!("{script}bash: {bash:?}\nsh: {sh:?}\n"));
            }
        }
        (same, named, silent)
    };
    let (mut same, mut named, mut silent) = (0, 0, Vec::new());
    std::thread::scope(|scope| {
        let check = &check;
        let parts = scripts.chunks(scripts.len().div_ceil(8)).enumerate();
        let threads: Vec<_> = parts.map(|p| scope.spawn(move || check(p))).collect();
        for thread in threads {
            let found = thread.join().unwrap();
            same += found.0;
            named += found.1;
            silent.extend(found.2);
        }
    });
    (same, named, silent)
}

fn is_same_or_named(scripts: &[String]) {
    let (same, named, mut silent) = compare(scripts);
    let count = silent.len();
    silent.truncate(40);
    let silent = silent.join("\n");
    assert!(count == 0, "{count} differ, {same} are the same:\n{silent}");
    // Most of them have to be translated
    assert!(same > named, "{same} are the same, {named} are named");
}

#[test]
fn falsify_PURIFY_027_a_value_set_in_a_redirect_is_the_same_or_named() {
    let mut scripts = Vec::new();
    for command in COMMANDS {
        for redirect in REDIRECTS {
            for value in VALUES {
                let of = |place| script(command, redirect, value, place);
                scripts.extend(PLACES.map(|p| format!("#!/bin/bash\n{}", of(p))));
            }
        }
    }
    is_same_or_named(&scripts);
}

/// What stands before the command, and after it
const AROUND: [(&str, &str); 32] = [
    ("set -u\n", ""),
    ("set -eu\n", ""),
    ("set -eu\nset +e\n", ""),
    ("set -u\nif [ $# = 1 ]; then set -e; fi\n", ""),
    ("set -u\nstrict() { set -e; }\n", ""),
    ("set -u\n( set -e )\n", ""),
    ("set -u\n", "set -e\n"),
    ("set -e\n", ""),
    ("", "cat() { while read -r l; do echo \"$l\"; done; }\n"),
    ("cat() { while read -r l; do echo \"$l\"; done; }\n", ""),
    ("cat() { :; }\nunset -f cat\n", ""),
    ("if [ $# = 1 ]; then cat() { :; }; fi\n", ""),
    ("[ $# = 0 ] || cat() { :; }\n", ""),
    (
        "g() { cat <<<\"$((n++))\"; echo \"$n\"; }\n",
        "cat() { :; }\ng\n",
    ),
    ("set -u\nset -- -type f -e\n", ""),
    ("set -u\nset x -e\n", ""),
    ("set + -eu\n", ""),
    ("set -eu${none:+x}\n", ""),
    ("set -u\nnone=\nset -e\"$none\"\n", ""),
    ("strict=-eu\nset $strict\n", ""),
    ("strict=-eu\neval \"set $strict\"\n", ""),
    ("set -u\nset -e -- a\n", ""),
    ("set -eu\neval 'set +e'\n", ""),
    ("set -eu\nset=set\n$set +e\n", ""),
    ("set -eu\ng() { eval \"$1\"; }\ng 'set +e'\n", ""),
    ("set -eu\n. ./code\n", ""),
    ("set -u\neval 'set -e'\n", ""),
    ("set -u\nset=set\n$set -e\n", ""),
    ("{ set -eu; } <missing\n", ""),
    ("cat() { :; }\neval 'unset -f cat'\n", ""),
    ("cat() { :; }\nunset=unset\n$unset -f cat\n", ""),
    ("{ cat() { :; }; } <missing\n", ""),
];

const LOOKED_AT: [&str; 9] = [
    "C",
    "C || echo no",
    "if C; then echo yes; else echo no; fi",
    "! C",
    "C && echo yes",
    "h() { C; echo in; }; h || echo no",
    "( C; echo in ) || echo no",
    "echo \"$(C; echo in)\"",
    "while C; do echo in; break; done",
];

#[test]
fn falsify_PURIFY_028_a_failed_redirect_ends_the_same_scripts_or_is_named() {
    let mut scripts = Vec::new();
    for (before, after) in AROUND {
        for command in ["cat R", "read x R", "f R", "{ cat; } R", "( cat ) R"] {
            for redirect in REDIRECTS {
                for value in ["$none", "${none:?no}", "$((n++))", "$n"] {
                    let of = |place| script(command, redirect, value, place);
                    let around = |place| format!("#!/bin/bash\n{before}{}{after}", of(place));
                    scripts.extend(LOOKED_AT.map(around));
                }
            }
            for redirect in ["<missing", ">missing/file"] {
                let of = |place| script(command, redirect, "", place);
                let around = |place| format!("#!/bin/bash\n{before}{}{after}", of(place));
                scripts.extend(LOOKED_AT.map(around));
            }
        }
    }
    is_same_or_named(&scripts);
}

fn refusal(script: &str) -> String {
    let result = purify_source(&format!("#!/bin/bash\n{script}\n"));
    result.expect_err(script).to_string()
}

#[test]
fn test_1357_a_value_that_only_sh_keeps_is_refused() {
    let what = "in a redirect of a program, where bash forgets the new value and sh keeps it. \
                Set the variable on a line before it";
    for (script, line, value) in [
        ("cat <<E\n${v:=8}\nE", 3, "${v:=8}"),
        ("cat <<<\"row $((n++))\"", 2, "$((n++))"),
        ("date >out.$((i = i + 1))", 2, "$((i = i + 1))"),
        ("< in.$((i++))", 2, "$((i++))"),
        ("( date ) >out.$((i++))", 2, "$((i++))"),
        ("{ date; } >out.$((i++)) &", 2, "$((i++))"),
        ("command cat <<<${v=1}", 2, "${v=1}"),
        ("command grep -v x <<<${v=1}", 2, "${v=1}"),
        ("command -p command cat <<<${v=1}", 2, "${v=1}"),
        ("\"$x\" >${v=1}", 2, "${v=1}"),
        ("x=$(date >out.$((i++)); echo $i)", 2, "$((i++))"),
    ] {
        let expected = format!("No POSIX sh equivalent: line {line}: `{value}` {what}");
        assert_eq!(refusal(script), expected, "{script}");
    }
}

#[test]
fn test_1357_a_value_that_both_shells_treat_alike_is_no_reason_to_refuse() {
    for script in [
        "read x <<E\n${v:=8}\nE",
        "echo a >out.$((i++))",
        "f() { cat; }\nf <<E\n${v:=8}\nE",
        "{ date; } >out.$((i++))",
        "( cat ) <<E\n${v:=8}\nE",
        "date >out.$((i++)) &",
        "( date ) >out.$((i++)) &",
        "date >out.$((i++)) | cat",
        "echo a | { cat; } >out.$((i++))",
        "read x <<<\"${v:?none}\" | cat",
        ">out.$((i++))",
        "command read x <<<$((i++))",
        "command -v cat >out.$((i++))",
        "command command -v cat >out.$((i++))",
        "command >out.$((i++))",
        "date \"$((i++))\" >out",
        "date >out.$((i + 1))",
        "cat <<E\n$((i == 1)) ${v:-1} $(echo $((i++)))\nE",
    ] {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n"));
        let warnings = purified.expect(script).warnings;
        assert_eq!(warnings, [], "{script}");
    }
}

#[test]
fn test_1357_a_missing_value_in_the_text_for_a_builtin_is_refused() {
    let what = "in the text of a here-document, where sh goes on";
    for script in [
        "echo a <<<\"${v:?none}\"",
        "<<<\"${v:?none}\"",
        "<<E\n\n${v:?none}\nE",
        "command read x <<<\"${v:?none}\"",
        "{ cat; } <<<\"${v:?none}\"",
    ] {
        let found = refusal(script);
        assert!(
            found.ends_with(&format!("`${{v:?none}}` {what}")),
            "{script}: {found}"
        );
    }
}

/// The original runs in sh too.
#[test]
fn test_1357_a_redirect_in_a_script_for_sh_stays() {
    for script in [
        "cat <<E\n${v:=8} $((n = n + 1))\nE",
        "date >\"out.$((i = i + 1))\"",
        "{ date; } >\"${log:?}\" &",
        "read -r x <<E\n${v:?none}\nE",
    ] {
        let source = format!("#!/bin/sh\n{script}\n");
        let purified = purify_source(&source).expect(script);
        assert_eq!(purified.code, source);
        assert_eq!(purified.warnings, [], "{script}");
    }
}

#[test]
fn test_1357_a_missing_file_name_that_ends_only_sh_is_named() {
    let warnings = |script: &str| {
        let shebang = if script.starts_with("#!") {
            ""
        } else {
            "#!/bin/bash\n"
        };
        let purified = purify_source(&format!("{shebang}{script}\n"));
        purified.expect(script).warnings
    };
    for script in [
        "date >\"${log:?}\"",
        "date 2>\"${log?none}\"",
        "( date ) >\"${log:?}\"",
        "{ date; } >\"${log:?}\" &",
        "set -u\ndate >\"$log\"",
    ] {
        let found = warnings(script);
        assert_eq!(found.len(), 1, "{script}: {found:?}");
        assert!(found[0].message.contains("sh ends the script here"));
        assert_eq!(found[0].line, script.lines().count() + 1, "{script}");
    }
    for script in [
        "set -e\ndate >\"${log:?}\"",
        "read x <\"${log:?}\"",
        "date >\"${log:?}\" | cat",
        "set -u\nlog=a\ndate >\"$log\"",
        "date >\"$log\"",
        "set -eu\ndate >\"$log\"",
        "#!/bin/bash -eu\ndate >\"$log\"",
        "set -e -u -- \"$options\"\ndate >\"$log\"",
        "set -eu\ng() { echo a; }\ng\ndate >\"$log\"",
    ] {
        assert_eq!(warnings(script), [], "{script}");
    }
    for script in [
        "set -eu\ndate >\"$log\" || echo no",
        "set -eu\nif date >\"$log\"; then echo yes; fi",
        "set -eu\n! date >\"$log\"",
        "set -eu\nf() { date >\"$log\"; }\nf || echo no",
        "set -eu\nset +e\ndate >\"$log\"",
        "set -eu\nset $options\ndate >\"$log\"",
        "set -u\nset -- -e\ndate >\"$log\"",
        "set -u\nset -- -type f\ndate >\"$log\"",
        "set -eu\neval 'set +e'\ndate >\"$log\"",
        "set -eu\ng() { eval \"$1\"; }\ng 'set +e'\ndate >\"$log\"",
        "set -u\nif false; then set -e; fi\ndate >\"$log\"",
        "set -u\ndate >\"$log\"\nset -e",
    ] {
        assert!(!warnings(script).is_empty(), "{script}");
    }
}

#[test]
fn test_1357_a_failed_redirect_of_a_block_under_errexit_is_named() {
    let warnings = |script: &str| {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n"));
        purified.expect(script).warnings
    };
    let expected = "if `<\"$1\"` fails, `set -e` ends the script in bash; dash before 0.5.12 and \
                    busybox print the error and go on after the block";
    for script in [
        "set -e\nwhile read -r x; do echo \"$x\"; done <\"$1\"",
        "set -e\nf() { { cat; } <\"$1\"; }",
        "set -e\ntrue && { cat; } <\"$1\"",
    ] {
        let found = warnings(script);
        assert_eq!(found.len(), 1, "{script}: {found:?}");
        assert_eq!((found[0].line, found[0].message.as_str()), (3, expected));
    }
    for script in [
        "{ cat; } <\"$1\"",
        "set -e\n{ cat; } <\"$1\" || exit 1",
        "set -e\nif { cat; } <\"$1\"; then echo yes; fi",
        "set -e\n( cat ) <\"$1\"",
        "set -e\ncat <\"$1\"",
        "set -e\n{ cat; } </dev/null",
        "set -e\n{ cat; } <<<a",
    ] {
        assert_eq!(warnings(script), [], "{script}");
    }
}

#[test]
fn test_1357_a_name_is_a_function_only_after_its_definition() {
    for script in [
        "date >out.$((i++))\ndate() { :; }",
        "if false; then date() { :; }; fi\ndate >out.$((i++))",
        "date() { :; }\nunset -f date\ndate >out.$((i++))",
        "date() { :; }\nunset -f \"$name\"\ndate >out.$((i++))",
    ] {
        assert!(
            refusal(script).contains("bash forgets the new value"),
            "{script}"
        );
    }
    for script in [
        "date() { :; }\ndate >out.$((i++))",
        "{ date() { :; }; }\ndate >out.$((i++))",
        "date() { :; }\nf() { date >out.$((i++)); }\nf",
    ] {
        assert!(
            purify_source(&format!("#!/bin/bash\n{script}\n")).is_ok(),
            "{script}"
        );
    }
}
