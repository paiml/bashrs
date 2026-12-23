//! F-PURIFY-027: values that a redirect sets.

use super::option_tests::run;
use super::purify_source;

/// What makes the redirect; `R` is the place of it
const COMMANDS: [&str; 15] = [
    "cat R",
    "env true R",
    "no-such-program R 2>/dev/null",
    "\"$program\" R",
    "command cat R",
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
        "#!/bin/bash\nprogram=cat\nn=1\nf() {{ cat; }}\n: >in.8\n: >in1\n{line}\n{body}\
         echo \"after $v $n\"\n"
    )
}

#[test]
fn falsify_PURIFY_027_a_value_set_in_a_redirect_is_the_same_or_named() {
    let mut scripts = Vec::new();
    for command in COMMANDS {
        for redirect in REDIRECTS {
            for value in VALUES {
                scripts.extend(PLACES.map(|place| script(command, redirect, value, place)));
            }
        }
    }
    let parent = tempfile::tempdir().unwrap();
    let check = |(i, part): (usize, &[String])| -> (usize, usize, Vec<String>) {
        let (mut same, mut named, mut silent) = (0, 0, Vec::new());
        let dir = parent.path().join(i.to_string());
        for script in part {
            let Ok(purified) = purify_source(script) else {
                named += 1;
                continue;
            };
            if !purified.warnings.is_empty() {
                named += 1;
                continue;
            }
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
        let parts = scripts.chunks(scripts.len().div_ceil(8)).enumerate();
        let check = &check;
        let threads: Vec<_> = parts.map(|part| scope.spawn(move || check(part))).collect();
        for thread in threads {
            let found = thread.join().unwrap();
            same += found.0;
            named += found.1;
            silent.extend(found.2);
        }
    });
    let count = silent.len();
    silent.truncate(40);
    assert!(
        silent.is_empty(),
        "{count} differ, {same} are the same:\n{}",
        silent.join("\n")
    );
    assert!(
        same > named,
        "{same} are the same, {named} are refused or have a warning"
    );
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
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n"));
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
    ] {
        assert_eq!(warnings(script), [], "{script}");
    }
}
