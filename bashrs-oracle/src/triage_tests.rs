#![allow(
    clippy::needless_range_loop,
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;

fn input<'a>(code: &'a str, line: usize, col: usize, source: &'a str) -> DiagnosticInput<'a> {
    DiagnosticInput {
        code,
        severity: 0,
        start_line: line,
        start_col: col,
        end_line: line,
        end_col: col,
        source,
        file_kind: FileKind::Shell,
        neighbour_codes: &[],
    }
}

fn feats(code: &str, line: usize, col: usize, source: &str) -> Vector {
    DiagnosticFeatures::extract(&input(code, line, col, source)).features
}

#[test]
fn test_LT_FEAT_001_size_is_32_and_indices_are_distinct() {
    assert_eq!(DiagnosticFeatures::SIZE, 32);
    assert_eq!(idx::FAMILY_SC, 0);
    assert_eq!(idx::LITERAL_VARIABLE, DiagnosticFeatures::SIZE - 1);
}

#[test]
fn test_LT_FEAT_002_family_one_hot() {
    let cases = [
        ("SC2086", idx::FAMILY_SC),
        ("sec001", idx::FAMILY_SEC),
        ("DET002", idx::FAMILY_DET),
        ("IDEM003", idx::FAMILY_IDEM),
        ("MAKE010", idx::FAMILY_MAKE),
        ("DOCKER006", idx::FAMILY_DOCKER),
        ("REL001", idx::FAMILY_OTHER),
        ("", idx::FAMILY_OTHER),
        ("123", idx::FAMILY_OTHER),
    ];
    for (code, want) in cases {
        let f = feats(code, 1, 1, "x\n");
        for i in idx::FAMILY_SC..=idx::FAMILY_OTHER {
            assert_eq!(f[i], if i == want { 1.0 } else { 0.0 }, "{code} family {i}");
        }
    }
}

#[test]
fn test_LT_FEAT_003_code_number() {
    assert_eq!(code_number("SC2086"), 2086);
    assert_eq!(code_number("SEC001"), 1);
    assert_eq!(code_number("SC"), 0);
    assert_eq!(code_number("SC12x9"), 12);
    assert_eq!(code_number("SC99999999999999999999999999"), usize::MAX);
    assert_eq!(feats("SC9999", 1, 1, "x")[idx::CODE_NUMBER], 1.0);
    assert_eq!(feats("SC99999", 1, 1, "x")[idx::CODE_NUMBER], 1.0);
    assert_eq!(
        feats("SC3333", 1, 1, "x")[idx::CODE_NUMBER],
        3333.0 / 9999.0
    );
    assert_eq!(feats("SC", 1, 1, "x")[idx::CODE_NUMBER], 0.0);
}

#[test]
fn test_LT_FEAT_004_severity_and_kind() {
    for (sev, want) in [
        (0u8, 0.0),
        (1, 1.0 / 3.0),
        (2, 2.0 / 3.0),
        (3, 1.0),
        (200, 1.0),
    ] {
        let mut i = input("SC1", 1, 1, "x");
        i.severity = sev;
        assert_eq!(
            DiagnosticFeatures::extract(&i).features[idx::SEVERITY],
            want
        );
    }
    let kinds = [
        (FileKind::Shell, idx::KIND_SHELL),
        (FileKind::Makefile, idx::KIND_MAKEFILE),
        (FileKind::Dockerfile, idx::KIND_DOCKERFILE),
    ];
    for (kind, want) in kinds {
        let mut i = input("SC1", 1, 1, "x");
        i.file_kind = kind;
        let f = DiagnosticFeatures::extract(&i).features;
        for k in idx::KIND_SHELL..=idx::KIND_DOCKERFILE {
            assert_eq!(f[k], if k == want { 1.0 } else { 0.0 });
        }
    }
}

