use super::*;

#[test]
fn test_sc2086_basic_detection() {
    let bash_code = r#"
#!/bin/bash
FILES=$1
ls $FILES
"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should detect one unquoted variable"
    );
    assert_eq!(result.diagnostics[0].code, "SC2086");
    assert!(result.diagnostics[0].message.contains("Double quote"));
    assert!(result.diagnostics[0].message.contains("$FILES"));
}

#[test]
fn test_sc2086_autofix() {
    let bash_code = "ls $FILES";
    let result = check(bash_code);

    assert_eq!(result.diagnostics.len(), 1);
    assert!(result.diagnostics[0].fix.is_some());
    assert_eq!(
        result.diagnostics[0].fix.as_ref().unwrap().replacement,
        "\"$FILES\""
    );
}

#[test]
fn test_sc2086_no_false_positive_arithmetic() {
    let bash_code = "result=$(( $x + $y ))";
    let result = check(bash_code);

    // Should NOT trigger SC2086 in arithmetic context
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Should not trigger in arithmetic context"
    );
}

#[test]
fn test_sc2086_multiple_violations() {
    let bash_code = r#"
rm -rf $DIR
cat $FILE1 $FILE2
"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        3,
        "Should detect three unquoted variables"
    );

    let codes: Vec<&str> = result.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, vec!["SC2086", "SC2086", "SC2086"]);
}

#[test]
fn test_sc2086_braced_variables() {
    let bash_code = r#"echo ${VAR}"#;
    let result = check(bash_code);

    assert_eq!(result.diagnostics.len(), 1);
    assert!(result.diagnostics[0].message.contains("${VAR}"));
}

#[test]
fn test_sc2086_skip_comments() {
    let bash_code = r#"
# This is a comment with $VAR
echo $ACTUAL
"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should only detect variable in echo, not comment"
    );
    assert!(result.diagnostics[0].message.contains("$ACTUAL"));
}

#[test]
fn test_sc2086_skip_quoted() {
    let bash_code = r#"echo "$VAR""#;
    let result = check(bash_code);

    // Should NOT trigger - already quoted
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Should not trigger on already-quoted variables"
    );
}

#[test]
fn test_sc2086_skip_braced_in_quoted_string() {
    // Issue #1: Variables inside quoted strings should not be flagged
    let bash_code = r#"echo "${VAR1}text${VAR2}""#;
    let result = check(bash_code);

    // Should NOT trigger - variables are inside quoted string
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Should not trigger on variables inside quoted strings. Found: {:?}",
        result
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_sc2086_skip_color_codes_in_quotes() {
    // Issue #1: Real-world case with color codes
    let bash_code = r#"echo -e "${BLUE}text${NC}""#;
    let result = check(bash_code);

    // Should NOT trigger - variables are inside quoted string
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Should not trigger on color codes in quoted strings. Found: {:?}",
        result
            .diagnostics
            .iter()
            .map(|d| &d.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_sc2086_mixed_quoted_unquoted() {
    let bash_code = r#"
echo "$VAR1"
echo $VAR2
echo "$VAR3"
"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should only detect unquoted $VAR2"
    );
    assert!(result.diagnostics[0].message.contains("$VAR2"));
}

#[test]
fn test_sc2086_severity() {
    let bash_code = "ls $FILES";
    let result = check(bash_code);

    assert_eq!(result.diagnostics[0].severity, Severity::Warning);
}

#[test]
fn test_sc2086_span_accuracy() {
    let bash_code = "ls $FILES";
    let result = check(bash_code);

    let span = result.diagnostics[0].span;
    assert_eq!(span.start_line, 1);
    assert_eq!(span.end_line, 1);
    // Column positions should point to $FILES
    assert!(span.start_col <= 4); // "ls " is 3 chars
    assert!(span.end_col >= span.start_col);
}

// ===== Mutation Coverage Tests =====
// These tests specifically target mutations identified by cargo-mutants

#[test]
fn test_mutation_arithmetic_false_positive() {
    // MUTATION: If is_in_arithmetic_context always returns true,
    // this test should fail (we'd skip detection incorrectly)
    let bash_code = "echo $VAR"; // Not in arithmetic
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should detect unquoted var outside arithmetic"
    );
    assert_eq!(result.diagnostics[0].code, "SC2086");
}

#[test]
fn test_mutation_arithmetic_false_negative() {
    // MUTATION: If is_in_arithmetic_context always returns false,
    // this test should fail (we'd incorrectly flag safe arithmetic)
    let bash_code = "result=$(( $x + $y ))";
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Should NOT flag variables in arithmetic"
    );
}

