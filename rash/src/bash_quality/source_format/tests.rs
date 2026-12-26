#![allow(clippy::unwrap_used)]
#![allow(non_snake_case)]

use super::*;
use proptest::prelude::*;

fn format(source: &str) -> String {
    format_with(source, &FormatterConfig::default())
}

fn format_with(source: &str, config: &FormatterConfig) -> String {
    let once = format_source(source, config).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let twice = format_source(&once, config).unwrap_or_else(|e| panic!("{e}\n{once}"));
    assert_eq!(once, twice, "formatting again changed the script");
    once
}

/// Each script, and how it looks when formatted
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(&format(source), expected, "\n--- from\n{source}");
    }
}

/// F-FMT-001: the seven forms of bashrs#1358, which `format` once dropped or
/// changed.
#[test]
fn falsify_FMT_001_nothing_is_dropped_or_changed() {
    for script in [
        "echo hi > out.txt\n",
        "cat <<EOF\n  a $x\n\tb\nEOF\n",
        "sleep 1 &\n",
        "(cd /tmp; ls)\n",
        "echo '$x' \"$x\" $x\n",
        "echo $(( (x + 1) * 2 ))\n",
        "echo $((x == 3))\n",
        "cmd 2>&1 | tee -a \"$log\" >/dev/null\n",
        "a=(1 'b c' $d)\n",
        "echo ${x//a/b} ${y^^} ${z:-d e}\n",
        "[ $x = 1 ] && [[ $y == z* ]]\n",
        "diff <(sort a) <(sort b)\n",
        "a && b || c; d | e\n",
        "echo a  b   # two  blanks\n",
    ] {
        assert_eq!(format(script), script);
    }
}

#[test]
fn test_1358_blocks_are_indented() {
    check(&[
        (
            "if a\nthen\nb\nelif c ; then\n      d\nelse\ne\nfi\n",
            "if a; then\n  b\nelif c ; then\n  d\nelse\n  e\nfi\n",
        ),
        (
            "while a\ndo\nb\ndone\nfor x in 1 2\ndo\nb\ndone <f\n",
            "while a; do\n  b\ndone\nfor x in 1 2; do\n  b\ndone <f\n",
        ),
        (
            "for x\ndo\nb\ndone\nfor ((i=0;\ni<2; i++))\ndo\nb\ndone\n",
            "for x\ndo\n  b\ndone\nfor ((i=0;\ni<2; i++)); do\n  b\ndone\n",
        ),
        (
            "case $x in\na|b) c\n  d ;;\n(e)\nf\n;;\n*) ;;\nesac\n",
            "case $x in\n  a|b) c\n    d ;;\n  (e)\n    f\n    ;;\n  *) ;;\nesac\n",
        ),
        ("(\na\n)\n{\nb\n} >f\n", "(\n  a\n)\n{\n  b\n} >f\n"),
        (
            "a=(\n1\n    2\n)\n[[ a &&\n-n b\n]]\n",
            "a=(\n  1\n  2\n)\n[[ a &&\n  -n b\n]]\n",
        ),
        (
            "x=$(\na\nif b; then\nc\nfi\n)\n",
            "x=$(\n  a\n  if b; then\n    c\n  fi\n)\n",
        ),
        (
            "a | while read -r l; do\nb\ndone\nx || {\ny\n}\n",
            "a | while read -r l; do\n  b\ndone\nx || {\n  y\n}\n",
        ),
        (
            "a |\nb &&\nc\nd \\\n--e \\\n      --f\n",
            "a |\n  b &&\n  c\nd \\\n  --e \\\n  --f\n",
        ),
    ]);
}

#[test]
fn test_1358_function_headers() {
    check(&[
        ("function foo {\na\n}\n", "foo() {\n  a\n}\n"),
        ("function foo ()\n{\na\n}\n", "foo() {\n  a\n}\n"),
        ("foo ( )   {\na\n}\n", "foo() {\n  a\n}\n"),
        ("foo()\n(\na\n)\n", "foo() (\n  a\n)\n"),
        // `time()` and a comment cannot move
        ("function time {\na\n}\n", "function time {\n  a\n}\n"),
        ("foo() # why\n{\na\n}\n", "foo() # why\n{\n  a\n}\n"),
        // ksh gives the two forms different variables
        (
            "#!/bin/ksh\nfunction foo {\na\n}\n",
            "#!/bin/ksh\nfunction foo {\n  a\n}\n",
        ),
        // `h()` would expand the alias, and be a syntax error
        (
            "alias h=ls\nfunction h {\na\n}\n",
            "alias h=ls\nfunction h {\n  a\n}\n",
        ),
        // the parentheses are the body
        ("function foo ( a )\n", "foo() ( a )\n"),
        ("function foo (\na\n)\n", "foo() (\n  a\n)\n"),
    ]);
}