#[test]
fn test_LT_FEAT_005_neighbours() {
    let mut i = input("SC2086", 1, 1, "x");
    assert_eq!(
        DiagnosticFeatures::extract(&i).features[idx::NEIGHBOUR_COUNT],
        0.0
    );
    assert_eq!(
        DiagnosticFeatures::extract(&i).features[idx::NEIGHBOUR_SAME_FAMILY],
        0.0
    );
    let two = ["SEC001", "DET001"];
    i.neighbour_codes = &two;
    let f = DiagnosticFeatures::extract(&i).features;
    assert_eq!(f[idx::NEIGHBOUR_COUNT], 0.25);
    assert_eq!(f[idx::NEIGHBOUR_SAME_FAMILY], 0.0);
    let many = ["SC2046"; 9];
    i.neighbour_codes = &many;
    let f = DiagnosticFeatures::extract(&i).features;
    assert_eq!(f[idx::NEIGHBOUR_COUNT], 1.0);
    assert_eq!(f[idx::NEIGHBOUR_SAME_FAMILY], 1.0);
}

#[test]
fn test_LT_FEAT_006_ratio_and_line_text() {
    assert_eq!(ratio(0, 8), 0.0);
    assert_eq!(ratio(4, 8), 0.5);
    assert_eq!(ratio(8, 8), 1.0);
    assert_eq!(ratio(9, 8), 1.0);
    assert_eq!(ratio(5, 0), 0.0);
    assert_eq!(line_text("a\nb\n", 0), "");
    assert_eq!(line_text("a\nb\n", 1), "a");
    assert_eq!(line_text("a\nb\n", 2), "b");
    assert_eq!(line_text("a\nb\n", 3), "");
}

#[test]
fn test_LT_FEAT_007_geometry() {
    let src = "one\n\t  two words\nthree\nfour\n";
    let mut i = input("SC1", 2, 4, src);
    i.end_col = 24;
    let f = DiagnosticFeatures::extract(&i).features;
    assert_eq!(f[idx::LINE_POSITION], 0.5);
    assert_eq!(f[idx::SPAN_WIDTH], 0.25);
    assert_eq!(f[idx::MULTI_LINE], 0.0);
    assert_eq!(f[idx::LINE_LENGTH], 12.0 / 200.0);
    assert_eq!(f[idx::INDENT], 6.0 / 32.0);

    i.end_line = 3;
    let f = DiagnosticFeatures::extract(&i).features;
    assert_eq!(f[idx::MULTI_LINE], 1.0);
    assert_eq!(f[idx::SPAN_WIDTH], 1.0);

    // A reversed span is not multi-line and has zero width.
    i.end_line = 1;
    i.end_col = 1;
    let f = DiagnosticFeatures::extract(&i).features;
    assert_eq!(f[idx::MULTI_LINE], 0.0);
    assert_eq!(f[idx::SPAN_WIDTH], 0.0);

    assert_eq!(feats("SC1", 9, 1, src)[idx::LINE_POSITION], 1.0);
    assert_eq!(feats("SC1", 0, 1, src)[idx::LINE_POSITION], 0.0);
    assert_eq!(feats("SC1", 1, 1, "")[idx::LINE_POSITION], 0.0);
}

#[test]
fn test_LT_FEAT_008_indent() {
    assert_eq!(indent("x"), 0);
    assert_eq!(indent("  x"), 2);
    assert_eq!(indent("\tx"), 4);
    assert_eq!(indent("\t x \t"), 5);
    let deep = format!("{}x", " ".repeat(40));
    assert_eq!(feats("SC1", 1, 1, &deep)[idx::INDENT], 1.0);
}

fn state(line: &str, col: usize) -> LineState {
    scan_line(line, col - 1).at
}