#[test]
fn test_mutation_arithmetic_both_conditions() {
    // MUTATION: If && becomes || in is_in_arithmetic_context (line 58),
    // this should fail. Verifies BOTH $(( and )) are required
    let bash_code1 = "echo $(( $VAR"; // Missing closing ))
    let result1 = check(bash_code1);
    assert!(
        !result1.diagnostics.is_empty(),
        "Should flag incomplete arithmetic (missing closing)"
    );

    let bash_code2 = "echo $VAR ))"; // Missing opening $((
    let result2 = check(bash_code2);
    assert!(
        !result2.diagnostics.is_empty(),
        "Should flag incomplete arithmetic (missing opening)"
    );
}

#[test]
fn test_mutation_column_calculation_braced() {
    // MUTATION: If + becomes * or - in calculate_end_column (lines 45, 50),
    // column positions will be wrong
    let bash_code = "echo ${VAR}";
    let result = check(bash_code);

    assert_eq!(result.diagnostics.len(), 1);
    let span = result.diagnostics[0].span;

    // Verify exact column positions
    assert_eq!(span.start_col, 6, "Start should be at $ (column 6)");
    assert_eq!(
        span.end_col, 12,
        "End should include closing }} (column 12)"
    );
}

#[test]
fn test_mutation_column_calculation_simple() {
    // MUTATION: Verifies column calculation for simple $VAR (no braces)
    let bash_code = "echo $VAR";
    let result = check(bash_code);

    assert_eq!(result.diagnostics.len(), 1);
    let span = result.diagnostics[0].span;

    assert_eq!(span.start_col, 6, "Start should be at $ (column 6)");
    assert_eq!(span.end_col, 10, "End should be after VAR (column 10)");
}

#[test]
fn test_mutation_line_numbers() {
    // MUTATION: If + becomes - in check function (line 121),
    // line numbers will be incorrect
    let bash_code = r#"
#!/bin/bash
echo "first"
echo $VAR
echo "last"
"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should detect one unquoted variable"
    );
    assert_eq!(
        result.diagnostics[0].span.start_line, 4,
        "Should report line 4"
    );
    assert_eq!(
        result.diagnostics[0].span.end_line, 4,
        "End line should also be 4"
    );
}

#[test]
fn test_mutation_arithmetic_check_logic() {
    // MUTATION: If && becomes || in check function (line 127),
    // verify arithmetic detection still works correctly
    let bash_code = "result=$(( $x + $y ))";
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        0,
        "Arithmetic context check must work"
    );

    // Also verify non-arithmetic is still caught
    let bash_code2 = "echo $x";
    let result2 = check(bash_code2);
    assert_eq!(
        result2.diagnostics.len(),
        1,
        "Non-arithmetic should be flagged"
    );
}

#[test]
fn test_mutation_column_offset() {
    // MUTATION: Additional test for column calculation edge cases
    let bash_code = "ls ${FILE}";
    let result = check(bash_code);

    assert_eq!(result.diagnostics.len(), 1);
    let span = result.diagnostics[0].span;

    // Verify the span covers the entire variable expression
    // "${FILE}" is 7 characters, span.end_col - span.start_col should be 7
    assert_eq!(
        span.end_col - span.start_col,
        7,
        "Span length should cover ${{FILE}}"
    );
    assert!(span.start_col >= 4, "Should start after 'ls '");
}

