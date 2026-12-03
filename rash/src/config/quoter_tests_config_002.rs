use super::*;

#[test]
fn test_config_002_detect_simple_unquoted_var() {
    // ARRANGE
    let line = "export PROJECT_DIR=$HOME/my projects";

    // ACT
    let variables = analyze_unquoted_variables(line);

    // ASSERT
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0].variable, "$HOME");
    assert_eq!(variables[0].line, 1);
}

#[test]
fn test_config_002_detect_unquoted_in_cd() {
    // ARRANGE
    let source = "cd $PROJECT_DIR";

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0].variable, "$PROJECT_DIR");
}

#[test]
fn test_config_002_ignore_already_quoted() {
    // ARRANGE
    let source = r#"export DIR="${HOME}/projects""#;

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    assert_eq!(
        variables.len(),
        0,
        "Should not flag already quoted variables"
    );
}

#[test]
fn test_config_002_ignore_comments() {
    // ARRANGE
    let source = "# export DIR=$HOME/projects";

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    assert_eq!(variables.len(), 0, "Should ignore variables in comments");
}

#[test]
fn test_config_002_detect_multiple_on_same_line() {
    // ARRANGE
    let source = "cp $SOURCE $DEST";

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    assert_eq!(variables.len(), 2);
    assert_eq!(variables[0].variable, "$SOURCE");
    assert_eq!(variables[1].variable, "$DEST");
}

#[test]
fn test_config_002_detect_command_substitution() {
    // ARRANGE
    let source = "FILES=$(ls *.txt)";

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    // Note: This test is about the variable assignment, not the command substitution
    // The value side should be quoted: FILES="$(ls *.txt)"
    assert_eq!(
        variables.len(),
        0,
        "Command substitution on RHS is OK in assignment"
    );
}

#[test]
fn test_config_002_generate_issues() {
    // ARRANGE
    let source = r#"export PROJECT_DIR=$HOME/my projects
cd $PROJECT_DIR"#;

    let variables = analyze_unquoted_variables(source);

    // ACT
    let issues = detect_unquoted_variables(&variables);

    // ASSERT
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].rule_id, "CONFIG-002");
    assert_eq!(issues[0].severity, Severity::Warning);
    assert!(issues[0].message.contains("word splitting"));
}

#[test]
fn test_config_002_quote_simple_variable() {
    // ARRANGE
    let source = "export DIR=$HOME/projects";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, r#"export DIR="${HOME}/projects""#);
}

#[test]
fn test_config_002_quote_multiple_variables() {
    // ARRANGE
    let source = "cp $SOURCE $DEST";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, r#"cp "${SOURCE}" "${DEST}""#);
}

#[test]
fn test_config_002_preserve_already_quoted() {
    // ARRANGE
    let source = r#"export DIR="${HOME}/projects"
echo "Hello $USER""#;

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, source, "Should not change already quoted variables");
}

#[test]
fn test_config_002_preserve_comments() {
    // ARRANGE
    let source = r#"# My config
export DIR=$HOME/projects
# End"#;

    let expected = r#"# My config
export DIR="${HOME}/projects"
# End"#;

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, expected);
}

#[test]
fn test_config_002_handle_braced_variables() {
    // ARRANGE
    let source = "export DIR=${HOME}/projects";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, r#"export DIR="${HOME}/projects""#);
}

#[test]
fn test_config_002_real_world_example() {
    // ARRANGE
    let source = r#"export PROJECT_DIR=$HOME/my projects
export BACKUP_DIR=$HOME/backups
cd $PROJECT_DIR
cp $PROJECT_DIR/file.txt $BACKUP_DIR/"#;

    // Note: Currently quotes each variable individually (safe but verbose)
    // TODO v7.1: Optimize to quote entire arguments
    let expected = r#"export PROJECT_DIR="${HOME}/my projects"
export BACKUP_DIR="${HOME}/backups"
cd "${PROJECT_DIR}"
cp "${PROJECT_DIR}"/file.txt "${BACKUP_DIR}"/"#;

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, expected);
}

#[test]
fn test_config_002_idempotent() {
    // ARRANGE
    let source = "export DIR=$HOME/projects";

    // ACT
    let quoted_once = quote_variables(source);
    let quoted_twice = quote_variables(&quoted_once);

    // ASSERT
    assert_eq!(quoted_once, quoted_twice, "Quoting should be idempotent");
}

#[test]
fn test_config_002_debug_add_braces() {
    // Test the add_braces_to_variables function directly
    let input = "$HOME/projects";
    let result = add_braces_to_variables(input);
    assert_eq!(
        result, "${HOME}/projects",
        "add_braces_to_variables should convert $HOME to ${{HOME}}"
    );
}