#[test]
fn test_LT_FEAT_009_quote_state() {
    assert!(state("echo \"$x\"", 7).double);
    assert!(!state("echo \"$x\"", 6).double);
    assert!(!state("echo \"a\" $x", 10).double);
    assert!(state("echo '$x'", 7).single);
    assert!(!state("echo 'a' $x", 10).single);
    // A single quote inside double quotes is text.
    let s = state("echo \"it's $x\"", 12);
    assert!(s.double && !s.single);
    // A double quote inside single quotes is text.
    let s = state("echo 'a\"b' $x", 12);
    assert!(!s.double && !s.single);
    // An escaped quote does not open a string.
    let s = state("echo \\\" $x", 9);
    assert!(!s.double);
    let s = state("echo \\' $x", 9);
    assert!(!s.single);
    // A backslash inside single quotes is text, so the quote still closes.
    assert!(!state("echo 'a\\' $x", 11).single);
}

#[test]
fn test_LT_FEAT_010_comment_state() {
    assert!(state("true # $x", 8).comment);
    assert!(state("# $x", 3).comment);
    assert!(!state("echo a#b $x", 10).comment);
    assert!(!state("echo \"a # b\" $x", 14).comment);
    assert!(!state("echo ${#x} $y", 12).comment);
    assert!(!state("echo $# $y", 9).comment);
    // Nothing after a comment start changes the state.
    let s = state("true # \"$(x", 12);
    assert!(s.comment && !s.double && subst(&s) == 0);
}

#[test]
fn test_LT_FEAT_011_substitution_and_depth() {
    let s = state("y=$(ls $x)", 8);
    assert_eq!((subst(&s), arith(&s), s.depth()), (1, 0, 1));
    let s = state("y=$(ls) $x", 9);
    assert_eq!((subst(&s), s.depth()), (0, 0));
    let s = state("y=$(( $x + 1 ))", 7);
    assert_eq!((subst(&s), arith(&s), s.depth()), (0, 1, 1));
    let s = state("y=$(( 1 )) $x", 12);
    assert_eq!((arith(&s), s.depth()), (0, 0));
    let s = state("y=$(a $(b $x))", 11);
    assert_eq!((subst(&s), s.depth()), (2, 2));
    let s = state("( { $x; } )", 5);
    assert_eq!((open(&s), s.depth()), (2, 2));
    let s = state("( { a; } ) $x", 12);
    assert_eq!(open(&s), 0);
    // Braces and parens inside double quotes are text.
    let s = state("echo \"({\" $x", 11);
    assert_eq!(open(&s), 0);
    let s = state("( echo \")}\" $x", 13);
    assert_eq!(open(&s), 1);
    // `${...}` is a parameter expansion, not a block.
    let s = state("{ echo ${a} $x", 13);
    assert_eq!((open(&s), param(&s)), (1, 0));
    let s = state("echo ${a:-$x}", 11);
    assert_eq!((open(&s), param(&s)), (0, 1));
    // Unbalanced closers never go negative.
    let s = state(") } )) $x", 8);
    assert_eq!((open(&s), subst(&s), arith(&s), param(&s)), (0, 0, 0, 0));
    // A substitution inside double quotes counts, starts unquoted, and closes.
    let s = state("echo \"$(ls $x)\"", 12);
    assert_eq!((subst(&s), s.double), (1, false));
    let s = state("echo \"$(ls)\" $x", 14);
    assert_eq!((subst(&s), s.double), (0, false));
}

#[test]
fn test_LT_FEAT_012_depth_feature_and_span_past_end() {
    assert_eq!(feats("SC1", 1, 11, "y=$(a $(b $x))")[idx::OPEN_DEPTH], 0.25);
    assert_eq!(feats("SC1", 1, 1, "y=$(a $(b $x))")[idx::OPEN_DEPTH], 0.0);
    let deep = format!("{}$x", "(".repeat(12));
    assert_eq!(feats("SC1", 1, 13, &deep)[idx::OPEN_DEPTH], 1.0);
    // A column past the end reads the state at end of line.
    assert_eq!(
        feats("SC1", 1, 99, "echo \"open")[idx::IN_DOUBLE_QUOTES],
        1.0
    );
    assert_eq!(
        feats("SC1", 1, 99, "echo \"shut\"")[idx::IN_DOUBLE_QUOTES],
        0.0
    );
}