#[test]
fn test_mutation_multiline_line_calculation() {
    // MUTATION: Ensures line number calculation handles multiple lines correctly
    let bash_code = r#"echo "line 1"
echo "line 2"
echo $VAR1
echo "line 4"
echo $VAR2"#;

    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        2,
        "Should detect two unquoted variables"
    );

    // Verify line numbers are correct
    assert_eq!(
        result.diagnostics[0].span.start_line, 3,
        "First variable on line 3"
    );
    assert_eq!(
        result.diagnostics[1].span.start_line, 5,
        "Second variable on line 5"
    );
}

// ===== Mutation Coverage Tests - Iteration 2 (Helper Functions) =====
// These tests target the 24 missed mutants from Iteration 1

// Tests for should_skip_line() helper (6 missed mutants)

#[test]
fn test_mutation_should_skip_comment_lines() {
    // MUTATION: Line 22:30 - delete ! in !line.contains("if [")
    // Should skip comments, not flag variables in comments
    let bash_code = "# This is a comment with $VAR\necho $ACTUAL";
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should only detect $ACTUAL, not $VAR in comment"
    );
    assert!(result.diagnostics[0].message.contains("$ACTUAL"));
}

#[test]
fn test_mutation_should_detect_vars_in_test_conditions() {
    // MUTATION: Line 22:27 - && replaced with || in line.contains('=') && !line.contains("if [")
    // MUTATION: Line 22:53 - && replaced with || in !line.contains("if [") && !line.contains("[ ")
    // Should detect unquoted vars in test conditions, not skip them as assignments
    let bash_code = "if [ $VAR = value ]; then echo ok; fi";
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should detect $VAR in test condition"
    );
    assert!(result.diagnostics[0].message.contains("$VAR"));
}

#[test]
fn test_mutation_should_skip_simple_assignments() {
    // MUTATION: Line 25:27 - < replaced with <=, >, or ==
    // Should skip variable assignments (eq_pos < first_space)
    let bash_code = "VAR=$1\necho $VAR";
    let result = check(bash_code);
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should only detect $VAR in echo, not assignment"
    );
    assert_eq!(
        result.diagnostics[0].span.start_line, 2,
        "Should be on line 2 (echo)"
    );
}

#[test]
fn test_mutation_assignment_position_boundary() {
    // MUTATION: Line 25:27 - < replaced with <= (boundary condition)
    // Verifies eq_pos < first_space (not <=)
    let bash_code = "X= value\necho $X"; // Space after =, eq_pos < first_space still true
    let result = check(bash_code);
    // Should skip the assignment line and only flag echo
    assert_eq!(result.diagnostics.len(), 1, "Should detect $X in echo only");
}

#[test]
fn test_mutation_should_skip_negation_in_contains() {
    // MUTATION: Line 22:56 - delete ! in !line.contains("[ ")
    // Tests that negation logic is correct (skip assignments, not test conditions)
    let bash_code = r#"
VAR=123
if [ $TEST = ok ]; then
    echo done
fi
"#;
    let result = check(bash_code);
    // Should detect $TEST in the if condition
    assert_eq!(
        result.diagnostics.len(),
        1,
        "Should detect $TEST in condition"
    );
    assert!(result.diagnostics[0].message.contains("$TEST"));
}

// Tests for find_dollar_position() helper (1 missed mutant)

#[cfg(test)]
mod sc2086_tests_quoting {
    use super::*;
    include!("sc2086_tests_quoting.rs");
}

#[test]
fn test_sc2086_assignment_rhs_not_flagged() {
    for src in [
        "X=$RANDOM\n",
        "BUILD_ID=$RANDOM\n",
        "local batch_id=$RANDOM\n",
        "export FOO=$BAR\n",
        "readonly BAZ=$QUX\n",
        "declare -r Y=$Z\n",
    ] {
        let result = check(src);
        assert!(
            result.diagnostics.is_empty(),
            "assignment RHS must not be flagged: {src:?} -> {:?}",
            result.diagnostics
        );
    }
}

#[test]
fn test_sc2086_command_args_still_flagged() {
    assert_eq!(check("echo $RANDOM\n").diagnostics.len(), 1);
}