#[test]
fn test_config_002_debug_quote_assignment() {
    // Test quote_assignment_line directly
    let input = "export DIR=$HOME/projects";
    let result = quote_assignment_line(input);
    println!("Input: {}", input);
    println!("Result: {}", result);
    assert_eq!(result, r#"export DIR="${HOME}/projects""#);
}

#[test]
fn test_config_002_empty_input() {
    // ARRANGE
    let source = "";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, "");
}

#[test]
fn test_config_002_no_variables() {
    // ARRANGE
    let source = r#"export EDITOR="vim"
alias ll='ls -la'"#;

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, source, "Should not change lines without variables");
}

#[test]
fn test_config_002_test_bracket_is_not_assignment() {
    // ARRANGE: a test command containing '=' is not an assignment (#768)
    let source = "[ $a = b ] && echo yes";

    // ACT
    let result = quote_variables(source);

    // ASSERT: quoted as a command, the test stays valid shell
    assert_eq!(result, r#"[ "${a}" = b ] && echo yes"#);
}

#[test]
fn test_config_002_keeps_default_expansion() {
    // ARRANGE: a ${NAME:-word} operator form must not be split by a quote (#769)
    let source = "echo ${NAME:-world}";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, source, "default expansion must be left unchanged");
}

#[test]
fn test_config_002_reports_variable_after_arithmetic() {
    // ARRANGE: the arithmetic span is $((1+1)); $USER is outside it and unquoted
    let line = "echo $((1+1)) $USER";

    // ACT
    let variables = analyze_unquoted_variables(line);

    // ASSERT: #770 skipped every variable on a line containing "((", so $USER was lost
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0].variable, "$USER");
}

#[test]
fn test_config_002_skips_quoted_heredoc_body() {
    // ARRANGE: a quoted delimiter means the body is literal text, not shell expansion (#766)
    let source = "cat <<'XX'\n$literal here\nXX";

    // ACT
    let result = quote_variables(source);

    // ASSERT
    assert_eq!(result, source, "quoted heredoc body must stay literal");
    assert!(analyze_unquoted_variables(source).is_empty());
}

#[test]
fn test_config_002_unquoted_heredoc_body_is_still_checked() {
    // ARRANGE: an unquoted delimiter expands variables, so the body line is still reported (#766)
    let source = "cat <<XX\n$literal here\nXX";

    // ACT
    let variables = analyze_unquoted_variables(source);

    // ASSERT
    assert_eq!(variables.len(), 1);
    assert_eq!(variables[0].line, 2);
}

#[test]
fn test_config_002_unquoted_heredoc_apostrophe_does_not_hide_expansion() {
    // An apostrophe in an unquoted heredoc body is plain text, not a quote: $HOME is still
    // reported on the body line, as it was before the quote scan (#766 follow-up).
    let source = "cat <<XX\ndon't $HOME\nXX";
    let variables = analyze_unquoted_variables(source);
    assert_eq!(variables.len(), 1, "{variables:?}");
    assert_eq!(variables[0].line, 2);
    assert_eq!(variables[0].variable, "$HOME");
}

#[test]
fn test_config_002_unquoted_heredoc_body_double_quoted_expansion_is_not_reported() {
    // A quoted expansion in an unquoted heredoc body is already quoted, as it is in code (#766).
    // Red before the fix: the body path reported every match (#957 review).
    let source = "cat <<XX\nexport PATH=\"$HOME/bin\"\nXX";
    assert!(analyze_unquoted_variables(source).is_empty());
}

#[test]
fn test_config_002_unquoted_heredoc_body_apostrophe_and_double_quoted_is_not_reported() {
    // An apostrophe is plain text on a body line, so the quoted $HOME after it is not reported.
    // Red before the fix: every match was reported.
    let source = "cat <<XX\ndon't \"$HOME\"\nXX";
    assert!(analyze_unquoted_variables(source).is_empty());
}

#[test]
fn test_config_002_unquoted_heredoc_body_apostrophe_bare_expansion_is_reported() {
    // An apostrophe does not hide a bare expansion on a body line.
    let source = "cat <<XX\ndon't $HOME\nXX";
    let variables = analyze_unquoted_variables(source);
    assert_eq!(variables.len(), 1, "{variables:?}");
    assert_eq!(variables[0].line, 2);
}

#[test]
fn test_config_002_unquoted_heredoc_body_arithmetic_is_not_reported() {
    // `$((x))` on a body line is arithmetic, the same answer the code path gives (#770).
    // Green by reading before and after: the variable pattern does not match `$(`.
    let source = "cat <<XX\n$((x))\nXX";
    assert!(analyze_unquoted_variables(source).is_empty());
}

