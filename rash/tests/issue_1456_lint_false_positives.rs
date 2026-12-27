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
fn test_1448_sc2297_redirect_and_pipe() {
    quiet(
        "SC2297",
        &[
            "#!/bin/sh\ncommand -v pv > /dev/null || { echo \"pv is not installed\" >&2; exit 1; }\n",
            "#!/bin/sh\nprintf x | cat > /dev/null 2>&1\n",
            "#!/bin/sh\na | b; c < f\n",
            "#!/bin/bash\na | diff - <(sort f)\n",
            "#!/bin/bash\na | while read -r l; do b < \"$l\"; done\n",
        ],
    );
    fires(
        "SC2297",
        &[
            "#!/bin/sh\ncat file | grep pattern < input",
            "#!/bin/bash\ncat file | grep pattern <<< text",
            "#!/bin/sh\na || b | sort < f",
        ],
    );
    // The same misreading of `||`, on the same line of the report.
    quiet(
        "BRS0018",
        &["#!/bin/sh\ncommand -v pv > /dev/null || { echo \"no pv\" >&2; exit 1; }\n"],
    );
    fires("BRS0018", &["#!/bin/sh\necho a > f | cat"]);
}

#[test]
fn test_1450_sc2295_is_about_patterns() {
    quiet(
        "SC2295",
        &[
            "#!/bin/sh\nlab=$1\nstarter=${LAB_STARTER:-$lab/starter}\necho \"$starter\"\n",
            "#!/bin/sh\necho \"${1#\"$HOME\"}\" \"${1%.sh}\" \"${#1}\"\n",
            "#!/bin/bash\necho \"${1/$HOME/x}\"\n",
        ],
    );
    fires(
        "SC2295",
        &[
            "#!/bin/sh\np=$1\necho \"${2#$p}\"",
            "#!/bin/sh\np=$1\nx=${p##${HOME}/}",
            "#!/bin/sh\np=$1\nx=${p%%$(date)}",
            "#!/bin/sh\np=$1\necho \"${p%\"$2\"$3}\"",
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
fn test_1458_sc2026_equals_signs() {
    quiet(
        "SC2026",
        &[
            "#!/bin/sh\nffprobe -of csv=p=0 \"$1\"\n",
            "#!/bin/sh\necho 'a'\"b\"'c' 'd'-'e' 'f' g 'h'\n",
        ],
    );
    fires(
        "SC2026",
        &[
            "#!/bin/sh\nalias l='ls -l 'foo' bar'",
            "#!/bin/sh\necho 'a 'b' c'",
        ],
    );
}

#[test]
fn test_1459_sc2320_assignment() {
    quiet(
        "SC2320",
        &[
            "#!/bin/sh\na=$1\necho \"$a\"\n",
            "#!/bin/sh\nPATH=$1:$2 cmd\n",
            "#!/bin/sh\nawk '{ x = $1 }' f\n",
        ],
    );
    fires(
        "SC2320",
        &["#!/bin/sh\ncmd --out=$1", "#!/bin/sh\n[ a = $1 ]"],
    );
    fires("SC2086", &["#!/bin/sh\ncmd $1"]);
}

#[test]
fn test_1460_perf002_needs_a_constant_substitution() {
    quiet(
        "PERF002",
        &[
            "#!/bin/sh\nfor n in 1 2 3; do\n  name=$(printf 'cell-%03d' \"$n\")\n  echo \"$name\"\ndone\n",
            "#!/bin/sh\nwhile read -r l; do\n  x=$(echo \"${l%x}\")\ndone < f\n",
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  x=$(echo \"$1\")\n  shift\ndone\n",
            "#!/bin/sh\nfor n in 1 2; do\n  m=$n\n  x=$(echo \"$m\")\ndone\n",
        ],
    );
    fires(
        "PERF002",
        &[
            "#!/bin/sh\nfor n in 1 2 3; do\n  today=$(date +%F); done",
            "#!/bin/sh\nd=$1\nfor n in 1 2; do\n  x=$(echo \"$d\" '$n'); done",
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
fn test_1466_sc2154_printf_v() {
    quiet(
        "SC2154",
        &[
            "#!/bin/bash\nprintf -v m '%02d' 5\necho \"$m\"\n",
            "#!/bin/bash\nprintf -vm '%02d' 5\necho \"$m\"\n",
            "#!/bin/bash\nprintf -v m[1] '%02d' 5\necho \"${m[1]}\"\n",
        ],
    );
    fires(
        "SC2154",
        &[
            "#!/bin/bash\nprintf '%s' -v m\necho \"$m\"",
            "#!/bin/bash\necho printf -v m x\necho \"$m\"",
        ],
    );
}

#[test]
fn test_1467_sc2153_default_value() {
    quiet(
        "SC2153",
        &[
            "#!/bin/sh\nout=${OUT:-.}\necho \"$out\"\n",
            "#!/bin/sh\nout=${OUT:?set OUT}\necho \"$out\"\n",
            "#!/bin/sh\nout=${OUT-.}\necho \"$out\"\n",
            "#!/bin/sh\n: \"${OUT:=.}\"\nout=$OUT\necho \"$out\"\n",
        ],
    );
    fires(
        "SC2153",
        &[
            "#!/bin/sh\nout=1\necho \"$OUT\"",
            "#!/bin/sh\nout=1\necho \"${OUT}\"",
            "#!/bin/sh\nout=1\necho \"${OUT%.x}\"",
        ],
    );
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
fn test_1469_sec020_exec_beside_the_script() {
    quiet(
        "SEC020",
        &[
            "#!/bin/bash\nA=$(cd \"$(dirname \"$0\")\" && pwd)\nexec \"$A/bin/tool\" --port \"$1\"\n",
            "#!/bin/bash\nA=\"$(cd \"$(dirname \"${BASH_SOURCE[0]}\")/..\" && pwd -P)\"\nexec \"${A}/bin/tool\" \"$@\"\n",
            "#!/bin/sh\nT=/usr/bin/env\nexec \"$T\" \"$@\"\n",
            "#!/bin/sh\n# A comment that is longer than the next lines.\nT=/bin/x; exec \"$T\"\n",
        ],
    );
    fires(
        "SEC020",
        &[
            "#!/bin/sh\nexec \"$1\"",
            "#!/bin/sh\nexec \"$@\"",
            "#!/bin/sh\nexec \"$TOOL\" x",
            // The value comes from itself, or something else can write it.
            "#!/bin/sh\nA=$A\nexec \"$A/x\"",
            "#!/bin/sh\nA=/opt\ndeclare \"$1\"\nexec \"$A/x\"",
            "#!/bin/sh\nA=/opt\ntrap 'A=$1' EXIT\nexec \"$A/x\"",
            "#!/bin/sh\nA=/opt\nexec \"$A/$1\"",
            "#!/bin/sh\nA=/opt\nA=$1\nexec \"$A/tool\"",
            "#!/bin/sh\nA=$(cat f)\nexec \"$A\"",
            "#!/bin/sh\nA=/opt\nread -r A\nexec \"$A\"",
            "#!/bin/sh\nA=$(cd \"$1\" && pwd)\nexec \"$A/tool\"",
            // Where the caller stands, not where the script is.
            "#!/bin/sh\nA=$(pwd)\nexec \"$A/tool\"",
            "#!/bin/sh\nA=$(realpath .)\nexec \"$A/tool\"",
            "#!/bin/sh\nA=$(cd .. && pwd)\nexec \"$A/tool\"",
            "#!/bin/sh\nA=/opt\n[ -n \"$1\" ] && A=$1\nexec \"$A/tool\"",
            "#!/bin/sh\nA=/opt; eval \"A=$1\"\nexec \"$A/tool\"",
        ],
    );
}

#[test]
fn test_1470_sec009_constant() {
    quiet(
        "SEC009",
        &[
            "#!/bin/bash\nn=5\nsqlite3 my.db \"select x from t where n < $n\"\n",
            "#!/bin/bash\n# A comment that is longer than the query, so that only its place in the file counts.\n# And one more line.\nn=5\nsqlite3 my.db \"select x from t where n < $n\"\n",
        ],
    );
    fires(
        "SEC009",
        &[
            "#!/bin/bash\nsqlite3 my.db \"select x from t where a = '$1'\"",
            "#!/bin/bash\nn=$1\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\ndeclare -n r=n; r=$1\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\ndeclare \"n=$1\"\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\nsqlite3 my.db \"select x from t limit $n offset $m\"",
            "#!/bin/bash\nn=5\nfor n in \"$@\"; do\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\nprintf -v n %s \"$1\"\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=${N:-5}\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\n((n=$1))\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\ngetopts a: n\nsqlite3 my.db \"select x from t limit $n\"",
            "#!/bin/bash\nn=5\nsqlite3 my.db \"select x from t limit $(cat f)\"",
        ],
    );
}

/// The use comes first; the constant comes too late.
#[test]
fn test_1469_a_later_constant_proves_nothing() {
    let source = "#!/bin/sh\nexec \"$A/x\"\nA=/opt\nls\n";
    assert_eq!(lines_with("SEC020", source), [2]);
    let source = "#!/bin/sh\nxxxx; exec \"$A\"; A=/opt; ls; ls\nls\n";
    assert_eq!(lines_with("SEC020", source), [2]);
    let source = "#!/bin/sh\nsqlite3 my.db \"select x from t limit $n\"\nn=5\nls\n";
    assert_eq!(lines_with("SEC009", source), [2]);
}

#[test]
fn test_1471_sec010_case_checked_argument() {
    quiet(
        "SEC010",
        &[
            "#!/bin/sh\nO=/srv/out\ncase $1 in 02 | 05) ;; *) exit 1 ;; esac\ncp \"$O/a-$1.png\" \"$O/b-$1.png\"\n",
            "#!/bin/sh\ncase \"$1\" in\n  dev|prod) ;;\n  *) echo bad >&2; exit 2 ;;\nesac\ncp \"/srv/$1\" /tmp/x\n",
            "#!/bin/sh\ncase $1 in 02) ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x; shift\n",
        ],
    );
    fires(
        "SEC010",
        &[
            "#!/bin/sh\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02 | 05) ;; *) echo bad ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 0*) ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; */*) ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; $2) ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; ..) ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; *) exit 1 ;; esac\ncp \"/srv/$2\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; *) exit 1 ;; esac\nshift\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; *) exit 1 ;; esac\nshift; cp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in 02) ;; *) exit 1 ;; esac\nwhile x; do cp \"/srv/$1\" /tmp/x; shift; done",
            "#!/bin/sh\ncase $1 in 02) shift ;; *) exit 1 ;; esac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\nf=$1\ncase $f in 02) f=$2 ;; *) exit 1 ;; esac\ncp \"/srv/$f\" /tmp/x",
            "#!/bin/sh\nif x; then\ncase $1 in\n02) ;;\n*) exit 1 ;;\nesac\nfi\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\n(\ncase $1 in\n02) ;;\n*) exit 1 ;;\nesac\n)\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in\n02) ;;\n*) x || exit 1 ;;\nesac\ncp \"/srv/$1\" /tmp/x",
            "#!/bin/sh\ncase $1 in\n02) ;;\n*) return 1 ;;\nesac\ncp \"/srv/$1\" /tmp/x",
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
    ("BRS0018", "ls\na > f | b\n", "2:1-10"),
    (
        "PERF002",
        "ls\nfor a in 1; do\n  b $(c) `d`\ndone\n",
        "3:5-7",
    ),
    ("SC2026", "ls\na 'b'c'd'\n", "2:6-7"),
    ("SC2295", "ls\na=${b#$c}${d%%\"$e\"$f}\n", "2:7-22 2:19-22"),
    ("SC2297", "ls\na | b < c\n", "2:1-10"),
    ("SC2320", "ls\na b=$1\n", "2:1-7"),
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
