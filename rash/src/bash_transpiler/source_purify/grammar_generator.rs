//! Random scripts built from the whole translated grammar (F-PURIFY-017), and
//! every rule of `grammar_rules.yaml` inside every kind of nesting
//! (F-PURIFY-018).
//!
//! The seed is fixed, so the test job always runs the same scripts. For a
//! longer search set `PURIFY_SEARCH_CASES` and `PURIFY_SEARCH_SEED`.

use super::grammar_tests::{rules, Rule, Status};
use super::{purify_source, Change};
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::select;
use proptest::test_runner::{Config, RngAlgorithm, TestCaseError, TestRng, TestRunner};
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

/// Variables, arguments and files that every random script can use.
const SETUP: &str = "\
x=one y='two  three' n=2 p=a/b.c e= v= b='a\\tb\\\\c'
set -- 'p q' r
: >a.txt; : >b.txt
printf 'l2\\nl1\\n' >in
printf 'printf lib\\n' >lib
seen() { printf 's%s' \"$?\"; }
late() { :; printf 's%s' \"$?\"; }
";

/// Pieces that can be joined into one word. An unquoted expansion here has no
/// blanks or wildcards in its value: quoting those is a change that `purify`
/// makes on purpose, with a warning.
const PIECES: &[&str] = &[
    "a",
    "b-c",
    "7",
    "\\ ",
    "\\$",
    "'q  r'",
    "'$x'",
    "\"d  $y\"",
    "\"${y}\"",
    "\"\"",
    "${x}",
    "${n}",
    "$'t\\tu'",
    "${#y}",
    "${u:-dflt}",
    "\"${u:-a  b}\"",
    "\"${e:-$y}\"",
    "\"${x:+$y}\"",
    "${p#*/}",
    "${p%%.*}",
    "\"${y#two}\"",
    "${u:-$'t\\tu'}",
    "${x:+$'t\\tu' v}",
    "\"${y%%$' '*}\"",
    "\"${p#'a.'}\"",
    "$((n + 1))",
    "$(( (n * 3) % 4 ))",
    "$(echo st)",
    "\"$(printf '%s' \"$y\")\"",
    "`echo t`",
    "{1,2}",
    "{1..3}",
    "*.txt",
    "[ab].txt",
    "\"$1x\"",
    "\"$1\"",
    "$#",
    "\"$*\"",
    "\"`echo \\\"a b\\\"`\"",
    "${u:-~/b}",
    "${u:-'~'}",
    "\"${u:-${e:-\"c  d\"}}\"",
    "\"${p%[!/]*}\"",
    "\"${p#\"${u:-a/}\"}\"",
    "\"${p%[^/]*}\"",
    "\"${y##*[^a-z\"$x\"]}\"",
];

/// Arguments of `echo`: a backslash in a value is text to bash.
const ECHOES: &[&str] = &[
    "\"$b\"",
    "-n \"$b\"",
    "\"$x\" \"<$b>\"",
    "\"$x $n\"",
    "-n \"$x\"",
    "\"$@\" \"$b\"",
    "\"$(printf '%s' \"$b\")\"",
    "\"${u:-$b}\"",
    "'a\tb' \"$x\"",
    "-e \"a\tb$x\"",
];

/// Arguments that can be several words: `echo` with options or escapes refuses them.
const SEVERAL_WORDS: &[&str] = &[
    "$x{,.b}",
    "*.txt",
    "[ab].txt",
    "{1,2}",
    "{1..3}",
    "${x:+$'t\\tu' v}",
];

/// Failures that end a script in sh, but not in bash. Not here: `\x41`. A script
/// that has it may not print a variable with `echo -e`, so the rules test it.
const FAILURES: &[&str] = &[
    // Each shell words these errors in its own way
    "{ shift 9 || echo no; } 2>/dev/null",
    "{ source ./none || echo no; } 2>/dev/null",
    "{ : >none/f || echo no; } 2>/dev/null",
    "{ exec 3<none || echo no; } 2>/dev/null",
    "v=$(false; echo on); printf '%s' \"$v\"",
    "v=$( (exit 3); echo $?) || echo no",
];

/// Words that only make sense alone.
const WHOLE_WORDS: &[&str] = &[
    "\"$@\"", "~", "$x", "$x{,.b}", "$n", "-", "--", "\"$y\"", "''", "in",
];

const PATTERNS: &[&str] = &[
    "a*",
    "\"$x\"",
    "$x",
    "one|two*",
    "[0-9]",
    "[!a-z]*",
    "[^a-z]*",
    "*[^[:alpha:]\"$x\"]",
    "\"[^\"a]*",
    "[\"$x\"]",
    "[^\"$x\"]",
    "[[:alpha:]]*",
    "*[\"$x\"]",
    "?",
    "'q  r'",
    "*\\ *",
    "\"two  \"*",
];

const TESTS: &[&str] = &[
    "$y == two*",
    "$y == \"two*\"",
    "$x != \"$y\"",
    "$y = 'two  three'",
    "-f in",
    "-d in",
    "! -e none",
    "$n -gt 1",
    "n -eq 2",
    "$n -le $#",
    "-z $e",
    "-n $y",
    "$y",
    "$1 == p*",
    "a*b == a\\*b",
    "$x == [a-z]*",
];

/// The status of the last command, which sh and bash set at different times. Purify may
/// refuse these, so they are rare.
const STATUS: &[&str] = &[
    "$?",
    "\"$?\"",
    "$(echo $?)",
    "\"$(false)$?\"",
    "\"$?$(true)\"",
    "\"$(false; echo $?)\"",
    "\"$(seen)\"",
    "\"$(echo $?; late)\"",
    "\"$(true)$(late)\"",
    "\"$(exit)\"",
];

/// Words of a test that `[` would expand, or that look like an operator.
const TEST_WORDS: &[&str] = &[
    "*", "?.txt", "a*b", "*\"$x\"", "~/*", "-q", "-q$x", "-5", r"\*",
];

const ARITHMETIC: &[&str] = &[
    "n > 1",
    "n == 0",
    "n += 2",
    "n++",
    "--n",
    "n % 2",
    "n > 1 && n < 9",
    "!n",
    "n = $# + 1",
];

fn word() -> impl Strategy<Value = String> {
    prop_oneof![
        30 => vec(select(PIECES), 1..4).prop_map(|parts| parts.concat()),
        10 => select(WHOLE_WORDS).prop_map(str::to_string),
        1 => select(STATUS).prop_map(str::to_string),
    ]
}

/// A word that is one field in every context.
fn single() -> impl Strategy<Value = String> {
    select(PIECES)
        .prop_filter("one field", |p| !p.starts_with('{') && !p.contains(".txt"))
        .prop_map(str::to_string)
}

fn words() -> impl Strategy<Value = String> {
    vec(word(), 0..4).prop_map(|w| w.join(" "))
}

/// Bash splits and expands nothing in `[[ ]]`, so any word is one word there.
fn test_word() -> impl Strategy<Value = String> {
    prop_oneof![
        20 => vec(select(PIECES), 1..4).prop_map(|parts| parts.concat()),
        10 => select(TEST_WORDS).prop_map(str::to_string),
        1 => select(STATUS).prop_map(str::to_string),
    ]
}

fn condition() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        2 => select(TESTS).prop_map(str::to_string),
        1 => test_word(),
        1 => (select(&["-n", "-z", "-f", "-e"][..]), test_word())
            .prop_map(|(operator, w)| format!("{operator} {w}")),
        2 => (test_word(), select(&["==", "!=", "="][..]), test_word())
            .prop_map(|(a, operator, b)| format!("{a} {operator} {b}")),
    ];
    atom.prop_recursive(2, 6, 2, |inner| {
        prop_oneof![
            (inner.clone(), select(&["&&", "||"][..]), inner.clone())
                .prop_map(|(a, op, b)| format!("{a} {op} {b}")),
            inner.prop_map(|a| format!("! ( {a} )")),
        ]
    })
}

