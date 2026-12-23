#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(non_snake_case)]
//! Provable Contract Tests: purification-pipeline-v1.yaml
//!
//! Each test attempts to FALSIFY a purification invariant.
//! The bash purifier transforms non-deterministic bash into safe,
//! idempotent POSIX sh. A single counterexample breaks the contract.
//!
//! Reference: GH-183 (KZ-11: Missing provable contracts)

use bashrs::repl::purifier::{purify_and_lint, purify_bash};

// ============================================================================
// F-PURIFY-001 / F-PURIFY-002: Determinism
// ============================================================================

/// F-PURIFY-001: $RANDOM must be replaced with deterministic value
#[test]
fn falsify_PURIFY_001_random_removed() {
    let output = purify_bash("x=$RANDOM").unwrap();
    assert!(
        !output.contains("$RANDOM"),
        "F-PURIFY-001: purified output must NOT contain $RANDOM, got:\n{}",
        output
    );
}

/// F-PURIFY-001 variant: multiple $RANDOM occurrences
#[test]
fn falsify_PURIFY_001_random_multiple() {
    let output = purify_bash("a=$RANDOM\nb=$RANDOM").unwrap();
    assert!(
        !output.contains("$RANDOM"),
        "F-PURIFY-001: all $RANDOM occurrences must be purified"
    );
}

/// F-PURIFY-002: Purification determinism — same input, same output
#[test]
fn falsify_PURIFY_002_determinism() {
    let input = "mkdir /tmp/foo\nrm /tmp/bar\necho $x";
    let r1 = purify_bash(input).unwrap();
    let r2 = purify_bash(input).unwrap();
    assert_eq!(
        r1, r2,
        "F-PURIFY-002: purify(input) must equal purify(input)"
    );
}

/// F-PURIFY-002 variant: complex input
#[test]
fn falsify_PURIFY_002_determinism_complex() {
    let input = "#!/bin/bash\nx=$RANDOM\nmkdir /tmp/a\nrm /tmp/b\necho $var";
    let r1 = purify_bash(input).unwrap();
    let r2 = purify_bash(input).unwrap();
    assert_eq!(
        r1, r2,
        "F-PURIFY-002: complex purification must be deterministic"
    );
}

// ============================================================================
// F-PURIFY-003 / F-PURIFY-004: Idempotency enforcement
// ============================================================================

/// F-PURIFY-003: mkdir → mkdir -p
#[test]
fn falsify_PURIFY_003_mkdir_p() {
    let output = purify_bash("mkdir /tmp/testdir").unwrap();
    assert!(
        output.contains("mkdir -p"),
        "F-PURIFY-003: mkdir must become 'mkdir -p', got:\n{}",
        output
    );
}

/// F-PURIFY-003 variant: mkdir with existing flags preserved
#[test]
fn falsify_PURIFY_003_mkdir_p_preserves_path() {
    let output = purify_bash("mkdir /opt/myapp/data").unwrap();
    assert!(
        output.contains("mkdir -p") && output.contains("/opt/myapp/data"),
        "F-PURIFY-003: mkdir -p must preserve the original path"
    );
}

/// F-PURIFY-004: rm → rm -f
#[test]
fn falsify_PURIFY_004_rm_f() {
    let output = purify_bash("rm /tmp/old").unwrap();
    assert!(
        output.contains("rm -f"),
        "F-PURIFY-004: rm must become 'rm -f', got:\n{}",
        output
    );
}

// ============================================================================
// F-PURIFY-005: POSIX compliance
// ============================================================================

/// F-PURIFY-005: purify replaces #!/bin/bash → #!/bin/sh, in process.
///
/// This runs `purify_source`, which the `bashrs purify` command writes. The
/// process-level test of the command is `falsify_PURIFY_005_posix_shebang_cli` in
/// `purification_cli_contract_tests.rs`; it needs the built binary, so it cannot be
/// part of the library test target.
#[test]
fn falsify_PURIFY_005_posix_shebang_generated() {
    let out = purify_like_the_cli("#!/bin/bash\necho hello\n").unwrap();

    assert!(
        out.starts_with("#!/bin/sh\n"),
        "F-PURIFY-005: purified output must start with #!/bin/sh, got:\n{out}"
    );
    assert!(
        !out.contains("#!/bin/bash"),
        "F-PURIFY-005: purified output must not keep #!/bin/bash, got:\n{out}"
    );
}

// ============================================================================
// F-PURIFY-006: Variable safety
// ============================================================================

/// F-PURIFY-006: unquoted $var → "$var"
#[test]
fn falsify_PURIFY_006_variable_quoting() {
    let output = purify_bash("echo $unquoted_var").unwrap();
    assert!(
        output.contains("\"$unquoted_var\""),
        "F-PURIFY-006: unquoted variable must be double-quoted, got:\n{}",
        output
    );
}

// ============================================================================
// F-PURIFY-007 / F-PURIFY-008: Purify-then-lint cleanliness
// ============================================================================

/// F-PURIFY-007: purified non-deterministic input has zero DET violations
#[test]
fn falsify_PURIFY_007_no_det_violations_after_purify() {
    let result = purify_and_lint("#!/bin/bash\nx=$RANDOM").unwrap();
    let det_violations: Vec<_> = result
        .lint_result
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("DET"))
        .collect();
    assert!(
        det_violations.is_empty(),
        "F-PURIFY-007: purified output must have zero DET violations, found: {:?}",
        det_violations.iter().map(|d| &d.code).collect::<Vec<_>>()
    );
}

/// F-PURIFY-008: purified non-idempotent input has zero IDEM violations
#[test]
fn falsify_PURIFY_008_no_idem_violations_after_purify() {
    let result = purify_and_lint("mkdir /tmp/dir").unwrap();
    let idem_violations: Vec<_> = result
        .lint_result
        .diagnostics
        .iter()
        .filter(|d| d.code.starts_with("IDEM"))
        .collect();
    assert!(
        idem_violations.is_empty(),
        "F-PURIFY-008: purified output must have zero IDEM violations, found: {:?}",
        idem_violations.iter().map(|d| &d.code).collect::<Vec<_>>()
    );
}

