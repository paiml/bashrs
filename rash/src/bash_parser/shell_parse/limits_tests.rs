//! What the parser reads, and what it leaves to a shell that may know more.
#![allow(clippy::unwrap_used)]

use super::{is_script, parse_script, syntax_error, Kind, Parser, MAX_HEIGHT};

#[test]
fn test_1455_what_is_not_modelled_is_no_error_of_the_script() {
    for script in [
        "a[$(b)]=x",
        "a[`b`]=x",
        "a[b c]",
        "$x() { a; }",
        "a @(b\nc)",
        "cat <<E\n${a:-$\"b\"}\nE\n",
    ] {
        assert!(!is_script(script), "{script}");
        assert!(syntax_error(script).is_none(), "{script}");
    }
}

/// bash and dash refuse both.
#[test]
fn test_1455_two_errors_in_a_command() {
    for script in [
        "a > 2>x",
        "a | ! b",
        "a |\n! b",
        "for a in b; ;; do c; done",
        "for a in b\n; do c; done",
        "for ((;;)); ; do c; done",
    ] {
        assert!(!is_script(script), "{script}");
        assert!(syntax_error(script).is_some(), "{script}");
    }
}

#[test]
fn test_1455_what_the_parser_reads() {
    for script in [
        "a > 2 b",
        "a > 2",
        "a > b>c",
        "a > b2>c",
        "a[b c]=x",
        "a[b]",
        "a @(b|c)",
        "a=${b:-$\"c\"}",
        "if a; then b; elif c; then d; elif e; then f; fi",
        "a |\nb",
    ] {
        assert!(is_script(script), "{script}");
        assert!(syntax_error(script).is_none(), "{script}");
    }
}

#[test]
fn test_1455_until_is_no_while() {
    for (script, expected) in [
        ("until a; do b; done", true),
        ("while a; do b; done", false),
    ] {
        let nodes = parse_script(script).unwrap();
        assert!(matches!(nodes[0].kind, Kind::Loop { until, .. } if until == expected));
    }
}

#[test]
fn test_1455_the_length_of_a_chain() {
    let chain = |commands: usize| vec!["a"; commands].join(" && ");
    assert!(is_script(&chain(10)));
    assert!(is_script(&chain(MAX_HEIGHT)));
    assert!(!is_script(&chain(MAX_HEIGHT + 2)));
    assert!(syntax_error(&chain(MAX_HEIGHT + 2)).is_none());
}

#[test]
fn test_1455_a_function_name_in_the_text_of_a_string() {
    let mut parser = Parser::new("$x() { a; }", 1);
    parser.in_string = true;
    assert!(parser.parse_whole("$x() { a; }").is_ok());
}

#[test]
fn test_1455_the_reason_names_the_opener() {
    let error = syntax_error("if a\nfi\n").unwrap();
    assert_eq!(
        error.reason,
        "expected `then` for the `if` of line 1, found `fi`"
    );
}