fn facts(line: &str) -> (bool, bool, bool, bool) {
    let f = scan_line(line, 0);
    (f.has_variable, f.has_pipe, f.has_redirect, f.has_glob)
}

#[test]
fn test_LT_FEAT_013_line_facts() {
    assert_eq!(facts("echo hi"), (false, false, false, false));
    assert_eq!(facts("echo $x"), (true, false, false, false));
    assert_eq!(facts("echo \"$x\""), (true, false, false, false));
    assert_eq!(facts("echo '$x'"), (false, false, false, false));
    assert_eq!(facts("true # $x | > *"), (false, false, false, false));
    assert_eq!(facts("a | b"), (false, true, false, false));
    assert_eq!(facts("a > b"), (false, false, true, false));
    assert_eq!(facts("a < b"), (false, false, true, false));
    assert_eq!(facts("ls *.txt"), (false, false, false, true));
    assert_eq!(facts("ls a?.txt"), (false, false, false, true));
    assert_eq!(facts("echo \"| > < * ?\""), (false, false, false, false));
    assert_eq!(facts("echo '| > < * ?'"), (false, false, false, false));
    assert_eq!(facts("echo \\| \\> \\*"), (false, false, false, false));
    assert_eq!(facts("echo $? $*"), (true, false, false, false));
    assert_eq!(facts("y=$(( 2 * 3 > 1 ))"), (true, false, false, false));
    assert_eq!(facts("y=$(( 2 )) ; ls * > f | g"), (true, true, true, true));
}

#[test]
fn test_LT_FEAT_014_line_fact_features() {
    let f = feats("SC1", 1, 1, "ls $d/* | wc > out");
    assert_eq!(f[idx::HAS_VARIABLE], 1.0);
    assert_eq!(f[idx::HAS_PIPE], 1.0);
    assert_eq!(f[idx::HAS_REDIRECT], 1.0);
    assert_eq!(f[idx::HAS_GLOB], 1.0);
    let f = feats("SC1", 1, 1, "echo hi");
    assert_eq!(f[idx::HAS_VARIABLE], 0.0);
    assert_eq!(f[idx::HAS_PIPE], 0.0);
    assert_eq!(f[idx::HAS_REDIRECT], 0.0);
    assert_eq!(f[idx::HAS_GLOB], 0.0);
}

#[test]
fn test_LT_FEAT_015_heredoc_delimiter() {
    assert_eq!(heredoc_delimiter("cat <<EOF").as_deref(), Some("EOF"));
    assert_eq!(heredoc_delimiter("cat <<-EOF").as_deref(), Some("EOF"));
    assert_eq!(
        heredoc_delimiter("cat << 'END_1' > f").as_deref(),
        Some("END_1")
    );
    assert_eq!(heredoc_delimiter("cat <<\"E\"").as_deref(), Some("E"));
    assert_eq!(heredoc_delimiter("cat <<\\E").as_deref(), Some("E"));
    assert_eq!(heredoc_delimiter("cat <<_E").as_deref(), Some("_E"));
    assert_eq!(heredoc_delimiter("cat <<< word"), None);
    assert_eq!(heredoc_delimiter("echo hi"), None);
    assert_eq!(heredoc_delimiter("x=$((1<<2))"), None);
    assert_eq!(heredoc_delimiter("cat <<"), None);
}