// ============================================================================
// F-PURIFY-009 / F-PURIFY-010: Behavioral equivalence
// ============================================================================

/// F-PURIFY-009: purify(purify(x)) == purify(x) — idempotent purification
#[test]
fn falsify_PURIFY_009_purification_idempotent() {
    let input = "#!/bin/sh\necho \"hello\"";
    let once = purify_bash(input).unwrap();
    let twice = purify_bash(&once).unwrap();
    assert_eq!(
        once, twice,
        "F-PURIFY-009: purify(purify(input)) must equal purify(input)"
    );
}

/// F-PURIFY-009 variant: complex input idempotent
#[test]
fn falsify_PURIFY_009_purification_idempotent_complex() {
    let input = "#!/bin/bash\nx=$RANDOM\nmkdir /tmp/a\necho $var";
    let once = purify_bash(input).unwrap();
    let twice = purify_bash(&once).unwrap();
    assert_eq!(
        once, twice,
        "F-PURIFY-009: complex purification must be idempotent"
    );
}

/// F-PURIFY-010: echo with literal args preserved
#[test]
fn falsify_PURIFY_010_echo_literal_preserved() {
    let output = purify_bash("echo hello world").unwrap();
    assert!(
        output.contains("echo") && output.contains("hello") && output.contains("world"),
        "F-PURIFY-010: echo literal args must be preserved, got:\n{}",
        output
    );
}