/// A command on one line, without a here-document.
fn simple() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => words().prop_map(|w| format!("printf '[%s]' {w}")),
        2 => word().prop_map(|w| format!("echo {w}").replace("\\$", "'$'")),
        // `echo -n` with a pattern is refused
        1 => words().prop_map(|w| {
            let one = |w: String, pattern: &&str| w.replace(pattern, "t");
            let w = SEVERAL_WORDS.iter().fold(w, one);
            format!("echo -n {w}")
        }),
        1 => Just("echo -e 'a\\tb\\\\c'".to_string()),
        2 => word().prop_map(|w| format!("v={w}; printf '%s' \"$v\"")),
        // `seen` reads the `$?` from before the call, and `late` does not
        1 => word().prop_map(|w| format!("seen {w}")),
        1 => word().prop_map(|w| format!("late {w}")),
        1 => single().prop_map(|w| format!("v=k; v+={w}; printf '%s' \"$v\"")),
        1 => single().prop_map(|w| format!("v={w} sh -c 'printf %s \"$v\"'")),
        1 => single().prop_map(|w| format!("export v={w}; sh -c 'printf %s \"$v\"'")),
        1 => single().prop_map(|w| format!("declare v={w}; printf '%s' \"$v\"")),
        1 => select(ARITHMETIC).prop_map(|a| format!("(( {a} ))")),
        1 => select(ARITHMETIC).prop_map(|a| format!("let \"{a}\"; echo $n")),
        1 => condition().prop_map(|c| format!("[[ {c} ]]")),
        1 => Just("[ \"$x\" = one -a -n \"$y\" ]".to_string()),
        1 => word()
            // `$'...'` in a `${...}` there is refused
            .prop_filter("no special quotes", |w| !w.contains("$'t\\tu'}") && !w.contains("$'t\\tu' v"))
            .prop_map(|w| format!("cat <<<{w}")),
        1 => Just("while IFS= read -r l; do echo \"<$l>\"; done <in".to_string()),
        1 => select(&["true", "false", ":", "source ./lib", ". ./lib", "sort in", "cat -- in"][..])
            .prop_map(str::to_string),
    ]
}