/// Refs #236: `\$x` is a literal dollar sign; shellcheck 0.8.0 emits no SC2086.
#[test]
fn test_sc2086_escaped_dollar_not_flagged() {
    assert_eq!(check("echo \\$x\n").diagnostics.len(), 0);
    assert_eq!(check("echo \\${x}\n").diagnostics.len(), 0);
    // Escaped backslash then a real expansion is still flagged.
    assert_eq!(check("echo \\\\$x\n").diagnostics.len(), 1);
}

/// Refs #236: shellcheck 0.8.0 is silent on `for f in $x` (word list is split intentionally).
#[test]
fn test_sc2086_for_in_word_list_not_flagged() {
    for src in [
        "for f in $x; do\n  echo \"$f\"\ndone\n",
        "for f in $a $b; do\n  echo \"$f\"\ndone\n",
        "for f in ${list}; do echo \"$f\"; done\n",
    ] {
        let result = check(src);
        assert!(
            result.diagnostics.is_empty(),
            "for-in word list must not be flagged: {src:?} -> {:?}",
            result.diagnostics
        );
    }
}

/// Refs #236: true positives stay: loop body and command substitutions inside the list.
#[test]
fn test_sc2086_for_in_true_positives_kept() {
    assert_eq!(
        check("for f in a b; do echo $f; done\n").diagnostics.len(),
        1
    );
    assert_eq!(
        check("for f in $(ls $d); do :; done\n").diagnostics.len(),
        1
    );
}

#[test]
fn test_sc2086_case_subject_not_flagged_236() {
    // shellcheck 0.8.0 is silent: a case subject is never word-split or globbed.
    let code = "#!/bin/sh\ncase $x in\n  a) echo hi;;\nesac\ncase ${y}$z in a) :;; esac\n";
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 0, "{:?}", result.diagnostics);
}

#[test]
fn test_sc2086_case_body_still_flagged_236() {
    let code = "case $x in\n  a) ls $FILES;;\nesac\n";
    let result = check(code);
    assert_eq!(result.diagnostics.len(), 1);
}

/// The places of the findings, as `line:column`.
fn places(code: &str) -> Vec<String> {
    let place =
        |d: &crate::linter::Diagnostic| format!("{}:{}", d.span.start_line, d.span.start_col);
    check(code).diagnostics.iter().map(place).collect()
}

/// #1291. ShellCheck 0.9.0 gives the same for each script.
#[test]
fn test_1291_words_that_are_not_split() {
    for code in [
        "[[ $a == x && \\\n  $b == y ]] && echo ok",
        "[[ $a == x &&\n  $b == y ]]",
        "[[ -n $a ||\n  ( $b == y ) ]]",
        "for i in x \\\n  $b; do echo \"$i\"; done",
        "$b; echo hi",
        "exec $b",
        "if true; then x=1 $b\nfi",
        "while x=1 \\\n  $b; do :; done",
        "x=1 y=$b",
        "x=$b",
        "x=1 cmd \"$b\"",
    ] {
        assert_eq!(places(code), [""; 0], "{code}");
    }
}

/// #1291. The other side of each form: here the shell splits.
#[test]
fn test_1291_words_that_are_split() {
    for (code, expected) in [
        ("x=1 echo \\\n  $b", vec!["2:3"]),
        ("x=1 echo $b", vec!["1:10"]),
        ("x=1 $c $b", vec!["1:8"]),
        ("x=$(echo $b)", vec!["1:10"]),
        ("export x=$(echo $b)", vec!["1:17"]),
        ("[[ $a == x ]] && \\\n  echo $b", vec!["2:8"]),
        ("[[ $a == $(cat $b) &&\n $c ]]", vec!["1:16"]),
        ("[ a = b -a \\\n  $b = y ]", vec!["2:3"]),
        ("for i in $(ls $b) \\\n  $c; do x; done", vec!["1:15"]),
        ("for i in x; do\n  echo $b; done", vec!["2:8"]),
        ("x=1 echo in in $b", vec!["1:16"]),
        ("x=1 echo in $b", vec!["1:13"]),
        ("x=1; echo $b", vec!["1:11"]),
        ("x=$1 && y=2 && echo a $b", vec!["1:23"]),
        ("export x=1; echo $b; y=$b; echo \"$b\"", vec!["1:18"]),
        ("x=1; y=$b; echo ok", vec![]),
        (
            "x=1; [[ -n $b ]]; for i in $b; do case $b in $b) :;; esac; done",
            vec![],
        ),
        ("[[ $a == x\necho $b", vec!["1:4", "2:6"]),
    ] {
        assert_eq!(places(code), expected, "{code}");
    }
}