#[test]
fn test_config_002_heredoc_delimiter_with_dash_is_read_whole() {
    // The delimiter is the whole word up to whitespace or an operator, so END-OF closes the
    // body; line 4 is code again and its quoted $B is not reported. Red before the fix: the
    // word was read as END, the end line never matched, and both $A and $B were reported.
    let source = "cat <<END-OF\n$A\nEND-OF\necho \"$B\"";
    let variables = analyze_unquoted_variables(source);
    assert_eq!(variables.len(), 1, "{variables:?}");
    assert_eq!(variables[0].line, 2);
    assert_eq!(variables[0].variable, "$A");
}

#[test]
fn test_config_002_shift_in_arithmetic_does_not_open_heredoc() {
    // `<<` inside `$((...))` is a shift, not a heredoc, so the next line is not a body
    // and its $HOME is reported as code.
    let source = "A=$((1<<2))\necho $HOME";
    let variables = analyze_unquoted_variables(source);
    assert_eq!(variables.len(), 1, "{variables:?}");
    assert_eq!(variables[0].line, 2);
}

#[test]
fn test_config_002_skips_single_quotes_and_comments() {
    // A `$` inside single quotes is literal text, and a `$` after an unquoted
    // `#` is in a trailing comment. Neither is an expansion to quote (#765).
    assert!(analyze_unquoted_variables("echo '$x'").is_empty());
    assert!(analyze_unquoted_variables("true # $X").is_empty());
    assert_eq!(quote_variables("echo '$x'"), "echo '$x'");
    assert_eq!(quote_variables("true # $X"), "true # $X");
}