/// A list of commands, one a line, with the exit status shown after some.
fn list(command: impl Strategy<Value = String>) -> impl Strategy<Value = String> {
    vec((command, any::<bool>()), 1..4).prop_map(|items| {
        let line = |(c, show): (String, bool)| c + if show { "\nprintf '<%s>' \"$?\"" } else { "" };
        items.into_iter().map(line).collect::<Vec<_>>().join("\n")
    })
}

fn command() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        6 => simple(),
        1 => (simple(), simple()).prop_map(|(a, b)| format!("{a} && {b}")),
        1 => (simple(), simple()).prop_map(|(a, b)| format!("{a} || {b}")),
        1 => simple().prop_map(|a| format!("! {a}")),
        1 => simple().prop_map(|a| format!("{a} | sort")),
        1 => vec(single(), 1..4).prop_map(|w| {
            // Quotes and escapes mean something else in a here-document.
            format!("cat <<EOF\nA '{}' $y\n  $(echo \"$x\") \\$x\nEOF", w.iter().map(|w| in_here_document(w)).collect::<Vec<_>>().join("|"))
        }),
        // With a `case` in the same `$(...)`, bash 5.1 cannot read a lone quote here,
        // and drops a backslash that ends a line; `redirect.here_document` has both
        1 => Just("cat <<'EOF' | sort\n$x `no` \\ \n\"q\"\nEOF".to_string()),
        1 => Just("cat <<-EOF\n\ttab $x\n\tEOF".to_string()),
        1 => select(FAILURES).prop_map(str::to_string),
        2 => select(ECHOES).prop_map(|args| format!("echo {args}")),
    ];
    leaf.prop_recursive(3, 24, 3, |inner| {
        let body = || list(inner.clone());
        prop_oneof![
            body().prop_map(|b| format!("{{\n{b}\n}}")),
            body().prop_map(|b| format!("(\n{b}\n)")),
            body().prop_map(|b| format!("{{\n{b}\n}} |& sort")),
            body().prop_map(|b| format!("{{\n{b}\n}} &\nwait")),
            body().prop_map(|b| format!("{{\n{b}\n}} >f 2>&1; cat f")),
            body().prop_map(|b| format!("(\n{b}\n) &>f; cat f")),
            body().prop_map(|b| format!("v=$(\n{}\n); printf '%s' \"$v\"", in_substitution(&b))),
            body().prop_map(|b| {
                let b = in_quoted_substitution(&in_substitution(&b));
                format!("printf '[%s]' \"$(\n{b}\n)\"")
            }),
            // To a file, as bash and dash differ in where a trap prints if the script
            // stops inside `{ ...; } >f`. purify warns of that.
            body().prop_map(|b| format!("(\ntrap 'printf bye >>t' EXIT\n{b}\n)")),
            (condition(), body(), body())
                .prop_map(|(c, a, b)| { format!("if [[ {c} ]]; then\n{a}\nelse\n{b}\nfi") }),
            (select(ARITHMETIC), condition(), body(), body()).prop_map(|(a, c, b, d)| {
                format!("if (( {a} )); then\n{b}\nelif [[ {c} ]]; then\n{d}\nfi")
            }),
            (words(), body()).prop_map(|(w, b)| {
                format!("for w in {w} $y; do\nprintf '%s,' \"$w\"\n{b}\ndone")
            }),
            body().prop_map(|b| format!("for w; do\n{b}\ndone")),
            body().prop_map(|b| format!("for ((k=0; k<2; k++)); do\n(\n{b}\n)\ndone")),
            (
                select(&["while [[ $i -lt 3 ]]", "until (( i >= 3 ))"][..]),
                body()
            )
                .prop_map(|(head, b)| format!(
                    "i=0; {head}; do\ni=$((i + 1))\n[ $i -eq 1 ] && continue\n(\n{b}\n)\ndone"
                )),
            (word(), select(PATTERNS), body(), body()).prop_map(|(w, p, a, b)| {
                format!("case {w} in\n{p})\n{a}\n;;\n(*) {{\n{b}\n}} ;;\nesac")
            }),
            (words(), body()).prop_map(|(w, b)| format!("fa() {{\n{b}\n}}; fa {w}")),
            (single(), body()).prop_map(|(w, b)| {
                format!(
                    "function fb {{\nlocal v={w} k\nprintf '%s' \"$v\"\n{b}\nreturn 3\n}}; fb a"
                )
            }),
        ]
    })
}