/// #1287. The shell joins `x\` and `#"y`, and the quote opens a string of three lines.
#[test]
fn test_1287_a_hash_in_a_joined_word_is_no_comment() {
    let script = "echo \"a\nb\" x\\\n#\"y \\\n$c \\\n  $d\n\"";
    let inputs = crate::linter::quoting::RuleInputs::new(script);
    assert_eq!(check(inputs.for_code("SC2086")).diagnostics.len(), 0);
    // After a blank it is one.
    let script = script.replace("x\\", "x \\");
    let inputs = crate::linter::quoting::RuleInputs::new(&script);
    assert!(!inputs.for_code("SC2086").contains("y \\"));
}

/// #1291. The shell has nothing to split in `/var/run/x.pid`. ShellCheck 0.9.0 is silent too.
#[test]
fn test_1291_a_value_without_blanks_is_one_word() {
    for code in [
        "f=/var/run/x.pid\ncat $f",
        "f=\"/var/run/x.pid\"\nold=$(cat $f)",
        "g() {\n  local f='a.b'\n  cat ${f}\n}",
        "if a; then f=x; else f=y; fi\nf=z\ncat $f",
        "IFS=$'\\n\\t'\nf=a/b\ncat $f",
        "f=a\nwhile IFS= read -r l; do cat $f; done",
        "s=x-1\nf=\"/run/${s}.pid\"\ncat $f",
        "s=x\nt=$s\nf=$t/a$t\ncat $f",
    ] {
        assert_eq!(places(code), [""; 0], "{code}");
    }
}

#[test]
fn test_1291_a_value_that_may_split() {
    for (code, expected) in [
        ("f='a b'\ncat $f", "2:5"),
        ("f=*.txt\ncat $f", "2:5"),
        ("f=~/x\ncat $f", "2:5"),
        ("f=\ncat $f", "2:5"),
        ("f=''\ncat $f", "2:5"),
        ("f=a\\ b\ncat $f", "2:5"),
        ("f=a\nf=$1\ncat $f", "3:5"),
        ("f=a\nf='b c'\ncat $f", "3:5"),
        ("f=a\nf+=' b'\ncat $f", "3:5"),
        ("f=a\nread -r f\ncat $f", "3:5"),
        ("f=a\nfor f in *; do cat $f; done", "2:20"),
        ("f=a\neval \"$1\"\ncat $f", "3:5"),
        // A part of the value may split.
        ("s='x y'\nf=/run/$s\ncat $f", "3:5"),
        ("s=$1\nf=/run/$s\ncat $f", "3:5"),
        ("s=x\nf=/run/${s:-a b}\ncat $f", "3:5"),
        ("s=x\nf='$s*'\ncat $f", "3:5"),
        ("s=x\nf='$s'\ncat $f", "3:5"),
        ("a=x\na=$a/*\ncat $a", "3:5"),
        ("s=x\nf=$s$1\ncat $f", "3:5"),
        ("a=x\nb=$a\na=$b\ncat $a", "4:5"),
        // No value yet, or only perhaps.
        ("cat $f\nf=a", "1:5"),
        ("if a; then f=x; fi\ncat $f", "2:5"),
        ("a && f=x\ncat $f", "2:5"),
        ("(f=x)\ncat $f", "2:5"),
        ("f=x cmd\ncat $f", "2:5"),
        ("g() { f=x; }\ncat $f", "2:5"),
        // The text is split at another character.
        ("IFS=/\nf=a/b\ncat $f", "3:5"),
        ("IFS=' :'\nf=a:b\ncat $f", "3:5"),
    ] {
        assert_eq!(places(code), [expected], "{code}");
    }
}