/// F-PURIFY-011: purified output passes `shellcheck -s sh`.
#[test]
fn falsify_PURIFY_011_purified_output_passes_shellcheck_sh() {
    let inputs = [
        "x=$RANDOM\necho $x",
        "mkdir /tmp/foo\nrm /tmp/bar\nln -s /a /b",
        "for f in *.txt; do echo $f; done",
        "if [ -f /etc/hosts ]; then echo yes; fi",
        "[[ $1 == a* || -n $2 ]] && echo match",
        "if [[ $1 = \"$2\" && ! -d $3 ]]; then echo same; fi",
        "if (( $# > 1 )); then echo many; fi",
        "n=3\nfor ((i=0; i<n; i++)); do echo $i; done",
        "x=1\nx+=2\n((x++))\necho \"$x\"",
        "echo -e \"a\\tb\"\necho {a,b}.txt {1..3}",
        "source /dev/null\necho $'a\\tb'",
        "cat <<< \"$HOME\"",
        "ls -l &> out.txt",
        "f() { local name=$1; echo \"$name\"; }\nf x",
        "until [[ -e /etc/hosts ]]; do sleep 1; done",
        "v=`date +%Y`\necho \"$v\"",
        "echo \"$@\" | tee log.txt |& cat",
    ];
    for input in inputs {
        let output = purify_like_the_cli(&format!("#!/bin/bash\n{input}\n")).unwrap();
        let out = assert_cmd::Command::new("shellcheck")
            .args(["-s", "sh", "-"])
            .write_stdin(output.clone())
            .output()
            .expect("shellcheck must be installed to check the contract");
        assert!(
            out.status.success(),
            "F-PURIFY-011: shellcheck rejected\n{output}\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    // Control: shellcheck rejects a bash feature, so the passes above mean something
    let raw = assert_cmd::Command::new("shellcheck")
        .args(["-s", "sh", "-"])
        .write_stdin("#!/bin/sh\nif [[ -e /etc/hosts ]]; then echo yes; fi\n")
        .output()
        .expect("shellcheck must be installed to check the contract");
    assert!(!raw.status.success(), "control: [[ must fail under -s sh");
}

// ============================================================================
// F-PURIFY-012 / F-PURIFY-013: test expressions keep their meaning (#1356)
// ============================================================================

/// Tests that purify must translate. `$F` is a file, `$E` an empty older file,
/// `$D` a directory, `$K` a symlink to `$F`, and `$W` is `x.txt`.
const TRANSLATED_TESTS: &[&str] = &[
    // bash joins `"$@"` into one text here, and `[` does not
    r#"[[ -n "$@" ]]"#,
    r#"[[ -z "${@:-}" ]]"#,
    r#"[[ "a b c" == "$@" ]]"#,
    r#"[[ "a b c" == $@ ]]"#,
    r#"[[ a -lt 1 ]]"#,
    r#"[[ a -gt 1 ]]"#,
    r#"[[ $? -eq 0 && -n "$W" ]]"#,
    r#"[ "$?$(false)" = 0 ]"#,
    r#"[ "$(echo $?)" -eq 0 ]"#,
    r#"[[ -n a && "$(true; echo $?)" -eq 0 ]]"#,
    r#"[[ -n a && "$( (false) || echo $?)" -eq 1 ]]"#,
    r#"[ "$( (false) || echo $?)" -eq 1 ]"#,
    // stays one command, so one `$?`
    r#"[ -n a -a "$?" -ne 0 ]"#,
    r#"[[ -n a && "`(exit 3) || echo $?`" -eq 3 ]]"#,
    r#"[ "$(false || echo $?)" = 1 ]"#,
    r#"[ "`false || echo $?`" -eq 1 ]"#,
    r#"[[ -n a && a != '$?' ]]"#,
    // A `\` at the end of a line joins the lines, but not in single quotes
    "[ \"$W\" = \"x.\\\ntxt\" ]",
    "[[ $W == \"x.\\\ntxt\" ]]",
    "[ -d /\\\nusr/\\\nbin ]",
    "[ \"$W\" = x.\\\nt\\\nxt ]",
    "[[ $W == x\\\n.txt && 1\\\n0 -eq 10 ]]",
    "[[ $W != 'x.\\\ntxt' ]]",
    "[ \"$(printf 'a\\\nb' | wc -l)\" -eq 1 ]",
    "[ \"$(echo ')' 'a\\\nb' | wc -l)\" -eq 2 ]",
    "[ \"$(case a in a) echo 'a\\\nb';; esac)\" != ab ]",
    r#"[[ -n '$(false)' && '$(false)$?' != "$W" ]]"#,
    // A backquoted command in double quotes runs, and one in single quotes is text
    r#"[ "`printf x`" = x ]"#,
    r#"[[ "`printf a`" == a ]]"#,
    r#"[ "v`printf a`" = va ]"#,
    r#"[ -z "`true`" ]"#,
    r#"[ -d "`pwd`" ]"#,
    r#"[ "`echo 3`" -ge 3 ]"#,
    r#"[ -z '`true`' ]"#,
    r#"[ '`printf x`' = x ]"#,
    r#"[[ '`printf x`' == "\`printf x\`" ]]"#,
    r#"[ -e "$F" ]"#,
    r#"[ -f "$D" ]"#,
    r#"[ -f "$F" ]"#,
    r#"[ -s "$E" ]"#,
    r#"[ -L "$F" ]"#,
    r#"[ -h "$K" ]"#,
    r#"[ -p "$F" ]"#,
    r#"[ -b "$F" ]"#,
    r#"[ -c "$F" ]"#,
    r#"[ -g "$F" ]"#,
    r#"[ -u "$F" ]"#,
    r#"[ -S "$F" ]"#,
    r#"[ -t 0 ]"#,
    r#"[ -r "$F" ]"#,
    r#"[ -w "$F" ]"#,
    r#"[ -x "$F" ]"#,
    r#"[ -d "$D" ]"#,
    r#"[ ! -f "$D" ]"#,
    r#"[ ! -d "$D" ]"#,
    r#"[ "$W" ]"#,
    r#"[ ! "$W" ]"#,
    r#"[ -f "$F" -a -d "$D" ]"#,
    r#"[ -f "$D" -o -d "$D" ]"#,
    r#"[ -d "$D" -o -d "$D" -a -f "$D" ]"#,
    r#"[ -d "$D" ] && grep -q hi "$F""#,
    r#"grep -q nope "$F" || [ -d "$D" ]"#,
    r#"[ -f "$D" ] && [ -d "$D" ] || [ -d "$D" ]"#,
    r#"[ -d "$D" ] || [ -d "$D" ] && [ -f "$D" ]"#,
    r#"[[ -v HOME ]]"#,
    r#"[[ -v NOT_SET_1356 ]]"#,
    r#"[[ -f "$D" ]]"#,
    r#"[[ -L "$K" ]]"#,
    r#"[[ ! -s "$E" ]]"#,
    r#"[[ abc == a* ]]"#,
    r#"[[ abc != a* ]]"#,
    r#"[[ ! abc == a* ]]"#,
    r#"[[ "$W" == *.txt ]]"#,
    r#"[[ abc == "a*" ]]"#,
    r#"[[ abc == "@(abc|b)" ]]"#,
    r#"[[ "@(a)" == "@(a)" ]]"#,
    r#"[[ abc == "a?" ]]"#,
    r#"[[ abc == a?c ]]"#,
    r#"[[ abc == [a-c]* ]]"#,
    r#"[[ "$W" = x.txt ]]"#,
    r#"[[ "" = "" ]]"#,
    r#"[[ $W ]]"#,
    r#"[[ -z "$W" ]]"#,
    r#"[[ $((1+1)) -eq 2 ]]"#,
    r#"[[ 3 -gt 2 && 10 -gt 9 ]]"#,
    r#"[[ -f "$F" && -d "$D" ]]"#,
    r#"[[ -f "$D" || -d "$D" ]]"#,
    r#"[[ -d "$D" || -d "$D" && -f "$D" ]]"#,
    r#"[[ ( -d "$D" || -d "$D" ) && -f "$D" ]]"#,
    r#"[[ ! ( -f "$D" ) ]]"#,
    r#"[[ -z x && ! ! ( -n a || -n b ) ]]"#,
    r#"[[ -n x || ! ! ( -z a && -z b ) ]]"#,
    r#"[[ -n x || ! ( ! ( -z a && -z b ) ) ]]"#,
    r#"[[ ! ( -n x || ! ! ( -z a && -z b ) ) ]]"#,
    r#"[[ ! ( -f "$D" && -d "$D" ) ]]"#,
    r#"[[ -n "$W" && ( -f "$D" || -d "$D" ) ]]"#,
    r#"[[ "-f" == x ]]"#,
    r#"[[ "-z" == "-z" ]]"#,
    r#"[[ -n "-f" && ! "-a b" == "" ]]"#,
    r#"[ "-n" = "-n" ]"#,
    r#"[ ! "<" = "-1" ]"#,
    r#"[[ ! "<" == "-1" ]]"#,
    r#"[[ "--$W" == "--x.txt" ]]"#,
    r#"[ "-I$W" = "-Ix.txt" ]"#,
    r#"[ ! "-f" = x ]"#,
    r#"[ -n "$W" -a "-z" != "" ]"#,
    r#"[ "{a,b}" = x ]"#,
    r#"[[ -5 -eq -5 ]]"#,
    r#"[[ ! -5 -gt 3 && ( -5 == -5 ) ]]"#,
    r#"[[ -q == x || -5 -lt "$#" ]]"#,
    r#"[ -5 -eq -5 ]"#,
    r#"[ ! -5 -gt 3 -a -5 = -5 ]"#,
    r#"[ -f *.txt ]"#,
    r#"[ ! -f *.txt ]"#,
    r#"[ -e *.txt ]"#,
    r#"[ -r x.tx? ]"#,
    r#"[ -w *.txt ]"#,
    r#"[ -x *.txt ]"#,
    r#"[ -s [x].txt ]"#,
    r#"[ -d *.txt ]"#,
    r#"[ -f *.txt -a ! -f "*.txt" ]"#,
    r#"[ ! "" -a "" ]"#,
    r#"[ ! "$W" -o "$W" ]"#,
    r#"[ ! "$W" -a "" ]"#,
    r#"[ ! -n "$W" -o "$W" ]"#,
    r#"[ ! "" -a "" -a "" ]"#,
    r#"[[ ! "" && "" ]]"#,
    r#"[ '$(echo x)' = x ]"#,
    r#"[ '$HOME' = "$HOME" ]"#,
    r#"[ '$`echo x`' = '$x' ]"#,
    r#"[ '\$W' = '$W' ]"#,
    r#"[ '$"' = '$"' ]"#,
    r#"[[ '$(echo x)' == x ]]"#,
    r#"[[ '$W' != "$W" ]]"#,
    r#"[ 'c\' = c ]"#,
    r#"[ 'a b\' = 'a b\' ]"#,
    r#"[[ 'c\' == 'c\' ]]"#,
    r#"[[ -n $(echo "a b") ]]"#,
    r#"[[ $(echo) == "" ]]"#,
    r#"[[ -z $(echo) ]]"#,
    r#"[[ $(echo '*') == '*' ]]"#,
    r#"[[ -n $(cat "$F" "$F") ]]"#,
    r#"[[ -d $(echo "$D") ]]"#,
    r#"[[ $(echo "a b") == "$(echo "a b")" ]]"#,
    r#"[ "$(printf %s "a b")" = "a b" ]"#,
    r#"[ "${W##*.}" = txt ]"#,
    r#"[[ ${W##*.} == txt ]]"#,
    r#"[[ ${W%.*} == x ]]"#,
    r#"[[ ${W#"x."} == txt ]]"#,
];

/// Bare words that a test keeps as they are, but `[` would expand or read as an operator.
const BARE_WORD_TESTS: &[&str] = &[
    r#"[ "$W" = == ]"#,
    r#"[ "==" = == ]"#,
    r#"[ ! == = "==" ]"#,
    r#"[[ "==" == == ]]"#,
    r#"[[ "a b c d" == "$@"* ]]"#,
    r#"[[ -n "x${N:-"$@"}" ]]"#,
    r#"[[ -n * ]]"#,
    r#"[[ ! * || -f * ]]"#,
    r#"[[ * == "*" && ?[a-z]* != x ]]"#,
    r#"[[ ~/* == "$HOME/*" ]]"#,
    r#"[[ {a,b}* == "{a,b}*" ]]"#,
    r#"[[ "$W"* == "*" ]]"#,
    r#"[[ -q ]]"#,
    r#"[[ ! -q"$W" ]]"#,
];

/// Tests with no POSIX form. Purify must return an error, not a different test.
const REFUSED_TESTS: &[&str] = &[
    // `$?` after a substitution, with something between that may pass for a command
    "[ \"$(false)$(\necho $?)\" = 1 ]",
    "[[ \"$(false)$(\necho $?)\" == 1 ]]",
    "[ \"$(false)$(# c\necho $?)\" = 1 ]",
    "[ \"`false``\necho $?`\" = 1 ]",
    r#"[ "$(false)$(echo $((0 || $?)))" = 1 ]"#,
    r#"[ "$(false)$(echo $((1 && $?)))" = 1 ]"#,
    r#"[ "$(false)$(echo ${u:-a&&b} $?)" = "a&&b 1" ]"#,
    r#"[ "$(false)$(echo ${u:-;} $?)" = "; 1" ]"#,
    r#"[ "$(false)$(eval "echo \$?")" = 1 ]"#,
    r#"[ "$(false)${#?}" = 1 ]"#,
    "[[ -n a && \"$(\necho $?)\" = 0 ]]",
    // the same with a line continuation in the `$?` or the `$(`
    "[ \"$(false)$\\\n?\" = 1 ]",
    "[ \"$(false)${\\\n?}\" = 1 ]",
    "[ \"$\\\n(false)$?\" = 1 ]",
    "[ \"`false`$\\\n?\" = 1 ]",
    "[[ -z a || \"$\\\n?\" -eq 1 ]]",
    // `$?` after a substitution that has quoted brackets or separators in it
    r#"[ "`echo '('`$?" = "(0" ]"#,
    r#"[ "`echo '(0'`" = "($?" ]"#,
    r#"[[ -n a && "`echo ';' $?`" = "; 1" ]]"#,
    r#"[[ -n a && "$(echo ';' $?)" = "; 1" ]]"#,
    r#"[ "$(true; echo "$(exit 3)$?")" = 3 ]"#,
    r#"[ "`true; echo \`exit 3\`$?`" = 3 ]"#,
    r#"[ -k "$F" ]"#,
    r#"[[ -O "$F" ]]"#,
    r#"[[ -G "$F" ]]"#,
    r#"[[ -N "$F" ]]"#,
    r#"[[ abc =~ ^a.c$ ]]"#,
    r#"[[ abc =~ b ]]"#,
    r#"[[ abc == @(abc|b) ]]"#,
    r#"[[ abc != @(abc|b) ]]"#,
    r#"[[ aaa == +(a) ]]"#,
    r#"[[ abc == !(b) ]]"#,
    r#"[[ abc < abd ]]"#,
    r#"[[ b > a ]]"#,
    r#"[[ -v "1x" ]]"#,
    r#"[[ -d "$D" && ! abc =~ b ]]"#,
    // sh would read the `$?` of the test before, or miss the one of the `$(...)`
    r#"[[ -n a && $? -eq 0 ]]"#,
    r#"[[ -z a || ${?} -ne 0 ]]"#,
    r#"[[ ! ( -n a && ! $? -eq 1 ) ]]"#,
    r#"[[ -n a && "$(echo $?)" -eq 1 ]]"#,
    r#"[[ "$(false)$?" == 1 ]]"#,
    r#"[ "$(false)" = "$?" ]"#,
    r#"[ "`false`$?" = 1 ]"#,
    r#"[ "`false`" = "$?" ]"#,
];

/// The test in each place the parser handles separately. The last two stop
/// under `set -e` only if the test fails as a command of its own.
fn in_every_position(test: &str) -> [String; 8] {
    [
        format!("if {test}; then echo T; else echo N; fi"),
        format!("{test} && echo T\necho end"),
        format!("{test} || echo N\necho end"),
        format!("{test}\necho $?"),
        format!("while {test}; do echo T; break; done\necho end"),
        format!("until {test}; do echo N; break; done\necho end"),
        format!("set -e\n{test}\necho reached"),
        format!("set -e\ntrue && {test}\necho reached"),
    ]
}

/// The same places in three scripts instead of eight, to start fewer shells:
/// those that run to the end share one, and each `set -e` one is its own.
fn scripts_covering_every_position(test: &str) -> [String; 3] {
    let [positions @ .., alone, in_a_list] = in_every_position(test);
    let together: [String; 6] = positions;
    [together.join("\n"), alone, in_a_list]
}

fn purify_like_the_cli(source: &str) -> Result<String, String> {
    bashrs::bash_transpiler::source_purify::purify_source(source)
        .map(|purified| purified.code)
        .map_err(|e| e.to_string())
}

/// Files the tests look at, and a way to run a script against them.
struct ShellFixture(tempfile::TempDir);

impl ShellFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("file"), "hi\n").unwrap();
        std::fs::write(dir.path().join("empty"), "").unwrap();
        std::fs::write(dir.path().join("x.txt"), "hi\n").unwrap();
        std::fs::create_dir(dir.path().join("dir")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("file"), dir.path().join("link")).unwrap();
        Self(dir)
    }

    /// What the script prints, and whether it succeeded
    fn run(&self, shell: &str, script: &str) -> (String, bool) {
        let at = |name: &str| self.0.path().join(name);
        let output = std::process::Command::new(shell)
            .args(["-c", script, "sh", "a b", "c"])
            .current_dir(self.0.path())
            .env("F", at("file"))
            .env("E", at("empty"))
            .env("D", at("dir"))
            .env("K", at("link"))
            .env("W", "x.txt")
            .env("HOME", "/")
            .env_remove("NOT_SET_1356")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();
        (
            String::from_utf8_lossy(&text).into_owned(),
            output.status.success(),
        )
    }
}