/// A word as text of a here-document. Quotes would be printed there, but those
/// inside `$(...)` belong to its command.
fn in_here_document(word: &str) -> String {
    if word.contains("$(") || word.contains('`') {
        word.trim_matches('"').to_string()
    } else {
        // bash 5.1 reads a `$'...'` pattern here in another way than 5.2
        word.replace("%%$' '*", "%%' '*").replace('"', "")
    }
}

/// bash 5.1 ends a `$(...)` too early where a line that ends in a word of four
/// small letters, such as `sort`, comes right before a `case`. bash 5.2 and 5.3 lose
/// the first `;` that comes after a here-document there, unless a newline comes first.
fn in_substitution(body: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut after_here_document = false;
    for line in body.lines() {
        let last = lines
            .last()
            .and_then(|line| line.rsplit([' ', '\n']).next());
        let is_short = |w: &str| w.len() == 4 && w.chars().all(|c| c.is_ascii_lowercase());
        if line.starts_with("case ") && last.is_some_and(is_short) {
            lines.push(String::new());
        }
        if after_here_document && !line.contains("for ((") {
            lines.push(line.replace(";; ", ";;\n").replace("; ", "\n"));
        } else {
            lines.push(line.to_string());
        }
        after_here_document |= line.trim() == "EOF";
    }
    lines.join("\n")
}

/// bash 5.1 splits a `$'...'` in an unquoted `${...}` here, and 5.2 does not.
fn in_quoted_substitution(body: &str) -> String {
    body.replace("$'t\\tu'}", "$'t.u'}")
        .replace("$'t\\tu' v}", "$'t.u' v}")
}

pub(crate) fn script() -> impl Strategy<Value = String> {
    let options = select(&["", "", "", "set -u\n", "set -eu\n", "set -f\n"][..]);
    (options, list(command())).prop_map(|(options, mut body)| {
        if options.contains('u') {
            // Without arguments `$1` ends such a script, with 127 in bash and 2 in sh
            body = body.replace("$1", "${1-}");
        }
        format!("#!/bin/bash\n{SETUP}{options}{body}\n")
    })
}