#[test]
fn test_LT_FEAT_016_in_heredoc() {
    let src = "cat <<EOF\nbody $x\n  EOF  \nafter $x\ncat <<-X\nb\n";
    assert!(!in_heredoc(src, 0));
    assert!(!in_heredoc(src, 1));
    assert!(in_heredoc(src, 2));
    assert!(in_heredoc(src, 3));
    assert!(!in_heredoc(src, 4));
    assert!(!in_heredoc(src, 5));
    assert!(in_heredoc(src, 6));
    assert!(in_heredoc(src, usize::MAX));
    // A body line that merely contains the delimiter does not close it.
    assert!(in_heredoc("cat <<EOF\nnot EOF yet\nx\n", 3));
    // A heredoc opener inside a body does not replace the delimiter.
    assert!(!in_heredoc("cat <<A\ncat <<B\nA\nx\n", 4));
    assert_eq!(feats("SC1", 2, 1, src)[idx::IN_HEREDOC], 1.0);
    assert_eq!(feats("SC1", 4, 1, src)[idx::IN_HEREDOC], 0.0);
}

#[test]
fn test_LT_FEAT_017_disable_directive() {
    assert!(directive_names("# shellcheck disable=SC2086", "SC2086"));
    assert!(directive_names(
        "echo $x # shellcheck disable=SC2046,SC2086 why",
        "SC2086"
    ));
    assert!(directive_names("# bashrs disable=sec001", "SEC001"));
    assert!(!directive_names("# shellcheck disable=SC2046", "SC2086"));
    assert!(!directive_names("# shellcheck disable=SC20861", "SC2086"));
    assert!(!directive_names(
        "# shellcheck disable=SC2046 SC2086",
        "SC2086"
    ));
    assert!(!directive_names("x=disable=SC2086", "SC2086"));
    assert!(!directive_names("# enable=SC2086", "SC2086"));
    assert!(!directive_names("echo hi", "SC2086"));

    let src = "echo $x\n# shellcheck disable=SC2086\necho $y\n";
    assert_eq!(feats("SC2086", 1, 6, src)[idx::DISABLE_DIRECTIVE], 1.0);
    assert_eq!(feats("SC2046", 1, 6, src)[idx::DISABLE_DIRECTIVE], 0.0);
    // An empty code never matches, even against an empty directive list.
    assert_eq!(
        feats("", 1, 1, "# shellcheck disable=\n")[idx::DISABLE_DIRECTIVE],
        0.0
    );
}

#[test]
fn test_LT_FEAT_018_variable_name() {
    assert_eq!(variable_name("x").as_deref(), Some("x"));
    assert_eq!(variable_name("{x_1}/y").as_deref(), Some("x_1"));
    assert_eq!(variable_name("_a-b").as_deref(), Some("_a"));
    assert_eq!(variable_name("1"), None);
    assert_eq!(variable_name("(ls)"), None);
    assert_eq!(variable_name(""), None);
    assert_eq!(variable_name("{"), None);
}

#[test]
fn test_LT_FEAT_019_span_variable() {
    let line = "cp $a $b $(c) $d";
    let mut i = input("SC1", 1, 1, line);
    assert_eq!(span_variable(&i, line).as_deref(), Some("a"));
    // The span starts at `$b` and is empty: read to end of line.
    i.start_col = 7;
    i.end_col = 7;
    assert_eq!(span_variable(&i, line).as_deref(), Some("b"));
    // A span that covers only `$(c) ` has no variable.
    i.start_col = 10;
    i.end_col = 15;
    assert_eq!(span_variable(&i, line), None);
    // One column wider and it reaches `$d`... but not its name.
    i.end_col = 16;
    assert_eq!(span_variable(&i, line), None);
    i.end_col = 17;
    assert_eq!(span_variable(&i, line).as_deref(), Some("d"));
    // A multi-line span reads to end of line.
    i.end_line = 2;
    i.end_col = 1;
    assert_eq!(span_variable(&i, line).as_deref(), Some("d"));
    // A reversed column pair reads to end of line.
    i.end_line = 1;
    i.start_col = 4;
    i.end_col = 1;
    assert_eq!(span_variable(&i, line).as_deref(), Some("a"));
    assert_eq!(
        span_variable(&input("SC1", 1, 1, "echo hi"), "echo hi"),
        None
    );
}

