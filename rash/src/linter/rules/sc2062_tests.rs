use super::*;

#[test]
fn test_sc2062_unquoted_glob() {
    let code = r#"grep *.txt file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

#[test]
fn test_sc2062_bracket_expression() {
    let code = r#"grep [0-9]+ data"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

#[test]
fn test_sc2062_question_mark() {
    let code = r#"grep file?.txt data"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

#[test]
fn test_sc2062_quoted_single_ok() {
    let code = r#"grep '*.txt' file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_sc2062_quoted_double_ok() {
    let code = r#"grep "*.txt" file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_sc2062_no_special_chars_ok() {
    let code = r#"grep pattern file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_sc2062_comment_ok() {
    let code = r#"# grep *.txt file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_sc2062_with_flags() {
    let code = r#"grep -r *.log ."#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

#[test]
fn test_sc2062_pipe() {
    let code = r#"cat file | grep [ERROR]"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

#[test]
fn test_sc2062_variable_ok() {
    let code = r#"grep "$pattern" file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

// ===== Issue #125: SSH remote command strings =====

#[test]
fn test_issue_125_ssh_remote_grep_not_flagged() {
    let code = r#"ssh user@host "grep -E '^(Mem|Swap)' /proc/meminfo""#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_issue_125_ssh_with_pipe_not_flagged() {
    let code = r#"ssh user@host "df -h | grep -E '^/dev/(nvme|mmcblk)'""#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_issue_125_ssh_simple_pattern() {
    let code = r#"ssh server "grep [0-9]+ file""#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_issue_125_local_grep_still_flagged() {
    let code = r#"grep -E ^[0-9]+ file"#;
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

// ===== Issue #1512: Quoted patterns, bundled flags, ANSI-C, substs, redirs =====

#[test]
fn test_issue_1512_double_quoted_escaped_brackets_ok() {
    let code = "#!/bin/sh\nset -eu\ngrep -E \"Validating|\\[x\\]|saved at\" log.txt\n";
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0);
}

#[test]
fn test_issue_1512_quoted_patterns_with_flags_ok() {
    for code in [
        r#"grep -E '^[0-9]+' file"#,
        r#"grep -E "[x]*?" file"#,
        r#"grep -E '\[x\]|foo*bar?' file"#,
        r#"grep -i "foo\"[x]bar*" file"#,
        r#"grep -e "foo*" -e '[a-z]?' file"#,
        r#"grep "pattern" *.log"#,
        r#"grep -f patterns.txt *.log"#,
        r#"grep -e "pat" -- *.log"#,
        r#"grep -f patterns.txt -- *.log"#,
        r#"grep -iefoo *.log"#,
        r#"grep -ifpatterns.txt *.log"#,
        r#"grep -if patterns.txt *.log"#,
        r#"grep --directories skip "pat" *.log"#,
        r#"grep --binary-files=text "pat" *.log"#,
        r#"grep $'don\'t*' file"#,
        r#"grep <*.log "pat""#,
        r#"grep 2> /dev/null "pat" *.log"#,
        r#"echo "$(grep 'foo*' file)""#,
        r#"x="$(ssh host "df -h | grep [0-9]+ file")""#,
        "x=\"`grep 'foo*' file`\"",
        r#"x="$(grep "foo*" file)""#,
        r#"echo $((grep * 2))"#,
        r#"grep -${extra#*} file"#,
        r#"grep --regexp="foo*" *.log"#,
        r#"grep --file patterns.txt *.log"#,
        r#"grep --file=patterns.txt *.log"#,
        r#"grep -e -- *.log"#,
        r#"grep -f -- *.log"#,
        r#"grep \* file"#,
        r#"grep \[x\] file"#,
        r#"grep --file="$patterns" *.log"#,
        r#"grep --file=$(mktemp) *.log"#,
        r#"grep --regexp="$pat" *.log"#,
        r#"grep -e"$pat" *.log"#,
        r#"grep -f"$patterns" *.log"#,
        r#"grep "--" -e *.log"#,
        r#"grep "--file=$patterns" *.log"#,
        r#"grep "--regexp=$pat" *.log"#,
        r#"grep "-e$pat" *.log"#,
        r#"grep "-f$patterns" *.log"#,
        r#"grep -'e'"$pat" *.log"#,
        r#"grep "$prefix"-foo *.log"#,
    ] {
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "Quoted/safe grep should not trigger SC2062: {code}"
        );
    }
}

#[test]
fn test_issue_1512_unquoted_patterns_still_flagged() {
    for code in [
        r#"grep [a-z] file"#,
        r#"grep -E foo* file"#,
        r#"grep -E foo[x]bar file"#,
        r#"grep -e "ok*" -e bad* file"#,
        r#"grep -- [a-z]* file"#,
        r#"grep -E "a"[x] file"#,
        r#"x=$(grep -i foo* 'a file')"#,
        r#"x="$(grep -i foo* 'a file')""#,
        "x=\"`grep foo* file`\"",
        r#"grep -nA 2 foo* file"#,
        r#"grep -iFe[a-z]* file"#,
        r#"grep -ie foo* file"#,
        r#"if grep [a-z]* file; then echo ok; fi"#,
        r#"LC_ALL=C grep [a-z]* file"#,
        r#"sudo grep [a-z]* file"#,
        r#"command -p grep [a-z]* file"#,
        r#"<in.txt grep [a-z]*"#,
        r#"grep $'it\'s' file; grep [a-z]* file2"#,
        r#"grep 2>/dev/null foo* file"#,
        r#"grep &>/dev/null foo* file"#,
        r#"grep 2>&1 foo* file"#,
        r#"grep >&2 foo* file"#,
        r#"grep <&3 foo* file"#,
        r#"grep >|/dev/null foo* file"#,
        r#"2>&1 grep [a-z]* file"#,
        "grep << EOF foo*\nhello\nEOF\n",
        "grep <<- EOF foo*\n\thello\nEOF\n",
        "<< EOF grep foo*\nhello\nEOF\n",
        "<<< input grep foo*\n",
        "x=\"$(grep -e \"ok*\" -e bad* file)\"",
        "x=\"$(echo 'a)' && grep foo* file)\"",
        r#"grep --context 2 foo* file"#,
        r#"grep --after-context 2 foo* file"#,
        r#"grep --group-separator '---' foo* file"#,
        r#"grep --regexp foo* file"#,
        r#"grep --regexp=foo* file"#,
        r#"grep -$flags foo* file"#,
        r#"grep "-E" foo* file"#,
        r#"grep -'e' foo* file"#,
        r#"grep -e "ok*" file.txt -e bad*"#,
        r#"grep -f patterns.txt file.txt --regexp=bad*"#,
        r#"grep \\* file"#,
        r#"grep foo$(echo bar)* file"#,
        r#"grep --regexp=$pat* file"#,
        r#"grep --regexp="$pat"* file"#,
        r#"grep -e$pat* file"#,
        r#"grep -ie$pat* file"#,
        r#"grep "-$flags" foo* file"#,
        r#"grep "--" [a-z]* file"#,
        r#"grep -"\a"e* file"#,
        r#"grep -"\e"* file"#,
        r#"grep "--regexp=$pat"* file"#,
        r#"grep "-e$pat"* file"#,
        r#"grep -'e'$pat* file"#,
        r#"grep "$prefix"-* file"#,
        r#"grep ${prefix}-* file"#,
        "grep -\\\ne* file",
    ] {
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "Unquoted pattern should trigger SC2062: {code}"
        );
    }
}

#[test]
fn test_issue_1512_utf8_unclosed_subst_no_panic() {
    let _ = check("out=\"$(grep foo* bar # café\n)\"");
    let _ = check("x=\"$(é");
}

#[test]
fn test_issue_1512_exact_diagnostic_spans() {
    let single = check("grep -E foo* file");
    assert_eq!(single.diagnostics.len(), 1);
    assert_eq!(single.diagnostics[0].span, Span::new(1, 1, 1, 13));

    let multi = check("#!/bin/sh\necho ok\ngrep [a-z] file\n");
    assert_eq!(multi.diagnostics.len(), 1);
    assert_eq!(multi.diagnostics[0].span, Span::new(3, 1, 3, 11));

    let subst = check("x=\"$(grep -i foo* file)\"");
    assert_eq!(subst.diagnostics.len(), 1);
    assert_eq!(subst.diagnostics[0].span, Span::new(1, 6, 1, 18));

    let utf8 = check("echo café; grep [a-z]* file");
    assert_eq!(utf8.diagnostics.len(), 1);
    assert_eq!(utf8.diagnostics[0].span, Span::new(1, 13, 1, 24));
}