#[test]
fn test_1358_strings_and_here_documents_keep_their_lines() {
    check(&[
        (
            "if a; then\necho \"x\n y  \n\n\n\n  z\"  \nfi\n",
            "if a; then\n  echo \"x\n y  \n\n\n\n  z\"\nfi\n",
        ),
        (
            "if a; then\ncat <<E\n then \n\n\n\n# x\nE\nb\nfi\n",
            "if a; then\n  cat <<E\n then \n\n\n\n# x\nE\n  b\nfi\n",
        ),
        (
            "if cat <<E\nthen\nE\nthen\na\nfi\n",
            "if cat <<E\nthen\nE\nthen\n  a\nfi\n",
        ),
        ("echo a\\ \necho 'b\\ \n'\n", "echo a\\ \necho 'b\\ \n'\n"),
        (
            "echo ab\\\ncd\necho ab\\\n  cd\n",
            "echo ab\\\ncd\necho ab\\\n  cd\n",
        ),
    ]);
}

#[test]
fn test_1358_comments_follow_the_code_below() {
    check(&[
        (
            "f() {\n# one\na\n# two\n}\n# three\n",
            "f() {\n  # one\n  a\n  # two\n}\n# three\n",
        ),
        (
            "if a; then\nb\n# c\nelse\nd # fi\nfi\n",
            "if a; then\n  b\n  # c\nelse\n  d # fi\nfi\n",
        ),
        ("if a # then\nthen\nb\nfi\n", "if a # then\nthen\n  b\nfi\n"),
        (
            "case a in\n# p\na)\n# q\n;;\n# r\nesac\n",
            "case a in\n  # p\n  a)\n    # q\n    ;;\n  # r\nesac\n",
        ),
        (
            "# bashrs-fmt-ignore\nif a\nthen\n   b  \nfi\nif a\nthen\nb\nfi\n",
            "# bashrs-fmt-ignore\nif a\nthen\n   b  \nfi\nif a; then\n  b\nfi\n",
        ),
    ]);
}

#[test]
fn test_1358_blank_lines_and_line_ends() {
    check(&[
        ("", ""),
        ("\n\n", ""),
        ("a", "a\n"),
        ("\n\na  \n\n\n\n\nb\t\n\n", "a\n\n\nb\n"),
        ("a \\\n\nb\n", "a \\\n\nb\n"),
        // `#!` counts only at the very start
        ("\n\n#!/bin/sh\na\n", "\n#!/bin/sh\na\n"),
        ("  #!/bin/sh\na\n", "  #!/bin/sh\na\n"),
    ]);
}

#[test]
fn test_1358_settings() {
    let config = FormatterConfig {
        use_tabs: true,
        inline_then: false,
        normalize_functions: false,
        preserve_blank_lines: false,
        ..FormatterConfig::default()
    };
    assert_eq!(
        format_with("function f {\nif a\nthen\n\nb\nfi\n}\n", &config),
        "function f {\n\tif a\n\tthen\n\t\tb\n\tfi\n}\n"
    );
    let config = FormatterConfig {
        indent_width: 4,
        space_before_brace: false,
        ..FormatterConfig::default()
    };
    assert_eq!(
        format_with("f ()\n{\na &\n}\nif a &\nthen\nb\nfi\n", &config),
        "f(){\n    a &\n}\nif a & then\n    b\nfi\n"
    );
}

#[test]
fn test_1358_extended_patterns_are_kept() {
    check(&[
        (
            "case $x in\n@(b|c)) a ;;\n+([0-9])|?(x y)) b ;;\nesac\n",
            "case $x in\n  @(b|c)) a ;;\n  +([0-9])|?(x y)) b ;;\nesac\n",
        ),
        (
            "{\nrm -- !(a|*.(b)|'c )'|\"$(d ')')\"|\\))\n}\n",
            "{\n  rm -- !(a|*.(b)|'c )'|\"$(d ')')\"|\\))\n}\n",
        ),
        (
            "for f in x*(a|+(b))y; do\n[[ $f == @(c|d) ]]\ndone\n",
            "for f in x*(a|+(b))y; do\n  [[ $f == @(c|d) ]]\ndone\n",
        ),
        ("{\na=`echo @(b|c)`\n}\n", "{\n  a=`echo @(b|c)`\n}\n"),
        // a command inside a test or a here-document
        (
            "{\n[[ $(a @(b|c)) == @(d|e) && -n `a !(b)` ]]\n}\n",
            "{\n  [[ $(a @(b|c)) == @(d|e) && -n `a !(b)` ]]\n}\n",
        ),
        (
            "{\ncat <<E\n$(a @(b|c)) `a @(b)`\nE\n}\n",
            "{\n  cat <<E\n$(a @(b|c)) `a @(b)`\nE\n}\n",
        ),
        // no patterns: a function, and `!` before a subshell
        ("f+( )\n{\na\n}\n", "f+( )\n{\n  a\n}\n"),
        ("{\n!(a)\n}\n", "{\n  !(a)\n}\n"),
    ]);
    for bad in [
        "echo @(a|b\n",
        "echo @(a|\nb)\n",
        "echo @(a|\\\nb)\n",
        "echo a(b)\n",
    ] {
        let error = format_source(bad, &FormatterConfig::default()).unwrap_err();
        assert!(
            matches!(error, FormatError::Unparsed { line: 1 | 2, .. }),
            "{bad}: {error}"
        );
    }
    // a tree without the parts of the pattern would mislead every other reader
    assert!(crate::bash_parser::shell_parse::parse_script("echo @(a|b)\n").is_err());
}