/// What a script does: its output, its exit status and the files it leaves.
/// Error text is left out, as each shell words it differently.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Outcome {
    stdout: String,
    status: Option<i32>,
    files: BTreeMap<String, String>,
}

/// bash 5.1 cannot read some here-documents next to a `case` in the same `$(...)`, and
/// takes the `)` of `a*)` for the end of some others. `sh` has no trouble with them.
/// A `2>&1` in the script may have sent the message to its output or to a file.
fn bash_cannot_read(script: &str) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let output = shell("bash", script, dir.path());
    let files = std::fs::read_dir(dir.path()).unwrap();
    let files = files.filter_map(|entry| std::fs::read(entry.unwrap().path()).ok());
    files.chain([output.stderr, output.stdout]).any(|said| {
        let said = String::from_utf8_lossy(&said).into_owned();
        ["command substitution: line ", "unexpected token `;;'"]
            .iter()
            .any(|text| said.contains(text))
    })
}

fn shell(shell: &str, script: &str, dir: &std::path::Path) -> std::process::Output {
    Command::new("timeout")
        .args(["10", shell, "-c", script])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

pub(crate) fn run(name: &str, script: &str) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let output = shell(name, script, dir.path());
    let read = |entry: std::io::Result<std::fs::DirEntry>| {
        let entry = entry.unwrap();
        let bytes = std::fs::read(entry.path()).unwrap_or_default();
        let name = entry.file_name().to_string_lossy().into_owned();
        (name, String::from_utf8_lossy(&bytes).into_owned())
    };
    Outcome {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        status: output.status.code(),
        files: std::fs::read_dir(dir.path()).unwrap().map(read).collect(),
    }
}

/// Fails if purifying changes what the script does. Only a `$?` may be refused.
fn check_same(source: &str) -> Result<(), String> {
    let purified = match purify_source(source).map_err(|e| e.to_string()) {
        Err(e) if e.contains("`$?`") => return Ok(()),
        Err(e) => return Err(format!("not purified: {e}\n{source}")),
        Ok(purified) => purified,
    };
    let (before, after) = (run("bash", source), run("sh", &purified.code));
    if before == after {
        return Ok(());
    }
    Err(format!(
        "{before:?}\nbecame\n{after:?}\n--- script\n{source}--- purified\n{}",
        purified.code
    ))
}

fn setting(name: &str, default: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.map_or(default, |v| v.parse().unwrap())
}

/// F-PURIFY-017
#[test]
fn falsify_PURIFY_017_random_scripts_keep_their_meaning() {
    let cases = u32::try_from(setting("PURIFY_SEARCH_CASES", 256)).unwrap();
    let mut seed = [0; 32];
    seed[..8].copy_from_slice(&setting("PURIFY_SEARCH_SEED", 1357).to_le_bytes());
    let config = Config {
        cases,
        failure_persistence: None,
        max_shrink_iters: 4000,
        ..Config::default()
    };
    let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &seed);
    let unread = std::cell::Cell::new(0);
    let result = TestRunner::new_with_rng(config, rng).run(&script(), |source| {
        let Err(difference) = check_same(&source) else {
            return Ok(());
        };
        if bash_cannot_read(&source) {
            unread.set(unread.get() + 1);
            return Ok(());
        }
        Err(TestCaseError::fail(difference))
    });
    if let Err(proptest::test_runner::TestError::Fail(reason, _)) = &result {
        panic!("{reason}");
    }
    result.unwrap();
    // A generator that writes broken scripts would test nothing
    assert!(
        unread.get() * 50 <= cases,
        "bash cannot read {} of {cases}",
        unread.get()
    );
}

/// The original with the listed changes put in.
fn with_changes(source: &str, changes: &[Change]) -> String {
    let mut lines: Vec<&str> = source.trim_end_matches('\n').split('\n').collect();
    for change in changes.iter().rev() {
        let at = change.line - 1;
        // A `#!` line that was not there replaces nothing
        let is_new = at == 0 && change.after.starts_with("#!") && !source.starts_with("#!");
        let count = change.before.split('\n').count();
        lines.splice(
            at..at + if is_new { 0 } else { count },
            [change.after.as_str()],
        );
    }
    lines.join("\n")
}

