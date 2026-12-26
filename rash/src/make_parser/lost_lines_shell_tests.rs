use super::*;

#[test]
fn test_ends_in_non_shell_comment_basic_and_quotes() {
    assert!(ends_in_non_shell_comment("print('hi') # note"));
    assert!(!ends_in_non_shell_comment("print('a # b')"));
    assert!(!ends_in_non_shell_comment("print(\"a # b\")"));
    assert!(ends_in_non_shell_comment("@print('`foo') # comment"));
    assert!(ends_in_non_shell_comment("print('$(x)') # comment"));
    assert!(ends_in_non_shell_comment("print('${x}') # comment"));
}

#[test]
fn test_ends_in_non_shell_comment_python_triple_quotes() {
    assert!(ends_in_non_shell_comment(r#"x = """a"b""" # note"#));
    assert!(ends_in_non_shell_comment("x = '''a'b''' # note"));
    assert!(!ends_in_non_shell_comment(r#"x = """open # not comment"#));
    assert!(!ends_in_non_shell_comment("x = '''open # not comment"));
    assert!(!ends_in_non_shell_comment(
        r#"x = """escaped \"\"\" still open # not comment"#
    ));
}

#[test]
fn test_ends_in_non_shell_comment_perl_escaped_quotes_outside_strings() {
    assert!(ends_in_non_shell_comment(
        r#"@my $$s = "x"; $$s =~ s/\"//g; # strip quotes"#
    ));
    assert!(ends_in_non_shell_comment(
        r#"$$s =~ tr/\'//d; # strip single"#
    ));
    assert!(ends_in_non_shell_comment(
        r#"x = "a\\"; # after escaped bs"#
    ));
}

#[test]
fn test_state_at_the_end_and_is_whole() {
    assert_eq!(state_at_the_end("echo hi"), State::Command);
    assert!(is_whole("echo hi"));
    assert_eq!(state_at_the_end("echo 'open"), State::Quoted('\''));
    assert!(!is_whole("echo 'open"));
    assert_eq!(state_at_the_end("echo \"open"), State::Quoted('"'));
    assert_eq!(state_at_the_end("echo $'open"), State::Quoted('$'));
    assert_eq!(state_at_the_end("echo $(foo"), State::Nested);
    assert_eq!(state_at_the_end("echo hi # comment"), State::Comment);
    assert_eq!(state_at_the_end("echo hi#notcomment"), State::Command);
}

#[test]
fn test_one_word() {
    assert!(one_word("foo", "bar"));
    assert!(!one_word("foo ", "bar"));
    assert!(!one_word("foo;", "bar"));
    assert!(!one_word("foo", " bar"));
}

#[test]
fn test_state_at_the_end_escaped_metacharacters_do_not_leak() {
    assert_eq!(state_at_the_end(r#"echo "\${foo""#), State::Command);
    assert_eq!(state_at_the_end(r#"echo "\$(foo""#), State::Command);
    assert_eq!(state_at_the_end(r"echo \${foo"), State::Command);
    assert_eq!(state_at_the_end(r"echo \$'foo\'"), State::Command);
    assert_eq!(state_at_the_end(r"echo \ #hi"), State::Command);
    assert_eq!(state_at_the_end(r"echo \;#hi"), State::Command);
}

#[test]
fn test_state_at_the_end_arithmetic_double_parens() {
    assert_eq!(state_at_the_end("((x = 1)"), State::Nested);
    assert_eq!(state_at_the_end("((x = 1))"), State::Command);
    assert_eq!(state_at_the_end("(( (1) )"), State::Nested);
    assert_eq!(state_at_the_end("(( (1) ))"), State::Command);
    assert_eq!(state_at_the_end("((1 + 2) + (3"), State::Nested);
    assert_eq!(state_at_the_end("echo $((1 + 2))"), State::Command);
    assert_eq!(state_at_the_end("echo $((1 + 2)"), State::Nested);
}

#[test]
fn test_state_at_the_end_hash_after_substitution_is_not_comment() {
    assert_eq!(
        state_at_the_end("curl https://example.com/$(PAGE)#section"),
        State::Command
    );
    assert_eq!(state_at_the_end("echo $(cmd)#suffix"), State::Command);
    assert_eq!(state_at_the_end("echo $((1 + 2))#tag"), State::Command);
    assert_eq!(
        state_at_the_end("echo $(FOO)#bar 'open"),
        State::Quoted('\'')
    );
}

#[test]
fn test_state_at_the_end_subshell_in_subst_and_line_continuation_and_redirects() {
    assert_eq!(state_at_the_end("echo $( (echo hi)#)"), State::Comment);
    assert_eq!(state_at_the_end("echo $( (echo hi)#')"), State::Comment);
    assert_eq!(state_at_the_end("echo $( ((x=1))#)"), State::Comment);
    assert_eq!(state_at_the_end("echo hi \\\n# comment"), State::Comment);
    assert_eq!(state_at_the_end("echo hi \\\n# 'unclosed"), State::Comment);
    assert_eq!(state_at_the_end("echo $\\\n(foo"), State::Nested);
    assert_eq!(state_at_the_end("echo hi >#comment"), State::Comment);
    assert_eq!(
        state_at_the_end(r#"echo "`echo \"don't\"`""#),
        State::Command
    );
    assert_eq!(
        state_at_the_end(r#"echo "`echo \"a # b\"`""#),
        State::Command
    );
    assert_eq!(state_at_the_end("echo `echo a # comment`"), State::Command);
    assert_eq!(
        state_at_the_end(r#"echo "`echo a # comment`""#),
        State::Command
    );
    assert_eq!(
        state_at_the_end("echo `echo a # comment` && echo 'open"),
        State::Quoted('\'')
    );
    assert_eq!(
        state_at_the_end(r#"echo "$(echo `echo \"`)""#),
        State::Command
    );
    assert_eq!(state_at_the_end("echo \u{00a0}#notcomment"), State::Command);
}

#[test]
fn test_one_word_keeps_split_multi_char_operators_joined() {
    assert!(one_word("true &", "& echo ok"));
    assert!(one_word("false |", "| echo ok"));
    assert!(one_word("echo hi;", "; esac"));
    assert!(one_word("echo $(", "(1+2))"));
    assert!(one_word("((x=1)", ")"));
    assert!(one_word("echo $", "(foo)"));
    assert!(one_word("cat <<", "-EOF"));
    assert!(one_word("echo hi 2", ">/dev/null"));
    assert!(one_word("cat 0", "<file"));
    assert!(one_word("echo $(foo)", "bar"));
    assert!(one_word("curl https://example.com/$(PAGE)", "#section"));
    assert!(one_word("echo \u{00a0}", "bar"));
    assert!(one_word("echo hi >", "&2"));
    assert!(one_word("cat <", "&0"));
    assert!(one_word("echo hi >", "|out"));
    assert!(one_word("echo hi >", ">out"));
    assert!(one_word("cat <", "<EOF"));
    assert!(!one_word("echo hi >", "out"));
    assert!(one_word("@2", ">/dev/null"));
    assert!(one_word(" -+2", ">&1"));
    assert!(one_word("arr=", "(a b)"));
    assert!(one_word(r"echo a\;", "b"));
    assert!(!one_word(r"echo a\\;", "b"));
    assert!(one_word("echo a\\\t", "b"));
    assert!(!one_word("cat <<<", "-foo"));
    assert!(one_word("(echo err >&2)2", ">/dev/null"));
    assert!(one_word("case $x in a)2", ">/dev/null"));
}

#[test]
fn test_state_at_the_end_backtick_comments() {
    assert_eq!(state_at_the_end("echo `# comment"), State::Comment);
    assert_eq!(state_at_the_end("echo `# don't`"), State::Command);
    assert_eq!(state_at_the_end(r#"echo "`# don't`""#), State::Command);
    assert_eq!(state_at_the_end("echo `cmd`#tag"), State::Command);
}
