use super::*;

#[test]
fn test_collect_heredocs_parses_quoted_and_dash_delimiters() {
    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs("cat <<-'EOF' && cat << \"END\"", &mut open, true, &mut out);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out[0],
        HereDoc {
            delimiter: "EOF".to_string(),
            strip_tabs: true
        }
    );
    assert_eq!(
        out[1],
        HereDoc {
            delimiter: "END".to_string(),
            strip_tabs: false
        }
    );
}

#[test]
fn test_collect_heredocs_ignores_here_strings_and_quotes() {
    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs(
        "cat <<<EOF; echo '<<NOPE' # <<COM",
        &mut open,
        true,
        &mut out,
    );
    assert!(out.is_empty());
}

#[test]
fn test_collect_heredocs_midword_hash_and_backticks_and_arithmetic() {
    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs("cat <<EOF#1 && cat <<END", &mut open, true, &mut out);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].delimiter, "EOF#1");
    assert_eq!(out[1].delimiter, "END");

    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs("x=`cat <<EOF` && cat <<END", &mut open, true, &mut out);
    assert!(open.is_empty());
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].delimiter, "EOF");
    assert_eq!(out[1].delimiter, "END");

    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs(
        "echo $((1 << 2)) && (( x << 1 ))",
        &mut open,
        true,
        &mut out,
    );
    assert!(open.is_empty());
    assert!(out.is_empty());
}

#[test]
fn test_heredoc_subshell_double_quote_backslash_empty_and_backtick_comment() {
    let mut open = Vec::new();
    let mut out = VecDeque::new();
    collect_heredocs("$( (cat <<EOF) )", &mut open, true, &mut out);
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("EOF".into()));

    collect_heredocs(r#"cat <<"E\OF""#, &mut open, true, &mut out);
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some(r"E\OF".into()));

    collect_heredocs("cat <<''", &mut open, true, &mut out);
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some(String::new()));

    collect_heredocs("echo `echo hi # c`; cat <<END", &mut open, true, &mut out);
    assert!(open.is_empty());
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("END".into()));

    collect_heredocs(r#"echo "`cat <<\"EOF\"`""#, &mut open, true, &mut out);
    assert!(open.is_empty());
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("EOF".into()));

    collect_heredocs(
        r#"echo "`cat <<\"EOF 1\"`" && cat <<END"#,
        &mut open,
        true,
        &mut out,
    );
    assert!(open.is_empty());
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("EOF 1".into()));
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("END".into()));

    collect_heredocs("cat <<E\\\nOF", &mut open, true, &mut out);
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("EOF".into()));

    collect_heredocs("cat <<\\\n", &mut open, true, &mut out);
    assert!(out.is_empty());

    collect_heredocs(
        r#"echo "`echo $(cat <<\"EOF 1\")`" && cat <<END"#,
        &mut open,
        true,
        &mut out,
    );
    assert!(open.is_empty());
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("EOF 1".into()));
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("END".into()));

    collect_heredocs(r#"echo "`cat <<'a\"b'`""#, &mut open, true, &mut out);
    assert!(open.is_empty());
    assert_eq!(out.pop_front().map(|h| h.delimiter), Some("a\"b".into()));

    for (line, expected) in [
        (r#"x=`cat <<'a\$b'`"#, "a$b"),
        (r#"x=`cat <<'a\`b'`"#, "a`b"),
        (r#"x="`cat <<'a\$b'`""#, "a$b"),
        (r#"x=`echo $(cat <<'a\$b')`"#, "a$b"),
        (r#"x=`echo $(cat <<'a\`b')`"#, "a`b"),
        (r#"x=`cat <<'a\"b'`"#, r#"a\"b"#),
        (r#"cat <<'a\$b'"#, r#"a\$b"#),
    ] {
        collect_heredocs(line, &mut open, true, &mut out);
        assert!(open.is_empty(), "unclosed open for {line}");
        assert_eq!(
            out.pop_front().map(|h| h.delimiter),
            Some(expected.into()),
            "wrong delimiter for {line}"
        );
    }
}