#[test]
fn test_1358_an_error_names_windows_line_ends() {
    let error = |source: &str| {
        let result = format_source(source, &FormatterConfig::default());
        result.unwrap_err().to_string()
    };
    assert!(error("if a\r\nthen\r\nb\r\nfi\r\n").contains("carriage return"));
    assert!(!error("if a\nthen\nb\n").contains("carriage return"));
}

#[test]
fn test_1358_what_cannot_be_read_is_an_error_with_its_line() {
    let error = format_source("a\nif b; then\n", &FormatterConfig::default()).unwrap_err();
    assert!(matches!(error, FormatError::Unparsed { .. }), "{error}");
    assert!(error.to_string().starts_with("Parse error: line "));
    assert!(FormatError::Changed.to_string().contains("left as it is"));
}

/// F-FMT-004
#[test]
fn falsify_FMT_004_a_result_that_is_another_script_is_refused() {
    let source = "if a; then\nb 'c  d'\nfi\n";
    let before = parse(source).unwrap();
    let good = "if a; then\n  b 'c  d'\nfi\n".to_string();
    assert_eq!(accept(source, &before, good.clone()), Ok(good));
    for bad in [
        "if a; then\n  b 'c d'\nfi\n",
        "if a; then\n  b \"c  d\"\nfi\n",
        "if a; then\n  b 'c  d' >f\nfi\n",
        "if a; then\n  :\nfi\n",
        "if a; then\n",
    ] {
        let result = accept(source, &before, bad.to_string());
        assert_eq!(result, Err(FormatError::Changed), "{bad}");
    }
}

/// The script with its lines indented and its blanks at line ends at random,
/// where that keeps its meaning
fn untidy(source: &str, noise: &[u8]) -> String {
    let nodes = parse(source).unwrap();
    let chars: Vec<char> = source.chars().collect();
    let rules = structure::read(&chars, &nodes, &FormatterConfig::default()).rules;
    let mut out = String::new();
    for (i, line) in source.lines().enumerate() {
        let free = |i: usize| {
            !matches!(
                rules.get(i),
                Some(structure::Rule::Keep | structure::Rule::Verbatim)
            )
        };
        let noise = noise[i % noise.len()];
        if free(i) && i > 0 {
            out.push_str(&" ".repeat(usize::from(noise % 5)));
        }
        out.push_str(line);
        if free(i) && free(i + 1) && !line.ends_with('\\') {
            out.push_str(&" ".repeat(usize::from(noise / 64)));
            out.push_str(&"\n".repeat(usize::from(noise.is_multiple_of(7)) * 3));
        }
        out.push('\n');
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    /// F-FMT-002: formatting any script of the grammar gives the same script,
    /// and formatting it again changes nothing.
    #[test]
    fn falsify_FMT_002_random_scripts_keep_their_tree(
        source in crate::bash_transpiler::source_purify::grammar_generator::script(),
        noise in proptest::collection::vec(any::<u8>(), 1..40),
    ) {
        let tidy = format(&source);
        let untidy = untidy(&source, &noise);
        prop_assert!(format_source(&untidy, &FormatterConfig::default()).is_ok(), "{}", untidy);
        format(&untidy);
        prop_assert!(tidy.lines().count() <= source.lines().count());
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 100, failure_persistence: None, ..ProptestConfig::default() })]

    /// F-FMT-003: bash gives the same output, exit status and files.
    #[test]
    fn falsify_FMT_003_formatted_scripts_run_the_same(
        source in crate::bash_transpiler::source_purify::grammar_generator::script(),
    ) {
        use crate::bash_transpiler::source_purify::grammar_generator::run;
        let formatted = format(&source);
        prop_assert_eq!(run("bash", &source), run("bash", &formatted), "{}\n---\n{}", source, formatted);
    }
}