#[test]
fn test_LT_FEAT_020_assignment_value() {
    assert_eq!(assignment_value("x=1", "x"), Some("1"));
    assert_eq!(assignment_value("  x=1", "x"), Some("1"));
    assert_eq!(assignment_value("export x=1", "x"), Some("1"));
    assert_eq!(assignment_value("readonly  x=1", "x"), Some("1"));
    assert_eq!(assignment_value("local x=", "x"), Some(""));
    assert_eq!(assignment_value("declare x=a b", "x"), Some("a b"));
    assert_eq!(assignment_value("export readonly x=1", "x"), Some("1"));
    assert_eq!(assignment_value("xy=1", "x"), None);
    assert_eq!(assignment_value("x =1", "x"), None);
    assert_eq!(assignment_value("echo x=1", "x"), None);
    assert_eq!(assignment_value("y=1", "x"), None);
}

#[test]
fn test_LT_FEAT_021_literal_variable() {
    assert!(last_assignment_is_literal("x=/tmp\necho $x\n", 2, "x"));
    assert!(!last_assignment_is_literal("x=/tmp\necho $x\n", 1, "x"));
    assert!(!last_assignment_is_literal("x=/tmp\necho $x\n", 0, "x"));
    assert!(!last_assignment_is_literal("echo $x\nx=/tmp\n", 1, "x"));
    assert!(!last_assignment_is_literal("x=$1\necho $x\n", 2, "x"));
    assert!(!last_assignment_is_literal("x=`pwd`\necho $x\n", 2, "x"));
    // The last assignment above the line decides.
    assert!(!last_assignment_is_literal("x=a\nx=$1\necho $x\n", 3, "x"));
    assert!(last_assignment_is_literal("x=$1\nx=a\necho $x\n", 3, "x"));
    assert!(last_assignment_is_literal(
        "x=$1\nx=a\necho $x\nx=$2\n",
        3,
        "x"
    ));
    assert!(!last_assignment_is_literal("y=a\necho $x\n", 2, "x"));

    let src = "d=/tmp/out\nrm -rf ${d}/cache $1\n";
    assert_eq!(feats("SC2086", 2, 8, src)[idx::LITERAL_VARIABLE], 1.0);
    assert_eq!(feats("SC2086", 2, 19, src)[idx::LITERAL_VARIABLE], 0.0);
    assert_eq!(feats("SC2086", 1, 1, src)[idx::LITERAL_VARIABLE], 0.0);
}

#[test]
fn test_LT_FEAT_022_name_chars() {
    assert!(is_name_start('a') && is_name_start('Z') && is_name_start('_'));
    assert!(!is_name_start('1') && !is_name_start('-') && !is_name_start('é'));
    assert!(is_name_char('a') && is_name_char('9') && is_name_char('_'));
    assert!(!is_name_char('-') && !is_name_char(' ') && !is_name_char('é'));
}

#[test]
fn test_LT_FEAT_023_non_ascii_columns_are_characters() {
    // `$x` starts at the 8th character; the é and ü before it are two bytes each.
    let f = feats("SC1", 1, 8, "é='ü' \"$x\"");
    assert_eq!(f[idx::IN_DOUBLE_QUOTES], 1.0);
    assert_eq!(f[idx::IN_SINGLE_QUOTES], 0.0);
}

// Review findings on PR #1230 (lanes at 8ca0205): each was RED before the fix.

#[test]
fn test_LT_FEAT_024_shift_operator_is_not_a_heredoc() {
    let src = "x=1\necho $((1 << n))\n(( y = x << n ))\necho $y\n";
    assert_eq!(feats("SC2086", 4, 6, src)[idx::IN_HEREDOC], 0.0);
}