/// F-PURIFY-012: purify keeps the result of every test, in every position.
#[test]
fn falsify_PURIFY_012_test_expressions_keep_their_meaning() {
    let fixture = ShellFixture::new();
    let mut wrong = Vec::new();
    for test in TRANSLATED_TESTS.iter().chain(BARE_WORD_TESTS) {
        for body in scripts_covering_every_position(test) {
            let source = format!("#!/bin/bash\n{body}\n");
            match purify_like_the_cli(&source) {
                Err(e) => wrong.push(format!("refused: {body}\n  {e}")),
                Ok(purified) => {
                    let before = fixture.run("bash", &source);
                    let after = fixture.run("sh", &purified);
                    if before != after {
                        wrong.push(format!("{body}\n  {before:?} became {after:?}\n{purified}"));
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// F-PURIFY-012: what POSIX sh cannot test is an error in every position.
#[test]
fn falsify_PURIFY_012_unsupported_tests_are_refused() {
    for test in REFUSED_TESTS {
        for body in in_every_position(test) {
            let result = purify_like_the_cli(&format!("#!/bin/bash\n{body}\n"));
            let error = result.expect_err(&format!("purify accepted: {body}"));
            assert!(error.contains("No POSIX sh equivalent"), "{body}: {error}");
        }
    }
}

/// A command before the test sets `$?` in both shells, so nothing changes.
#[test]
fn test_1356_a_test_of_the_status_of_a_command_is_kept() {
    let fixture = ShellFixture::new();
    for condition in [
        "false || [ $? -eq 1 ]",
        "[ -n a ] && false || [[ $? -eq 1 ]]",
        "! false && [ $? -eq 0 ]",
        "(exit 3) || [[ $? -eq 3 && -n a ]]",
    ] {
        let source = format!("#!/bin/bash\nif {condition}; then echo yes; else echo no; fi\n");
        let purified = purify_like_the_cli(&source).unwrap();
        assert_eq!(fixture.run("bash", &source).0, "yes\n", "{condition}");
        assert_eq!(fixture.run("sh", &purified).0, "yes\n", "{purified}");
    }
}

/// F-PURIFY-013: format keeps the result of every test, in every position.
#[test]
fn falsify_PURIFY_013_format_keeps_test_expressions() {
    use bashrs::bash_quality::Formatter;

    let fixture = ShellFixture::new();
    let mut wrong = Vec::new();
    let tests = TRANSLATED_TESTS.iter().chain(BARE_WORD_TESTS);
    for test in tests.chain(REFUSED_TESTS) {
        for body in scripts_covering_every_position(test) {
            let source = format!("#!/bin/bash\n{body}\n");
            let formatted = Formatter::new().format_source(&source).unwrap();
            let (before, after) = (
                fixture.run("bash", &source),
                fixture.run("bash", &formatted),
            );
            if before != after {
                wrong.push(format!(
                    "{body}\n  {before:?} became {after:?}\n{formatted}"
                ));
            }
            let posix = Formatter::new()
                .format_source(&format!("#!/bin/sh\n{body}\n"))
                .unwrap();
            if posix.contains("[[") && !body.contains("[[") {
                wrong.push(format!("[[ added to a sh script: {body}\n{posix}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Both sides of `=` in many shapes: what the text starts with, the variable in it, the quotes
fn tests_of_every_operand() -> Vec<String> {
    let starts = "|-|--|-f|-5|-n|!|(|)|*|?|[a]|{a,b}|~|#|a b|=|<|&|;|a/|%|:|,|@|+";
    let mut tests = Vec::new();
    for start in starts.split('|') {
        for variable in ["", "$W", "${W}", "$N", "${W%.*}", "$W y", "`echo b`"] {
            for quote in ['"', '\''] {
                let text = format!("{quote}{start}{variable}{quote}");
                tests.extend([
                    format!("[ {text} = {text} ]"),
                    format!("[ {text} = \"{start}\" ]"),
                    format!("[ {text} != x.txt ]"),
                    format!("[ -n {text} ]"),
                    format!("[[ {text} == \"{start}x.txt\" ]]"),
                    format!("[[ {text} == -f ]]"),
                    format!("[[ ! {text} == \"-1\" ]]"),
                ]);
            }
        }
    }
    tests
}

/// F-PURIFY-012 and 013: the text of an operand stays as it is
#[test]
fn falsify_PURIFY_013_every_operand_keeps_its_text() {
    use bashrs::bash_quality::Formatter;

    let tests = tests_of_every_operand();
    let mut source = "#!/bin/bash\nW=x.txt\nN=1\n".to_string();
    for (number, test) in tests.iter().enumerate() {
        source.push_str(&format!("{test} && echo {number}\n"));
    }
    let fixture = ShellFixture::new();
    let before = fixture.run("bash", &source);
    let formatted = Formatter::new().format_source(&source).unwrap();
    assert_eq!(before, fixture.run("bash", &formatted), "format");
    let purified = purify_like_the_cli(&source).unwrap();
    assert_eq!(before, fixture.run("sh", &purified), "purify");
}

/// A `[[ ]]` body built from tests with both outcomes, joined every way
fn compound_test() -> impl proptest::strategy::Strategy<Value = String> {
    use proptest::prelude::*;

    let single = proptest::sample::select(vec![
        r#"-f "$F""#,
        r#"-f "$D""#,
        r#"-d "$D""#,
        r#"-s "$E""#,
        r#"-L "$K""#,
        r#""$W" == *.txt"#,
        r#""$W" == *.md"#,
        r#""$W" != x?txt"#,
        r#""$W" = "*.txt""#,
        "2 -lt 10",
        "10 -lt 9",
        r#"-z "$W""#,
    ])
    .prop_map(str::to_string);
    single.prop_recursive(4, 12, 2, |inner| {
        prop_oneof![
            inner.clone().prop_map(|a| format!("! {a}")),
            inner.clone().prop_map(|a| format!("( {a} )")),
            inner.clone().prop_map(|a| format!("! ( {a} )")),
            inner.clone().prop_map(|a| format!("! ! ( {a} )")),
            (inner.clone(), inner.clone()).prop_map(|(a, b)| format!("{a} && {b}")),
            (inner.clone(), inner).prop_map(|(a, b)| format!("{a} || {b}")),
        ]
    })
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

    /// F-PURIFY-012 and 013 for tests joined with `!`, `&&`, `||` and `( )`
    #[test]
    fn falsify_PURIFY_012_compound_tests_keep_their_meaning(test in compound_test()) {
        use bashrs::bash_quality::Formatter;

        let fixture = ShellFixture::new();
        // The `set -e` positions stop the script, so they are left to the fixed list
        let [source, ..] = scripts_covering_every_position(&format!("[[ {test} ]]"));
        let before = fixture.run("bash", &source);
        let purified = purify_like_the_cli(&source).unwrap();
        proptest::prop_assert_eq!(&before, &fixture.run("sh", &purified), "{}", purified);
        let formatted = Formatter::new().format_source(&source).unwrap();
        proptest::prop_assert_eq!(&before, &fixture.run("bash", &formatted), "{}", formatted);
    }
}

/// Words whose quoting or boundaries purify once changed (bashrs#1357).
const WORD_SCRIPTS: &[&str] = &[
    r#"awk 'BEGIN { x = 5; print $1 "a" }'"#,
    r#"echo '$x' '$(echo run)' '`echo run`' '${x}'"#,
    r#"echo 'it'"'"'s'"#,
    r#"echo "$x"/f a"$x"b pre'$x' "a"'b'"c""#,
    r#"echo --opt="$x" --opt='a b' k=v"$x" k='$x' a=b=c"#,
    r#"echo ${x}y "${x}y" $x$x"#,
    r"echo a\ b \$x \\ \'",
    r#"printf '%s\n' 'a\nb' "a\nb" 'back\\slash' "back\\slash""#,
    r#"printf '%s\n' "a \" b" "\$x \`y\` \"z\"" "it's""#,
    r"printf '%s\n' $'a\tb $x'",
    r#"printf '%s\n' "$(printf '%s' "in $x")""#,
    r#"echo "`echo bt`""#,
    // `sh` takes `$((` for arithmetic, whatever follows
    r#"echo "$((echo a); echo b)" "$((echo "$x") | cat)""#,
    r#"y=$((echo a); echo b); echo "$y" "$(((echo c); echo d); echo e)""#,
    r#"set -e; echo "$((echo a); echo b)"; [[ $((echo 3) | cat) -eq 3 ]] && echo three"#,
    "cat <<EOF\n$((echo a); echo b)\nEOF",
    "echo 007 08 a#b 1a",
    "echo ~ '~' \"~\"",
    r#"echo f* 'f*' "f*""#,
    r#"echo "" '' x; set -- "" '' 'a b'; echo $#"#,
    r#"v=a"$x"c; w='a $x'; echo "$v" "$w""#,
    r#"export V='a $x'; echo "$V""#,
    r#"V='a $x' sh -c 'echo "$V"'; echo "[$V]""#,
    r#"for i in 'a b' "$x"c '$x'; do echo "$i"; done"#,
    r"case '$x' in '$x') echo m ;; *) echo n ;; esac",
    r#"case "a b" in "a b") echo m ;; *) echo n ;; esac"#,
    r#"case abc in "a*") echo quoted ;; a*) echo glob ;; esac"#,
    r#"[ "$x" = '$x' ] && echo eq || echo ne"#,
    r#"f() { echo "$1"; }; f 'a $x'"#,
    r#"set -- 'a b' c; v="$@"; w="p${@}q"; u="${@:-z}"; echo "$v|$w|$u""#,
    r#"set -- 'a b' c; export v="$@"; echo "$v""#,
    r#"f() { local v="$@"; echo "$v"; }; f 'a b' c"#,
    r#"set -- 'a b' c; case "$@" in "a b c") echo all ;; *) echo no ;; esac"#,
    r#"set -- 'a b' c; case "a b c" in $@) echo all ;; *) echo no ;; esac"#,
    r#"set -- 'a b' c; cat <<< "$@ ${@:-z}""#,
    r#"set -- 'a b' c; IFS=,; v="$*"; echo "$v""#,
    r#"set -- 'a b' c; IFS=,; printf '%s\n' "$@""#,
    r#"set -- 'a b' c; v="$(printf '%s|' "$@")"; echo "$v""#,
    // Quotes inside `${...}`: bash reads `$'...'` there even between double quotes
    r#"t="$(printf 'a\nb')"; echo "${t%%$'\n'*}" "${t#*$'\n'}"; echo ${t%%$'\n'*}"#,
    r#"printf '%s\n' ${u:-$'z\x41'} ${x:+$'q r'} "${u:-$"loc"}""#,
    r#"for w in ${u:-$'t\tu'} ${x:+$'a b' "c d" e}; do printf '<%s>' "$w"; done"#,
    r#"x=1; printf '<%s>' ${x:+$'a\tb' c} ${x:+$'}"$x*' d} ${u-$'e\'f' g}"#,
    r#"v=${u:-$'t\tu'}; echo "$v""#,
    r#"x=1; v=${x:+'c  d' e}; export w=${u:-a 'b  c'}; echo "$v" "$w"; cat <<<${x:+a b}"#,
    r#"x=1; [[ ${x:+a b} == 'a b' ]] && echo same; [[ -n ${u:+"$x"} ]] || echo unset"#,
    r#"x=1 b='a\tb'; printf '<%s>' ${x:+"$b" c} ${u:+"$b"} ${x:+"$x"}; [ -n "${x:+a b}" ]"#,
    r#"case ${u:-$'t\tu'} in $'t\tu') echo yes ;; esac; [[ ${u:-$'t u'} == 't u' ]] && echo same"#,
    r#"t='a*b}c'; echo ${t%%$'*'*} ${t%%$'}'*} "${t%%'*'*}" "${t%%'}'*}" "${t%$'c'}""#,
    r#"t='a"$y'; echo "${t%%'"'*}" "${t%%'$y'*}" "${u:-'it'}""#,
    r#"printf '%s\n' ${u:-$'a"b$x`c'} "${u:-"a\\t \$x"}""#,
    "t=ab; cat <<EOF\n${u:-$'\\t'} ${t%%'b'*}\n$(echo ${u:-$'\\x41'z})\nEOF",
    // Backquotes and quotes inside `${...}`, and which of them count
    r#"t='x"a b"y'; echo "${t%`echo \"a b\"y`}" `echo "a b"` "`echo \"c d\"`""#,
    "cat <<X\n`echo \\\"a b\\\"`\nX",
    r#"x=1; printf '<%s>' "${t%${u:-'a b'}}" ${x:+${u:-'a b'}} ${u:-${v:-"c  d"}}"#,
    r#"t=abc; echo "${t%"c"}" "${t%'c'}" ${t%"${u:-'bc'}"} "${t%${u:-'bc'}}""#,
    r#"x=1 xb=no; echo ${u:-"$x"b} ${u:-$x'b'} ${u:-$x\b} ${u:-$x"b"} "${u:-$x}b""#,
    r#"t=x.a; set -- a; echo ${t%%$@} ${t%"$@"} ${t%$*} 'q\n'"#,
    r#"x=1; echo ${v:-"\a"} "${x:+\\n}"; opt=-n; echo text $opt"#,
    r#"echo "$(echo ${u:-$'a_b'})" "$(echo ${u:-$'\x41z'} k)"; v=$(echo ${u:-$'a\tb'}); echo "$v""#,
    // `~` and here-strings
    r#"HOME=/h; v=${u:-~}; w=${u:-~/b}; echo "$v" "$w" ${u:-~/c} ${u:-'~'/c} ${u:-~"/x"}"#,
    r#"t=$PWD/a; echo ${t%~+/a}. "${t#~+}" ${t%~root} ${u:-~+/a}; unset OLDPWD; echo ${u:-~-} ~-/b"#,
    r#"HOME=/h; cat <<<~/x; cat <<<${u:-~/x}; cat <<<"${u:-~/x}"; cat <<<"a:~""#,
    r#"cat <<<${u:-'a b'}; cat <<<${u:-"a b"}; cat <<<"${u:-'a b'}"; cat <<<${u:-a\ b}"#,
    // Values that are a pattern or a number in `[[ ]]`
    r#"x=1; [[ aa == ${x:+'!(b)'} ]] || echo n; [[ aa == ${x:+a*} ]] && echo y"#,
    r#"p='+(a)'; [[ aa == "$p" ]] || echo n; [[ '+(a)' == "$p" ]] && echo y"#,
    r#"x=2; [[ ${u:-'3'} -eq 3 ]] && echo y; [[ ${u:-"$x"} -gt 1 ]] && echo z"#,
    r#"x=2; [[ $x -gt ${u:-1}0 ]] || echo n; [[ "${u:-3}" -eq 3 ]] && echo y"#,
];

/// Redirects, heredocs and background commands purify once dropped or changed.
const REDIRECT_SCRIPTS: &[&str] = &[
    "echo a 1> out; echo b 1>> out; cat out",
    "sh -c 'echo e >&3' 3> out; cat out",
    "sh -c 'echo e >&2' 2> out; cat out",
    r#"echo a > pre"$x"; cat pre1; cat < "$F""#,
    r#"echo a > 'a b'; cat 'a b'"#,
    r#"while read -r l; do echo "got $l"; done < file"#,
    "if true; then echo hi; fi > out; echo then; cat out",
    "{ echo hi; } > out; echo then; cat out",
    "( echo sub ) > out; echo then; cat out",
    "for i in 1 2; do echo \"$i\"; done > out; echo then; cat out",
    "case a in a) echo hi ;; esac > out; echo then; cat out",
    "cat <<EOF\nv $x \"q\" 'r' \\$x\nEOF\necho after",
    "cat <<'EOF'\nv $x \"q\" 'r' \\$x\nEOF\necho after",
    "cat <<-EOF\n\tv $x\n\tEOF\necho after",
    "if true; then\ncat <<EOF\n  in $x\nEOF\nfi",
    "cat <<EOF > out\nv\nEOF\ncat out",
    "cat <<EOF | tr v w\nv\nEOF",
    "cat <<< \"a $x\"",
    // The body of the outer one starts after the whole `$( )`
    "cat <<EOF && echo \"$(cat <<EOF\nin $x\nEOF\n)\"\nout $x\nEOF\necho after",
    "cat <<EOF; echo \"$(echo in\necho two)\"\nout $x\nEOF\necho after",
    "cat <<EOF; (echo in\nout $x\nEOF\necho two)\necho after",
    "cat <<A; echo \"$(cat <<B; echo \"$(cat <<C\nc\nC\n)\"\nb\nB\n)\"\na\nA\necho after",
    "echo \"$(cat <<< \"i $x\")\" && cat <<< \"o $x\"; echo after",
    "{ sleep 0.3; echo late; } & echo first; wait",
    "sleep 0.3 && echo late & echo first; wait",
];

/// Run `script` in a directory of its own, so no run sees another's files.
fn run_alone(shell: &str, script: &str) -> (String, bool) {
    let fixture = ShellFixture::new();
    let script = format!("cd \"$D/..\" || exit 9\n{script}");
    let (text, ok) = fixture.run(shell, &script);
    let dir = fixture.0.path().display().to_string();
    (text.replace(&dir, "DIR"), ok)
}

/// Why `body` does not mean the same after purify, if it does not.
fn changed_by_purify(body: &str) -> Option<String> {
    let source = format!("#!/bin/bash\nx=1\n{body}\n");
    let purified = match purify_like_the_cli(&source) {
        Ok(purified) => purified,
        Err(e) => return Some(format!("refused: {body}\n  {e}")),
    };
    let before = run_alone("bash", &source);
    let after = run_alone("sh", &purified);
    (before != after).then(|| format!("{body}\n  {before:?} became {after:?}\n{purified}"))
}

fn assert_none_changed(scripts: &[&str]) {
    let wrong: Vec<_> = scripts
        .iter()
        .filter_map(|s| changed_by_purify(s))
        .collect();
    let (n, all) = (wrong.len(), scripts.len());
    assert!(
        wrong.is_empty(),
        "{n} of {all} wrong:\n{}",
        wrong.join("\n")
    );
}

/// F-PURIFY-014: commands receive the words the author wrote.
#[test]
fn falsify_PURIFY_014_words_keep_their_meaning() {
    assert_none_changed(WORD_SCRIPTS);
}

/// Two `<<<` on a line, the second in a `$( )`. As here-documents, bash and dash
/// would find both bodies; busybox and shellcheck look for the first one in the
/// `$( )`.
const SPLIT_HERE_STRINGS: &[&str] = &[
    "cat <<< \"o $x\" && echo \"$(cat <<< \"i $x\")\"; echo after",
    "cat <<< a; echo \"$(cat <<< b; echo \"$(cat <<< c)\")\"; cat <<< d; echo after",
    "cat <<< a; echo \"$((cat <<< b); echo c)\"; echo after",
];

/// F-PURIFY-015: redirects, heredocs and `&` are kept, or refused where the
/// shells disagree on what they mean.
#[test]
fn falsify_PURIFY_015_redirects_and_background_keep_their_meaning() {
    assert_none_changed(REDIRECT_SCRIPTS);
    for script in SPLIT_HERE_STRINGS {
        let result = purify_like_the_cli(&format!("#!/bin/bash\n{script}\n"));
        let error = result.expect_err(script);
        assert!(error.contains("gets a line break"), "{script}: {error}");
    }
}

/// #1358: `format` keeps the same words, redirects, here-documents and `&`.
#[test]
fn test_1358_format_keeps_words_and_redirects() {
    let mut wrong = Vec::new();
    for body in WORD_SCRIPTS.iter().chain(REDIRECT_SCRIPTS) {
        let source = format!("#!/bin/bash\nx=1\n{body}\n");
        let formatted = bashrs::bash_quality::Formatter::new()
            .format_source(&source)
            .unwrap_or_else(|e| panic!("{e}: {body}"));
        let (before, after) = (run_alone("bash", &source), run_alone("bash", &formatted));
        if before != after {
            wrong.push(format!(
                "{body}\n  {before:?} became {after:?}\n{formatted}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// One word made of adjacent parts with different quoting.
fn compound_word() -> impl proptest::strategy::Strategy<Value = String> {
    use proptest::prelude::*;
    let part = prop_oneof![
        "[a-z0-9_.,:/-]{1,4}",
        "[a-z0-9 $`\"\\\\*#;&|()<>!~=-]{0,6}".prop_map(|s| format!("'{s}'")),
        "[a-z0-9 '*#;&|()<>~=-]{0,6}".prop_map(|s| format!("\"{s}\"")),
        prop::sample::select(vec![
            "$x",
            "${x}",
            "\"$x\"",
            "\"${x}z\"",
            "\\ ",
            "\\$",
            "\\\\",
            "\\\"",
            "\"\\$\"",
            "\"\\\\\"",
            "\"\\\"\"",
            "\"$(echo s)\"",
        ])
        .prop_map(str::to_string),
    ];
    prop::collection::vec(part, 1..5).prop_map(|parts| format!("w{}", parts.concat()))
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

    /// F-PURIFY-014: any mix of quoting reaches the command unchanged.
    #[test]
    fn falsify_PURIFY_014_any_words_keep_their_meaning(
        words in proptest::collection::vec(compound_word(), 1..4)
    ) {
        let body = format!(
            "printf '[%s]\\n' {}\nv={}\nprintf '%s\\n' \"$v\"",
            words.join(" "),
            words[0]
        );
        let wrong = changed_by_purify(&body);
        proptest::prop_assert!(wrong.is_none(), "{}", wrong.unwrap_or_default());
    }
}