#[test]
fn test_config_002_escaped_single_quote_does_not_open_quoting() {
    // `\'` outside single quotes is one escaped character: the quote does not
    // start a literal run, so $HOME is still an unquoted expansion (#765).
    let line = r#"echo it\'s $HOME"#;
    let vars = analyze_unquoted_variables(line);
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(vars[0].variable, "$HOME");
    assert_eq!(quote_variables(line), r#"echo it\'s "${HOME}""#);
}

#[test]
fn test_config_002_escaped_hash_starts_no_comment() {
    // `\#` is an escaped character, not a comment start, so $X is reported.
    let line = r#"echo \# $X"#;
    let vars = analyze_unquoted_variables(line);
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(vars[0].variable, "$X");
    assert_eq!(quote_variables(line), r#"echo \# "${X}""#);
}

#[test]
fn test_config_002_escaped_double_quote_stays_inside_double_quotes() {
    // `\"` does not end the double-quoted string, so $x is still inside it.
    let line = r#"echo "a \" $x""#;
    assert!(analyze_unquoted_variables(line).is_empty());
    assert_eq!(quote_variables(line), line);
}

#[test]
fn test_config_002_backslash_is_literal_inside_single_quotes() {
    // Inside single quotes `\` is ordinary text, so the `'` after it closes the
    // literal run and $Y is an unquoted expansion.
    let line = r#"echo 'a\' $Y"#;
    let vars = analyze_unquoted_variables(line);
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(vars[0].variable, "$Y");
    assert_eq!(quote_variables(line), r#"echo 'a\' "${Y}""#);
}

#[test]
fn test_config_002_double_quote_inside_single_quotes_does_not_quote_the_variable() {
    // A `"` inside single quotes is literal text: it opens no double-quoted string,
    // so $Z after the closing quote is unquoted and reported (#765).
    let line = r#"echo '"' $Z"#;
    let vars = analyze_unquoted_variables(line);
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(vars[0].variable, "$Z");
    assert_eq!(quote_variables(line), r#"echo '"' "${Z}""#);
}

#[test]
fn test_config_002_assignment_keeps_comment_and_separator() {
    // ARRANGE: a trailing comment or a second command must never move inside the new quotes (#767)
    // ACT
    let comment = quote_assignment_line("DIR=$HOME # keep");
    let separator = quote_assignment_line("A=$B; C=$D");
    let amp = quote_assignment_line("A=$B & C=$D");

    // ASSERT: the line is returned unchanged, so nothing is wrapped in quotes
    assert_eq!(comment, "DIR=$HOME # keep");
    assert_eq!(separator, "A=$B; C=$D");
    assert_eq!(amp, "A=$B & C=$D");
}

#[test]
fn test_config_002_assignment_single_word_still_quoted() {
    // ARRANGE: a single-word value keeps the quoting it had before (#767 control)
    // ACT
    let result = quote_assignment_line("DIR=$HOME/projects");

    // ASSERT
    assert_eq!(result, r#"DIR="${HOME}/projects""#);
}

#[test]
fn test_config_002_assignment_separator_inside_substitution_is_wrapped() {
    // A `;` or `&` inside `$(...)` or `$((...))` is not a command separator, so the
    // value is wrapped as it was before #955: the expected strings are what the
    // pre-#955 quote_assignment_line produced for these lines (#767 follow-up).
    assert_eq!(
        quote_assignment_line("OUT=$(cd $DIR; ls)"),
        r#"OUT="$(cd ${DIR}; ls)""#
    );
    assert_eq!(quote_assignment_line("A=$((x & 1))"), r#"A="$((x & 1))""#);
}

#[test]
fn test_config_002_assignment_separator_inside_backticks_is_wrapped() {
    // A `;` inside a backtick substitution is part of the substitution.
    assert_eq!(
        quote_assignment_line("A=`echo $X; ls`"),
        r#"A="`echo ${X}; ls`""#
    );
}

#[test]
fn test_config_002_assignment_separator_after_closed_substitution_is_kept() {
    // A `;` after a closed `$(...)` is at depth 0, so the line is left unchanged.
    assert_eq!(quote_assignment_line("A=$(f); B=$C"), "A=$(f); B=$C");
}

#[test]
fn test_config_002_assignment_unquoted_pipe_is_kept() {
    // An unquoted pipe at depth 0 is a separator, like `;`: the line is left unchanged.
    assert_eq!(quote_assignment_line("A=$B | cat"), "A=$B | cat");
}

#[test]
fn test_config_002_assignment_hash_at_value_start_is_not_a_comment() {
    // `#` right after `=` is part of the word, not a trailing comment (unchanged behaviour).
    assert_eq!(quote_assignment_line("A=#$B"), r##"A="#${B}""##);
}

#[test]
fn test_config_002_assignment_double_quoted_paren_keeps_second_command() {
    // A `(` inside double quotes is text, so it must not open a substitution span. The `;`
    // after the closed substitution is then top-level and the line is left unchanged (#767).
    let line = r##"X=$(echo "("); touch "$T""##;
    assert_eq!(quote_assignment_line(line), line);
}

#[test]
fn test_config_002_assignment_quoted_separator_in_substitution_is_kept() {
    // A `;` inside double quotes is text, but the `;` after the closed quote is top-level,
    // so the line is left unchanged (#767).
    let line = r#"X="$(a; b)" ; c"#;
    assert_eq!(quote_assignment_line(line), line);
}

#[test]
fn test_config_002_assignment_nested_quoted_substitution_is_wrapped() {
    // A `$(...)` inside double quotes inside a substitution is still one value: it is wrapped.
    assert_eq!(
        quote_assignment_line(r#"X=$(echo "$(date)")"#),
        r#"X="$(echo "$(date)")""#
    );
}

#[test]
fn test_974_brace_parens_do_not_open_substitution_span() {
    // `${x%(}` has a parenthesis inside a parameter expansion. It is not a
    // substitution, so the `)` after `}` closes `$(`, and `; echo RAN` is top level.
    // With a top-level separator the line is left unchanged, so `echo RAN` still runs.
    let line = "A=$V$(echo ${x%(}); echo RAN";
    assert_eq!(quote_variables(line), line);
}

#[test]
fn test_974_bare_brace_inside_param_does_not_nest() {
    // A bare `{` inside `${...}` is text: `}` closes the parameter, so `)` closes `$(`
    // and `; echo RAN` stays top level. The line is left unchanged.
    let line = "A=$V$(echo ${x:-{}); echo RAN";
    assert_eq!(quote_variables(line), line);
}

#[test]
fn test_974_unclosed_param_inside_substitution_recovers_at_paren() {
    // An unclosed `${` inside `$(` must not hide the `)` that closes the substitution.
    let line = "A=$V$(echo $${); echo RAN";
    assert_eq!(quote_variables(line), line);
}

// #962 regression coverage: separators inside $(...), $((...)) and backticks are not top-level.
#[test]
fn test_962_separator_inside_command_substitution_is_quoted() {
    let source = "OUT=$(cd $DIR; ls)";
    assert_eq!(quote_variables(source), r#"OUT="$(cd ${DIR}; ls)""#);
}

#[test]
fn test_962_separator_inside_backticks_is_quoted() {
    let source = "OUT=`cd $DIR; ls`";
    assert_eq!(quote_variables(source), r#"OUT="`cd ${DIR}; ls`""#);
}

#[test]
fn test_962_ampersand_inside_arithmetic_is_not_a_separator() {
    let source = "A=$B$((x & 1))";
    assert_eq!(quote_variables(source), r#"A="${B}$((x & 1))""#);
}

#[test]
fn test_962_top_level_semicolon_after_arithmetic_still_separates() {
    let source = "A=$((x & 1)); B=$C";
    assert_eq!(quote_variables(source), source);
}

#[test]
fn test_962_top_level_pipe_still_separates() {
    let source = "A=$B | cat";
    assert_eq!(quote_variables(source), source);
}