#[test]
fn test_LT_FEAT_025_heredoc_marker_in_comment_or_quotes_is_text() {
    assert_eq!(
        feats("SC2086", 2, 6, "# <<EOF\necho $x\n")[idx::IN_HEREDOC],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 6, "echo \"<<EOF\"\necho $x\n")[idx::IN_HEREDOC],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 6, "echo '<<EOF'\necho $x\n")[idx::IN_HEREDOC],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 1, "cat <<<x\n$x\n")[idx::IN_HEREDOC],
        0.0
    );
    // A here-string does not hide a real heredoc later on the line.
    assert_eq!(
        feats("SC2086", 2, 1, "cat <<<x; cat <<EOF\n$x\n")[idx::IN_HEREDOC],
        1.0
    );
}

#[test]
fn test_LT_FEAT_026_subshell_inside_command_substitution() {
    // `$z` is still inside `$( ... )` after the inner subshell closes.
    let f = feats("SC2086", 1, 13, "y=$( (cd x) $z )");
    assert_eq!(f[idx::IN_COMMAND_SUBST], 1.0);
    assert_eq!(f[idx::OPEN_DEPTH], 1.0 / 8.0);
    let f = feats("SC2086", 1, 18, "y=$( (cd x) $z ) $w");
    assert_eq!(f[idx::IN_COMMAND_SUBST], 0.0);
    assert_eq!(f[idx::OPEN_DEPTH], 0.0);
}

#[test]
fn test_LT_FEAT_027_comment_after_operator() {
    for line in ["true;# $x", "true&# $x", "true|# $x", "(# $xxxx"] {
        assert_eq!(feats("SC2086", 1, 8, line)[idx::IN_COMMENT], 1.0, "{line}");
    }
    assert_eq!(feats("SC2086", 1, 8, "echo a# $x")[idx::IN_COMMENT], 0.0);
    // After the `)` of a substitution a `#` is part of the word.
    assert_eq!(
        feats("SC2086", 1, 14, "echo $(a)#b $x")[idx::IN_COMMENT],
        0.0
    );
    // `$#` and `$((16#ff))` are not comments.
    assert_eq!(
        feats("SC2086", 1, 20, "y=$(( 16#ff + # )) $x")[idx::IN_COMMENT],
        0.0
    );
}

#[test]
fn test_LT_FEAT_028_quotes_nest_per_command_substitution() {
    // The inner quotes belong to the substitution; the outer string stays open after it.
    let line = "echo \"$(ls \"a b\") $x\"";
    assert_eq!(feats("SC2086", 1, 19, line)[idx::IN_DOUBLE_QUOTES], 1.0);
    assert_eq!(feats("SC2086", 1, 19, line)[idx::IN_COMMAND_SUBST], 0.0);
    // Inside the substitution the word is unquoted again.
    let line = "echo \"$(ls $x)\"";
    assert_eq!(feats("SC2086", 1, 12, line)[idx::IN_DOUBLE_QUOTES], 0.0);
    assert_eq!(feats("SC2086", 1, 12, line)[idx::IN_COMMAND_SUBST], 1.0);
    // A quoted `)` does not close the substitution.
    let line = "y=$(echo \")\" $x)";
    assert_eq!(feats("SC2086", 1, 14, line)[idx::IN_COMMAND_SUBST], 1.0);
}

#[test]
fn test_LT_FEAT_029_directive_must_be_in_a_comment() {
    let src = "echo \"# shellcheck disable=SC2086 \"\necho $x\n";
    assert_eq!(feats("SC2086", 2, 6, src)[idx::DISABLE_DIRECTIVE], 0.0);
    let src = "echo \"#\" # shellcheck disable=SC2086\necho $x\n";
    assert_eq!(feats("SC2086", 2, 6, src)[idx::DISABLE_DIRECTIVE], 1.0);
}

