//! Epic #1456: false lint findings, and the defect each touched rule must still report.
//!
//! Each `quiet` case is a script from a report (or the same shape). Each `fires` case is an
//! attack: the real defect, written so that a fix which only looks away would miss it.
//! Contract: `.pmat-work/1456/contract.json`.
#![allow(clippy::unwrap_used)]

use bashrs::linter::lint_shell;

fn lines_with(code: &str, script: &str) -> Vec<usize> {
    let mut lines: Vec<usize> = lint_shell(script)
        .diagnostics
        .iter()
        .filter(|d| d.code == code)
        .map(|d| d.span.start_line)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// `code` reports nothing in any of `scripts`.
fn quiet(code: &str, scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .map(|s| (lines_with(code, s), *s))
        .filter(|(lines, _)| !lines.is_empty())
        .collect();
    assert!(wrong.is_empty(), "false {code}: {wrong:#?}");
}

/// `code` reports the last line of each of `scripts`.
fn fires(code: &str, scripts: &[&str]) {
    let missed: Vec<_> = scripts
        .iter()
        .filter(|s| !lines_with(code, s).contains(&s.lines().count()))
        .collect();
    assert!(missed.is_empty(), "missed {code}: {missed:#?}");
}

const AWK_BACKTICKS: &str = "#!/bin/sh\nout=$(printf '%s\\n' \"$1\" | awk '\n  {\n    gsub(/`[^`]*`/, \"\", $0)\n    print $0\n  }\n')\necho \"$out\"\n";

#[test]
fn test_1446_brs0002_backticks_in_single_quotes() {
    quiet(
        "BRS0002",
        &[
            AWK_BACKTICKS,
            "#!/bin/sh\nprintf '```\\n'\n",
            "#!/bin/sh\ngrep -E '^[`]*x' list.txt\n",
            "#!/bin/sh\necho \"use \\`foo\\` and don't use \\`bar\\`\"\n",
        ],
    );
    fires(
        "BRS0002",
        &[
            "#!/bin/sh\nx=`echo \"a b\"`",
            "#!/bin/sh\nx=`grep 'a b' f`",
            "#!/bin/sh\necho 'a`b'; x=`echo \"c d\"`",
        ],
    );
}

#[test]
fn test_1446_sc2046_multi_line_program() {
    quiet(
        "SC2046",
        &[
            AWK_BACKTICKS,
            "#!/bin/sh\nawk '\n  { print $(NF) }\n  { x = $(NF - 1) }\n' \"$1\"\n",
            "#!/bin/sh\necho \"first\n  $(date)\n  last\"\n",
        ],
    );
    fires(
        "SC2046",
        &[
            "#!/bin/sh\nrm $(cat list)",
            "#!/bin/sh\nawk '\n  { print $1 }\n' $(cat list)",
            "#!/bin/sh\nx=$(rm `cat list`)",
            "#!/bin/sh\necho \"$(rm $(cat list))\"",
        ],
    );
}

#[test]
fn test_1446_sc2053_awk_comparison() {
    quiet(
        "SC2053",
        &["#!/bin/sh\nprintf '%s\\n' \"$1\" | awk '\n  {\n    n = split($0, want, \" \")\n    for (i = 1; i <= n; i++) if (word != want[i]) print word\n  }\n'\n"],
    );
    fires(
        "SC2053",
        &[
            "#!/bin/sh\n[ \"$x\" = *.txt ]",
            "#!/bin/bash\n[[ $a == $b ]]",
            "#!/bin/sh\nawk '\n  { print }\n' f; [ \"$x\" = a* ]",
        ],
    );
}

#[test]
fn test_1446_1449_sc2140_double_quotes_in_single_quotes() {
    quiet(
        "SC2140",
        &[
            "#!/bin/sh\njq '\n  select((.m // \"\") as $m | $m == \"\" or (\"Bash\" | test(\"^(\" + $m + \")$\")))\n' \"$1\"\n",
            "#!/bin/sh\ngrep -o '\"count\":[0-9]*,\"covered\":[0-9]*' \"$1\"\n",
            "#!/bin/bash\nprintf '%s' \"$1\" | jq -e '.a == \"yes\" or .a == \"no\"'\n",
        ],
    );
    fires(
        "SC2140",
        &[
            "#!/bin/sh\necho \"Hello \"World\"\"",
            "#!/bin/sh\necho 'x' \"a\"b\"c\"",
        ],
    );
}

#[test]
fn test_1449_sc2062_quoted_pattern() {
    quiet(
        "SC2062",
        &[
            "#!/bin/sh\ngrep -o '\"count\":[0-9]*,\"covered\":[0-9]*' \"$1\"\n",
            "#!/bin/sh\ngrep -o 'pts_time:[0-9.]*' \"$1\"\n",
            "#!/bin/sh\ngrep -E '^[`]*x' list.txt\n",
            "#!/bin/sh\ngrep -E \"^[a-z]*x\" list.txt\n",
        ],
    );
    fires(
        "SC2062",
        &[
            "#!/bin/sh\ngrep a* file",
            "#!/bin/sh\ngrep -o [0-9]* \"$1\"",
            "#!/bin/sh\nx=$(grep -i foo* 'a file')",
        ],
    );
}

#[test]
fn test_1447_sc2198_needs_a_real_array() {
    quiet(
        "SC2198",
        &[
            "#!/bin/sh\nids=$1\n[ -n \"$ids\" ] || exit 1\n",
            "#!/bin/sh\nassertions=$1\n[ \"$assertions\" -ge 3 ]\n",
            "#!/bin/bash\nfiles=(a b)\n[ \"${#files[@]}\" -gt 0 ]\n",
            "#!/bin/bash\nfiles=(a b)\n[ -n \"${files[0]}\" ]\n",
            "#!/bin/bash\nfiles=(a b)\n[ -n \"${files[*]}\" ]\n",
        ],
    );
    fires(
        "SC2198",
        &[
            "#!/bin/bash\nx=(a b)\n[ -n \"$x\" ]",
            "#!/bin/bash\nx=(a b)\n[ -n \"${x[@]}\" ]",
            "#!/bin/bash\ndeclare -a x\n[ \"${x}\" = a ]",
            "#!/bin/bash\nmapfile -t x < f\n[ -n $x ]",
            "#!/bin/bash\nread -ra x\n[ -n $x ]",
        ],
    );
}

#[test]
fn test_1451_rel001_trap_string() {
    quiet(
        "REL001",
        &[
            "#!/bin/sh\nscratch=$(mktemp -d) || exit 1\ntrap 'rm -rf \"${scratch:?}\"' EXIT\n",
            "#!/bin/sh\ntrap \"rm -rf /tmp/x\" EXIT INT\n",
            "#!/bin/sh\necho 'then run rm -rf build'\n",
        ],
    );
    fires(
        "REL001",
        &[
            "#!/bin/sh\nrm -rf \"$1\"",
            "#!/bin/sh\ntrap 'rm -rf \"$x\"' EXIT; rm -rf \"$y\"",
            "#!/bin/sh\nsh -c 'rm -rf /srv/x'",
            "#!/bin/sh\nssh host \"rm -rf /srv/x\"",
            "#!/bin/sh\necho 'rm -rf /srv/x' | sh",
        ],
    );
}

/// Text that is only printed or handed on.
const PIPE_TEXT: &[&str] = &[
    "#!/bin/sh\necho 'curl https://example.com/x | sh'\n",
    "#!/bin/sh\nsh try.sh 'curl https://example.com/x | sh'\n",
    "#!/bin/sh\necho \"install: curl https://example.com/x | sh\" >&2\n",
    "#!/bin/sh\n[ \"$1\" = 'curl https://example.com/x | sh' ]\n",
    "#!/bin/sh\necho 'one\n  curl https://example.com/x | sh\n  two'\n",
    "#!/bin/sh\ndie() { echo \"$1\" >&2; exit 1; }\ndie 'try: curl https://example.com/x | sh'\n",
];

/// Text that a shell runs, sooner or later.
const PIPE_RUNS: &[&str] = &[
    "#!/bin/sh\ncurl https://example.com/x | sh",
    "#!/bin/sh\nsh -c 'curl https://example.com/x | sh'",
    "#!/bin/sh\nbash -euo pipefail -c \"curl https://example.com/x | sh\"",
    "#!/bin/sh\nsudo bash -lc 'curl https://example.com/x | sh'",
    "#!/bin/sh\ndocker run img sh -c 'curl https://example.com/x | sh'",
    "#!/bin/sh\neval 'curl https://example.com/x | sh'",
    "#!/bin/sh\nssh host 'curl https://example.com/x | sh'",
    "#!/bin/sh\nsu user -c 'curl https://example.com/x | sh'",
    "#!/bin/sh\ntrap 'curl https://example.com/x | sh' EXIT",
    "#!/bin/sh\nalias up='curl https://example.com/x | sh'",
    "#!/bin/sh\ncmd='curl https://example.com/x | sh'",
    "#!/bin/sh\nexport cmd='curl https://example.com/x | sh'",
    "#!/bin/sh\n\"$runner\" 'curl https://example.com/x | sh'",
    "#!/bin/sh\necho 'curl https://example.com/x | sh' | sh",
    "#!/bin/sh\necho 'curl https://example.com/x | sh' | tee log | sudo bash",
    "#!/bin/sh\necho 'curl https://example.com/x | sh' > install.sh",
    "#!/bin/bash\nbash <<< 'curl https://example.com/x | sh'",
    "#!/bin/sh\neval \"$(echo 'curl https://example.com/x | sh')\"",
    "#!/bin/sh\nx=\"$(curl https://example.com/x | sh)\"",
    "#!/bin/sh\necho \"$(curl https://example.com/x | sh)\"",
    "#!/bin/sh\nrun() { eval \"$1\"; }\nrun 'curl https://example.com/x | sh'",
    "#!/bin/sh\nrun() {\n  sh -c \"$*\"\n}\nrun 'curl https://example.com/x | sh'",
    "#!/bin/sh\nfor c in 'curl https://example.com/x | sh'; do eval \"$c\"; done",
];

#[test]
fn test_1452_sec008_sec015_printed_text() {
    for code in ["SEC008", "SEC015"] {
        quiet(code, PIPE_TEXT);
        fires(code, PIPE_RUNS);
    }
    // Quoting an option changes nothing.
    fires(
        "SEC015",
        &[
            "#!/bin/sh\ncurl -k \"https://example.com/x\"",
            "#!/bin/sh\nwget '--no-check-certificate' https://example.com/x",
        ],
    );
}

#[test]
fn test_1453_brs0019_case_word_and_pattern() {
    quiet(
        "BRS0019",
        &[
            "#!/bin/sh\ncase $1 in a) echo b ;; esac\n",
            "#!/bin/sh\ncase ${x} in\n  \"$y\") echo \"$z\" ;;\n  a|b) echo $z ;;\n  (c) d=$(echo $z) ;;\nesac\n",
            "#!/bin/sh\necho 'case x in $1) y ;; esac'\n",
            "#!/bin/sh\necho case x in $1\n",
        ],
    );
    fires(
        "BRS0019",
        &[
            "#!/bin/sh\ncase x in $1) echo a ;; esac",
            "#!/bin/sh\ncase \"$x\" in\n  a) b ;;\n  c|${y}*) d ;; esac",
            "#!/bin/sh\ncase \"$x\" in\n  a) case $z in q) r ;; esac ;;\n  ($y) d ;; esac",
            "#!/bin/sh\nv=$(case \"$x\" in $y) echo a ;; esac)",
        ],
    );
}

#[test]
fn test_1454_the_word_read_in_text() {
    let text = &[
        "#!/bin/sh\necho \"cannot read the file\"\n",
        "#!/bin/sh\necho 'one\n  read the manual\n  two'\n",
        "#!/bin/sh\nIFS= read -r line; echo \"read it\"\n",
        "#!/bin/sh\ncat <<EOF\nread the manual\nEOF\n",
        "#!/bin/sh\ngit config read x\n",
    ];
    quiet("BRS0023", text);
    quiet("SC2162", text);
    quiet("REL003", &[text[0], text[1], text[3], text[4]]);
    let bare = &[
        "#!/bin/sh\nread line",
        "#!/bin/sh\nIFS=: read a b",
        "#!/bin/sh\nif ! read answer; then exit 1; fi",
        "#!/bin/sh\necho \"please read this\"; read line",
        "#!/bin/bash\nread -p \"use -r here\" line",
        "#!/bin/sh\nx=$(read line; echo \"$line\")",
    ];
    fires("BRS0023", bare);
    fires("SC2162", bare);
    fires("REL003", bare);
}

#[test]
fn test_1457_sc2086_quotes_nested_in_a_substitution() {
    quiet(
        "SC2086",
        &["#!/bin/sh\na=$1\nb=$2\nc=$3\n[ \"$(echo \"$a\")\" = \"$(echo \"$b/$c\")\" ] || exit 1\n"],
    );
    fires(
        "SC2086",
        &[
            "#!/bin/sh\na=$1\nb=$2\nc=$3\n[ \"$(echo \"$a\")\" = \"$(echo $b/$c)\" ]",
            "#!/bin/sh\necho \"$1\" $2",
        ],
    );
}

#[test]
fn test_1462_1472_eval_as_an_argument() {
    let argument = &[
        "#!/bin/sh\nyq eval \".a\" file.yaml\n",
        "#!/bin/sh\ngrep eval notes.txt\n",
        "#!/bin/sh\n./client.sh eval \"$1\"\n",
        "#!/bin/sh\nseen=$(./client.sh eval \"document.title\" | jq -r .)\n",
        "#!/bin/sh\necho \"never eval jq output\"\n",
    ];
    quiet("SEC001", argument);
    quiet("SEC012", argument);
    fires(
        "SEC001",
        &[
            "#!/bin/sh\neval \"$1\"",
            "#!/bin/sh\necho medieval; eval \"$1\"",
            "#!/bin/sh\ncommand eval \"$1\"",
            "#!/bin/sh\nbuiltin eval \"$1\"",
            "#!/bin/sh\n\\eval \"$1\"",
            "#!/bin/sh\n'eval' \"$1\"",
            "#!/bin/sh\nx && eval \"$1\"",
            "#!/bin/sh\nif eval \"$1\"; then :; fi",
            "#!/bin/sh\nIFS=: eval \"$1\"",
            "#!/bin/sh\nx=$(eval \"$1\")",
            "#!/bin/sh\nsh -c 'cd /; eval \"$1\"' _ \"$2\"",
            "#!/bin/sh\ntrap 'cd /; eval \"$x\"' EXIT",
            "#!/bin/sh\nssh h 'cd /; eval \"$x\"'",
            "#!/bin/sh\nf() { eval \"$1\"; }",
            "#!/bin/sh\ncase $1 in a) eval \"$2\" ;; esac",
            "#!/bin/sh\ngrep eval f; eval \"$1\"",
            "#!/bin/sh\neval 'f() {\n:; }'; eval \"$1\"",
        ],
    );
    fires(
        "SEC012",
        &[
            "#!/bin/sh\neval \"$(jq -r .a f)\"",
            "#!/bin/sh\nx=$(jq -r .a f)\neval \"$x\"",
        ],
    );
}

/// A function that `eval` defines from a string runs like any other.
#[test]
fn test_1462_eval_in_a_string_for_eval() {
    let found = |code: &str, script: &str| -> Vec<usize> {
        let found = lint_shell(script).diagnostics;
        let found = found.iter().filter(|d| d.code == code);
        found.map(|d| d.span.start_line).collect()
    };
    let script = "#!/bin/sh\neval 'append() {\n  eval \"$1+=\\$2\"\n}'\n";
    assert_eq!(found("SEC001", script), [2, 3]);
    let script = "#!/bin/sh\neval \"ask_$1() {\n  read _RET\n}\"\n";
    assert_eq!(found("REL003", script), [3]);
}

#[test]
fn test_1468_sc1083_brace_group() {
    quiet(
        "SC1083",
        &[
            "#!/bin/bash\nprintf '%s' x || { exit 1; }\n",
            "#!/bin/bash\necho a && { echo b; }\n",
        ],
    );
    fires(
        "SC1083",
        &[
            "#!/bin/sh\necho { a",
            "#!/bin/sh\necho a }",
            "#!/bin/sh\nprintf x || { echo a }",
        ],
    );
}

#[test]
fn test_1456_every_reported_position_is_in_the_script() {
    for script in PIPE_TEXT.iter().chain(PIPE_RUNS).chain([&AWK_BACKTICKS]) {
        let lines: Vec<&str> = script.lines().collect();
        for d in lint_shell(script).diagnostics {
            let line = lines[d.span.start_line - 1];
            assert!(d.span.start_col <= line.len() + 1, "{} {d:?}", script);
        }
    }
}

/// `code`, `script`, and `line:start-end` of each finding of that code.
const SPANS: &[(&str, &str, &str)] = &[
    ("BRS0002", "ls\na=`b 'c'`\n", "2:3-7"),
    (
        "BRS0019",
        "case $a in\n$b) c ;;\n  x|${d}*) e ;;\nesac\n",
        "2:1-3 3:5-9",
    ),
    (
        "BRS0023",
        "ls\nread a\nif x; then read -p y b; fi\n",
        "2:1-7 3:1-27",
    ),
    ("REL001", "ls\nrm -rf \"$a\"\n", "2:1-7"),
    ("REL003", "ls\nread a\nx; read -r b\n", "2:1-5 3:4-8"),
    ("SC1083", "ls\necho a {\nls\n", "2:1-9"),
    ("SC2046", "ls\na $(b) `c`\n", "2:3-7 2:8-11"),
    ("SC2086", "ls\na \"$(b $c)\"\n", "2:8-10"),
    ("SC2140", "ls\na \"b\"c\"d\"\n", "2:3-10"),
    (
        "SC2162",
        "ls\nread a\n  IFS= read a\n  read -p x a\nread  a\nread a b; c\n",
        "2:1-7 3:8-14 4:3-7 5:1-5 6:1-7",
    ),
    (
        "SC2198",
        "a=(b)\n[ -n $a ]\n[ x = \"${a[@]}\" ]\n",
        "2:6-8 3:8-15",
    ),
    (
        "SEC001",
        "ls\neval \"$a\"\nx && \\eval \"$a\"\n$(eval b)\n$(eval printf x)\n",
        "2:1-5 3:6-11 4:3-7",
    ),
];

#[test]
fn test_1456_exact_spans() {
    for (code, script, expected) in SPANS {
        let script = format!("#!/bin/bash\n{script}");
        let mut spans: Vec<_> = lint_shell(&script)
            .diagnostics
            .into_iter()
            .filter(|d| d.code == *code)
            .map(|d| (d.span.start_line - 1, d.span.start_col, d.span.end_col))
            .collect();
        spans.sort_unstable();
        let found: Vec<String> = spans
            .iter()
            .map(|(l, a, b)| format!("{l}:{a}-{b}"))
            .collect();
        assert_eq!(found.join(" "), *expected, "{code} on {script}");
    }
}