fn check_reasons(source: &str) -> Result<(), String> {
    let purified = match purify_source(source).map_err(|e| e.to_string()) {
        // sh and bash set `$?` at different times, so some of these are refused
        Err(e) if e.contains("`$?`") => return Ok(()),
        other => other.map_err(|e| format!("not purified: {e}\n{source}"))?,
    };
    for change in &purified.changes {
        if change.reasons.is_empty() {
            return Err(format!("no reason for {change:?} in\n{source}"));
        }
    }
    let rebuilt = with_changes(source, &purified.changes);
    if rebuilt.trim_end() == purified.code.trim_end() {
        return Ok(());
    }
    Err(format!(
        "the changes give\n{rebuilt}\n--- not\n{}\n--- from\n{source}",
        purified.code
    ))
}

/// F-PSHOW-002
#[test]
fn falsify_PSHOW_002_every_change_has_a_reason() {
    let mut wrong = Vec::new();
    let translated = |r: &Rule| r.status == Status::Translated;
    for rule in rules().into_iter().filter(translated) {
        for (script, nesting) in rule
            .scripts
            .iter()
            .flat_map(|s| NESTINGS.iter().map(move |n| (s, n)))
        {
            let source = format!("#!/bin/bash\n{nesting}\n").replace("HOLE", script);
            wrong.extend(check_reasons(&source).err());
            wrong.extend(check_reasons(script).err());
        }
    }
    assert!(
        wrong.is_empty(),
        "{}",
        wrong[..wrong.len().min(8)].join("\n\n")
    );

    let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &[61; 32]);
    let config = Config {
        failure_persistence: None,
        ..Config::with_cases(1000)
    };
    let result = TestRunner::new_with_rng(config, rng).run(&script(), |source| {
        check_reasons(&source).map_err(TestCaseError::fail)
    });
    assert!(result.is_ok(), "{}", result.unwrap_err());
}

/// The places a command can stand in. `HOLE` is on a line of its own.
const NESTINGS: &[&str] = &[
    "HOLE",
    "if true; then\nHOLE\nfi",
    "if false; then :; else\nHOLE\nfi",
    "for o in 1; do\nHOLE\ndone",
    "case a in a)\nHOLE\n;; esac",
    "outer() {\nHOLE\n}; outer",
    "(\nHOLE\n)",
    "{\nHOLE\n} | cat",
    "true && {\nHOLE\n}",
    "{\nHOLE\n} >out; cat out",
    "echo \"$(\nHOLE\n)\"",
    "o=$(\nHOLE\n); echo \"$o\"",
    "{\nHOLE\n} & wait",
];

/// What is wrong with the rule when `script` stands in `nesting`.
fn wrong_in(rule: &Rule, script: &str, nesting: &str) -> Option<String> {
    let source = format!("#!/bin/bash\n{nesting}\n").replace("HOLE", script);
    let place = format!("{} in {nesting:?}: ", rule.id);
    let is_fine_here = rule.outside_functions && nesting.starts_with("outer()");
    if rule.status == Status::Translated || is_fine_here {
        return check_same(&source).err().map(|e| place + &e);
    }
    let hole = nesting.lines().position(|l| l == "HOLE").unwrap();
    let prefix = rule.error_prefix(hole + 2);
    let names = rule.names.as_deref().unwrap_or_default();
    match purify_source(&source).map_err(|e| e.to_string()) {
        Err(e) if e.starts_with(&prefix) && e.contains(names) => None,
        other => Some(format!("{place}{other:?}\n{source}")),
    }
}

/// F-PURIFY-018
#[test]
fn falsify_PURIFY_018_every_rule_holds_in_every_nesting() {
    let rules = rules();
    let every: Vec<_> = rules
        .iter()
        .flat_map(|rule| rule.scripts.iter().map(move |script| (rule, script)))
        .flat_map(|(rule, script)| NESTINGS.iter().map(move |n| (rule, script, n)))
        .collect();
    // Nearly all the time goes to starting shells, so several run at once
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let parts: Vec<_> = every
            .chunks(every.len().div_ceil(8))
            .map(|part| {
                scope.spawn(move || {
                    let wrong = part
                        .iter()
                        .filter_map(|(r, script, n)| wrong_in(r, script, n));
                    wrong.collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap())
            .collect()
    });
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}