#[test]
fn test_LT_FEAT_030_literal_variable_respects_quoting_and_escapes() {
    // `$x` in single quotes or a comment is text, not a variable.
    assert_eq!(
        feats("SC2086", 2, 7, "x=1\necho '$x'\n")[idx::LITERAL_VARIABLE],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 8, "x=1\ntrue # $x\n")[idx::LITERAL_VARIABLE],
        0.0
    );
    // An escaped dollar is text; the next real variable is used.
    assert_eq!(
        feats("SC2086", 2, 6, "x=1\necho \\$x\n")[idx::LITERAL_VARIABLE],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 7, "x=1\necho \\$x\n")[idx::LITERAL_VARIABLE],
        0.0
    );
    assert_eq!(
        feats("SC2086", 2, 6, "x=1\necho \\$y $x\n")[idx::LITERAL_VARIABLE],
        1.0
    );
}

#[test]
fn test_LT_FEAT_031_assignment_flags_and_trailing_comment() {
    assert_eq!(assignment_value("declare -r x=1", "x"), Some("1"));
    assert_eq!(assignment_value("local -r -i x=1", "x"), Some("1"));
    assert_eq!(assignment_value("declare -r", "x"), None);
    assert_eq!(assignment_value("x=1 # $y", "x"), Some("1 "));
    assert_eq!(assignment_value("# x=1", "x"), None);
    assert_eq!(assignment_value("x='a # b'", "x"), Some("'a # b'"));
    assert!(last_assignment_is_literal(
        "x=1 # was $y\necho $x\n",
        2,
        "x"
    ));
}

fn subst(s: &LineState) -> usize {
    s.count(Kind::Subst)
}

fn arith(s: &LineState) -> usize {
    s.count(Kind::Arith)
}

fn param(s: &LineState) -> usize {
    s.count(Kind::Param)
}

fn open(s: &LineState) -> usize {
    s.count(Kind::Paren) + s.count(Kind::Brace)
}

// Review round 2 on PR #1230 (lane 2 at 558c384): each was RED before the fix.

#[test]
fn test_LT_FEAT_032_ansi_c_quoting_keeps_escaped_quote() {
    // `$'don\'t'` is one string; `$x` after it is unquoted.
    let line = "echo $'don\\'t' $x";
    assert_eq!(feats("SC2086", 1, 16, line)[idx::IN_SINGLE_QUOTES], 0.0);
    assert_eq!(feats("SC2086", 1, 11, line)[idx::IN_SINGLE_QUOTES], 1.0);
    // In a plain single-quoted string a backslash is text and the quote closes.
    let line = "echo 'a\\' $x";
    assert_eq!(feats("SC2086", 1, 11, line)[idx::IN_SINGLE_QUOTES], 0.0);
    // Inside double quotes `$'` is a dollar and a literal quote.
    let line = "echo \"$'\" $x";
    assert_eq!(feats("SC2086", 1, 11, line)[idx::IN_SINGLE_QUOTES], 0.0);
    assert_eq!(feats("SC2086", 1, 11, line)[idx::IN_DOUBLE_QUOTES], 0.0);
}

#[test]
fn test_LT_FEAT_033_parameter_pattern_is_not_a_glob() {
    assert_eq!(feats("SC2086", 1, 1, "base=${f%.*}")[idx::HAS_GLOB], 0.0);
    assert_eq!(
        feats("SC2086", 1, 1, "x=${f##*/} y=${g?err}")[idx::HAS_GLOB],
        0.0
    );
    assert_eq!(feats("SC2086", 1, 1, "ls ${d}/*.txt")[idx::HAS_GLOB], 1.0);
}

#[test]
fn test_LT_FEAT_034_logical_or_is_not_a_pipe() {
    assert_eq!(
        feats("SC2086", 1, 1, "[ -f x ] || exit 1")[idx::HAS_PIPE],
        0.0
    );
    assert_eq!(feats("SC2086", 1, 1, "a || b | c")[idx::HAS_PIPE], 1.0);
    assert_eq!(feats("SC2086", 1, 1, "a |& b")[idx::HAS_PIPE], 1.0);
}
