//! 8.3.1, "no false error" (#1492 and the tickets named below). Each pair is a correct line that
//! was reported, and a real defect of the same form that must keep its finding.
#![allow(clippy::unwrap_used)]

use super::{lint_shell, Severity};
use proptest::prelude::*;

fn worst(script: &str, code: &str) -> Option<Severity> {
    let found = lint_shell(script).diagnostics.into_iter();
    found
        .filter(|d| d.code == code)
        .map(|d| d.severity)
        .max_by_key(|s| match s {
            Severity::Error => 2,
            Severity::Warning => 1,
            _ => 0,
        })
}

fn silent(code: &str, body: &str) {
    for shell in ["sh", "bash"] {
        let script = format!("#!/bin/{shell}\n{body}\n");
        assert_eq!(worst(&script, code), None, "{code} on {script}");
    }
}

fn fires(code: &str, severity: Severity, body: &str) {
    let script = format!("#!/bin/sh\n{body}\n");
    assert_eq!(worst(&script, code), Some(severity), "{code} on {script}");
}

fn error(code: &str, body: &str) {
    fires(code, Severity::Error, body);
}

fn warning(code: &str, body: &str) {
    fires(code, Severity::Warning, body);
}

// ---------------------------------------------------------------- #1492

#[test]
fn test_1492_sec009_reads_the_query_not_the_substitution_around_it() {
    silent("SEC009", r#"[ "$(sqlite3 :memory: "select 1+1")" = 2 ]"#);
    silent("SEC009", r#"[ "$(sqlite3 :memory: "select 1+1")" = "$2" ]"#);
    error("SEC009", r#"sqlite3 db "select * from t where a = $x""#);
    error("SEC009", r#"[ "$(sqlite3 db "select $1")" = 2 ]"#);
    error("SEC009", r#"[ "$(sqlite3 db "select $(cat q)")" = 2 ]"#);
    error(
        "SEC009",
        r#"sqlite3 a "insert into t values ('$(sqlite3 b "select 1")')""#,
    );
    error("SEC009", r#"r=$(echo "select $1" | sqlite3 db)"#);
}

#[test]
fn test_1492_sec003_braces_that_are_an_argument_are_safe() {
    silent(
        "SEC003",
        r#"sh -c 'cd "$1" && find . -type f -exec sh -c "$3" "$2" {} +' _ a b 'for f; do cmp -s "$f" "$0/$f"; done'"#,
    );
    error("SEC003", r#"find . -exec sh -c "cat {}" \;"#);
    error("SEC003", r#"sh -c 'find . -exec sh -c "rm {}" \;'"#);
    error(
        "SEC003",
        r#"sh -c 'find . -exec sh -c "$1" {} + ; find . -exec sh -c "rm {}" \;' _ x"#,
    );
    error("SEC003", r#"find . -exec sh -c "sudo -- {}" \;"#);
}

#[test]
fn test_1492_sec022_a_constant_key_added_once_is_a_warning() {
    let key = r#"key="ssh-ed25519 AAAA me"; "#;
    let add = r#"grep -qxF "$key" ~/.ssh/authorized_keys || printf "%s\n" "$key" >> ~/.ssh/authorized_keys"#;
    warning("SEC022", &format!("{key}{add}"));
    warning(
        "SEC022",
        "grep -qF 'ssh-ed25519 A me' ~/.ssh/authorized_keys || echo 'ssh-ed25519 A me' >> ~/.ssh/authorized_keys",
    );
    error(
        "SEC022",
        "curl -s https://example.org/key >> ~/.ssh/authorized_keys",
    );
    for body in [
        // The key comes from outside.
        add.to_string(),
        format!("key=$1; {add}"),
        format!("{key}key=$1; {add}"),
        format!(r#"key="$(curl -s https://example.org/key)"; {add}"#),
        // Nothing asks whether the key is there, or another key or file is asked for.
        format!(r#"{key}echo "$key" >> ~/.ssh/authorized_keys"#),
        format!(
            r#"{key}grep -qxF other ~/.ssh/authorized_keys || echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        format!(r#"{key}grep -qxF "$key" /tmp/f || echo "$key" >> ~/.ssh/authorized_keys"#),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys && echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        format!(
            r#"{key}grep -xF "$key" ~/.ssh/authorized_keys || echo "$key" >> ~/.ssh/authorized_keys"#
        ),
        // Something else is added too.
        format!("{key}{add}; curl -s https://example.org/key >> ~/.ssh/authorized_keys"),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys || echo "$key" `cat k` >> ~/.ssh/authorized_keys"#
        ),
        format!(
            r#"{key}grep -qxF "$key" ~/.ssh/authorized_keys || cat "$key" >> ~/.ssh/authorized_keys"#
        ),
    ] {
        error("SEC022", &body);
    }
}

// ---------------------------------------------------------------- brackets

#[test]
fn test_1484_1479_1478_a_bracket_that_does_not_close_the_test() {
    for body in [
        r#"case $1 in *[!0-9A-Fa-f]*) exit 1 ;; esac; [ "${#1}" = 32 ]"#,
        "[ -e /x ] && F[$i]=1",
        "if [ -e /x ]; then F[$i]=2; fi",
        "[ $((SECONDS - a[$s])) -gt 1500 ] && echo old",
        r#"[ "$1" = \] ] && echo old"#,
        "[ -n a[0] ] && echo old",
    ] {
        silent("BRS0010", body);
        silent("SC1020", body);
        silent("SC1140", body);
    }
    for body in [
        r#"case $1 in *[!0-9A-Fa-f]*) exit 1 ;; esac; [ "${#1}" = 32]"#,
        "[ -e /x] && F[a]=1",
        "[ $((SECONDS - a[$s])) -gt 1500] && echo old",
        r#"[ -n "$a"]"#,
        "[ -n ${a}]",
        "[ -n a[0]x]",
        "if ! [ -f x]; then echo; fi",
        r#"x="$([ -f x])""#,
    ] {
        error("BRS0010", body);
    }
    // Not at the start of a command for SC1020, but it is one: a case arm.
    error("BRS0010", "case $1 in a) [ -f x] && echo ;; esac");
    error("BRS0010", "[ a = b]c");
}

#[test]
fn test_1484_the_fix_adds_a_blank_and_nothing_else() {
    let script = "#!/bin/sh\nif [ \"$1\" = b]; then echo a; fi\n";
    let found = lint_shell(script).diagnostics;
    let d = found.iter().find(|d| d.code == "BRS0010").unwrap();
    let line = script.lines().nth(1).unwrap();
    let (before, after) = (&line[..d.span.start_col - 1], &line[d.span.end_col - 1..]);
    let fixed = format!("{before}{}{after}", d.fix.as_ref().unwrap().replacement);
    assert_eq!(fixed, "if [ \"$1\" = b ]; then echo a; fi");
}

#[test]
fn test_1477_a_regex_that_ends_in_an_escaped_blank() {
    silent("SC1020", r"[[ $g =~ ^GO\ ([0-9a-f]{64})\  ]] && echo yes");
    silent("SC1020", "[[ $g == [[:alpha:]] ]] && echo yes");
    error("SC1020", "[[ $g = yes]] && echo yes");
    error("SC1020", r#"[ "$g" = yes] && echo yes"#);
    error("SC1020", "[[ $g = yes ]] && [ -f x] && echo yes");
}

#[test]
fn test_1477_a_glob_is_no_test_whatever_stands_behind_it() {
    silent("SC1140", r#"[a-z]foo "b" $((a[$s])); [ -f x ]"#);
    silent("SC1140", "[a-z]foo b[0] ] = c");
    silent("SC1140", "[ x = $((a[$s])); ] foo");
    error("SC1140", "[ -f x ] foo");
    error("SC1140", r#"[-z "$1" ] foo"#);
    error("SC1020", r#"[-z "$1"]"#);
}

// ---------------------------------------------------------------- nested quotes

#[test]
fn test_1474_sc1106_a_redirect_in_a_substitution() {
    silent("SC1106", r#"[ "$(wc -c < in.txt)" != 0 ] || exit 1"#);
    silent("SC1106", r#"[ `wc -c < in.txt` != 0 ] || exit 1"#);
    warning("SC1106", r#"[ "$1" < 5 ] || exit 1"#);
    warning("SC1106", r#"[ "$(wc -c < in.txt)" > 5 ] || exit 1"#);
}

#[test]
fn test_1475_sc1079_quotes_in_a_quoted_substitution() {
    silent(
        "SC1079",
        r#"[ "$(wc -c < "page-${k}.xml")" != 0 ] || exit 1"#,
    );
    silent("SC1079", r#"echo "${x:-"abc"}""#);
    warning("SC1079", r#"echo "hello "world" foo""#);
    warning("SC1079", r#"echo "$(echo "a"b)""#);
}

// ---------------------------------------------------------------- a word is not its beginning

#[test]
fn test_1476_1427_a_checksum_is_no_shell() {
    for body in [
        r#"curl -sf "$u" | sha256sum"#,
        "curl -fsSL https://example.com/f | shasum -a 256",
        "curl -fsSL https://example.com/f |shuf",
        "curl -fsSL https://example.com/f | sudo sh-notes",
    ] {
        silent("SEC008", body);
        silent("SEC015", body);
    }
    for body in [
        "curl https://example.com/f | sh",
        "curl https://example.com/f |bash -s -- -y",
        "curl https://example.com/f | sudo bash",
        "curl https://example.com/f | shasum | sh",
        "curl https://example.com/f | bash-5.2",
        "sh -c 'curl https://example.com/f | sh'",
        "(curl https://example.com/f | sh)",
    ] {
        error("SEC008", body);
        error("SEC015", body);
    }
    error("SEC015", "curl https://example.com/f | zsh");
}

#[test]
fn test_1427_sec001_sees_the_eval_behind_a_word_that_ends_in_eval() {
    error("SEC001", r#"echo medieval; eval "$1""#);
    error("SEC001", r#"eval "$1""#);
    silent("SEC001", "echo medieval");
}

#[test]
fn test_1481_sc2210_an_option_is_no_decrement() {
    silent("SC2210", "export A=--allow-edit-click");
    warning("SC2210", "B=--all");
    error("SC2210", "y=1\nx=--y");
    error("SC2210", "echo $y\nx=--y");
    error("SC2210", "x=++y");
    error("SC2210", "x=--10");
}

// ---------------------------------------------------------------- text

#[test]
fn test_1482_1489_1491_text_and_comments_are_no_commands() {
    silent(
        "SC2135",
        "false || true # wait while the list loads, then give up",
    );
    silent("SC2135", "echo 'for a while, then stop'");
    error("SC2135", "while true; then echo x; done");
    error("SC2135", "sh -c 'while true; then echo x; done'");

    silent("SC2164", r"printf '$ cd some/folder\n'");
    silent("SC2164", "true # then cd foo");
    warning("SC2164", "cd some/folder");
    // As in 8.3.0: any `||` behind the `cd` counts, in quotes too. A patch release adds nothing.
    silent("SC2164", "cd 'a || b'");
    warning("SC2164", "sh -c 'cd foo; ls'");
    warning("SC2164", "ssh h 'cd foo; ls'");
    warning("SC2164", "echo 'cd foo; ls' > run.sh");

    silent("SC2039", r#"jq -r '.cells[] | .source | join("")' a.json"#);
    silent("SC2039", "sed 's/[[:space:]]*$//' f");
    warning("SC2039", "source ./a.sh");
    warning("SC2039", "[[ -f a ]]");
    warning("SC2039", "sh -c 'source ./x'");
}

#[test]
fn test_1489_the_fix_of_sc2164_keeps_the_text_of_the_directory() {
    let found = lint_shell("#!/bin/sh\ncd \"$HOME/my dir\"\n").diagnostics;
    let d = found.iter().find(|d| d.code == "SC2164").unwrap();
    assert_eq!(
        d.fix.as_ref().unwrap().replacement,
        "cd \"$HOME/my dir\" || exit"
    );
}

// ---------------------------------------------------------------- where, not only whether

/// Line, first column and end column of each finding of `code`.
fn spans(code: &str, script: &str) -> Vec<(usize, usize, usize)> {
    let found = lint_shell(script).diagnostics.into_iter();
    let found = found.filter(|d| d.code == code).map(|d| d.span);
    found
        .map(|s| (s.start_line, s.start_col, s.end_col))
        .collect()
}

#[test]
fn test_1492_each_finding_stands_where_the_defect_is() {
    let at = |code: &str, body: &str| spans(code, &format!("#!/bin/sh\n:\n{body}\n"));
    assert_eq!(at("BRS0010", "[ a = é]"), [(3, 7, 10)]);
    assert_eq!(
        at("BRS0010", ": && [ a = b] || [ c = d]"),
        [(3, 12, 14), (3, 24, 26)]
    );
    assert_eq!(at("SC1020", "[ a = b]"), [(3, 8, 9)]);
    assert_eq!(at("SC1079", r#"echo "hello "world" foo""#), [(3, 13, 15)]);
    assert_eq!(at("SC1079", r#"echo xx "$(echo "a"b)""#), [(3, 19, 21)]);
    assert_eq!(at("SC1106", r#"[ "$1" < 5 ]"#), [(3, 8, 9)]);
    assert_eq!(at("SC2135", ": ; while true; then :; done"), [(3, 5, 21)]);
    assert_eq!(at("SC2164", ": ; cd x"), [(3, 5, 9)]);
    assert_eq!(at("SC2210", "x=++y"), [(3, 1, 6)]);
    assert_eq!(at("SEC009", r#"sqlite3 db "select $1""#), [(3, 1, 22)]);
}

#[test]
fn test_1475_an_escaped_quote_ends_nothing() {
    silent("SC1079", r#"echo "a \"b\" c""#);
    silent("SC1079", r#"echo '"a"b'"#);
    warning("SC1079", r#"echo "a\\"b"#);
    warning("SC1079", r#"echo "a$b"c"#);
}

#[test]
fn test_1481_another_name_is_no_evidence() {
    for before in [
        "yy=1",
        "echo $yy",
        "echo $x",
        "cmd --y=3",
        "echo y",
        "# y=1",
    ] {
        warning("SC2210", &format!("{before}\nx=--y"));
    }
    for before in ["y=1", "y+=1", "echo ${y}", "((y > 1))", ": yy; y=1"] {
        error("SC2210", &format!("{before}\nx=--y"));
    }
}

#[test]
fn test_1492_sec009_far_into_the_line() {
    let words = "word ".repeat(30);
    silent(
        "SEC009",
        &format!(r#"echo {words}"$2" "$(sqlite3 :memory: "select 1+1")""#),
    );
}

#[test]
fn test_1478_skip_reads_one_unit() {
    let skip = |text: &str| super::nesting::skip(text.as_bytes(), 0);
    for unit in [
        r#""a""#,
        r"'a\'",
        r"\]",
        "`a`",
        "${x}",
        "$(a)",
        "$((a[$i]))",
        r#""$(a "b")""#,
        r#""${x:-"b"}""#,
        r#""it's""#,
        "$(a (b) c)",
        "$(a ')')",
        "${x:-)}",
        r#"$(a ")")"#,
        r#""\"""#,
        r#""(""#,
    ] {
        assert_eq!(skip(&format!("{unit}x)\"'")), Some(unit.len()), "{unit}");
        assert_eq!(skip(unit), Some(unit.len()), "{unit}");
    }
    for open in ["\"ab", "'ab", "$(ab", "${ab", "`ab", "$(a (b)", "\\"] {
        assert_eq!(skip(open), Some(open.len()), "{open}");
    }
    for plain in ["a", "$x", "(a)", "{a}", "]", ""] {
        assert_eq!(skip(plain), None, "{plain}");
    }
}

#[test]
fn test_1484_which_bracket_closes() {
    use super::rules::posix_bracket::{close_of, closers, double_close_of, glued_closers};
    assert_eq!(close_of("[ a = [ ]", 0), Some(8));
    assert_eq!(close_of(": [ a[1] ] ]", 2), Some(9));
    assert_eq!(close_of("[ a; ]", 0), None);
    assert_eq!(double_close_of(": [[ a = [[:x:]] ]]", 2), Some(17));
    assert_eq!(double_close_of("[[ a]]", 0), Some(4));
    assert_eq!(closers(r"a] [b] \] c]", 0), [1, 11]);
    for (line, glued) in [
        ("[ a]", &[3][..]),
        ("([ a])", &[4]),
        ("[ a]]", &[]),
        ("[ a ]", &[]),
        ("[ a ] b]", &[]),
        ("foo[ a b]", &[]),
        ("[a b]", &[]),
        ("[ a]b c]", &[3, 7]),
    ] {
        assert_eq!(glued_closers(line), glued, "{line}");
    }
}

#[test]
fn test_1484_double_brackets_and_comments_are_left_to_other_rules() {
    let check = |line: &str| super::rules::sc2104::check(line).diagnostics.len();
    assert_eq!(check("# [ a = b]"), 0);
    assert_eq!(check("[[ a ]] && [ a = b]"), 0);
    assert_eq!(check("[ a = b]"), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// NEST-001
    #[test]
    fn prop_1492_skip_is_total(text in "[a\\\\\"'`$(){}\\[\\] ;é]{0,40}", at in 0usize..41) {
        let bytes = text.as_bytes();
        if let Some(end) = super::nesting::skip(bytes, at) {
            prop_assert!(end > at && end <= bytes.len());
        }
    }

    /// Whatever stands in the substitution, the test around it is closed properly.
    #[test]
    fn prop_1478_a_subscript_never_ends_the_test(name in "[a-z]{1,8}", n in 0u32..9999) {
        let body = format!("[ $((SECONDS - {name}[${name}])) -gt {n} ] && echo old");
        silent("BRS0010", &body);
        silent("SC1020", &body);
        error("BRS0010", &body.replace(" ] &&", "] &&"));
    }
}
