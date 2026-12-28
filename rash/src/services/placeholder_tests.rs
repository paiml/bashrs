use super::*;
use proptest::prelude::*;

fn value(arg: Arg, layout: Layout) -> Piece {
    Piece::Value { arg, layout }
}

fn text(text: &str) -> Piece {
    Piece::Text(text.to_string())
}

#[test]
fn test_1464_arguments_are_told_apart() {
    assert_eq!(
        read("a{}b{1}{x}{_y2}").expect("reads"),
        vec![
            text("a"),
            value(Arg::Next, Layout::Plain),
            text("b"),
            value(Arg::Index(1), Layout::Plain),
            value(Arg::Name("x".to_string()), Layout::Plain),
            value(Arg::Name("_y2".to_string()), Layout::Plain),
        ]
    );
}

#[test]
fn test_1464_double_braces_are_one_brace() {
    assert_eq!(
        read("{{x}} {{{}}}").expect("reads"),
        vec![text("{x} {"), value(Arg::Next, Layout::Plain), text("}"),]
    );
    assert_eq!(read("").expect("reads"), vec![]);
    assert_eq!(read("é{{").expect("reads"), vec![text("é{")]);
}

#[test]
fn test_1464_layouts() {
    for (spec, layout) in [
        ("", Layout::Plain),
        ("?", Layout::Debug),
        ("4", Layout::Auto(4)),
        ("10", Layout::Auto(10)),
        (">4", Layout::Right(4)),
        (" >4", Layout::Right(4)),
        ("<12", Layout::Left(12)),
        (" <12", Layout::Left(12)),
        ("04", Layout::Zero(4)),
    ] {
        assert_eq!(Layout::from_spec(spec), Some(layout), "{spec}");
        assert_eq!(
            read(&format!("{{n:{spec}}}")).expect("reads"),
            vec![value(Arg::Name("n".to_string()), layout)]
        );
    }
}

#[test]
fn test_1464_other_specs_are_refused_with_their_text() {
    for spec in [
        "^4", "*>4", "x", "#x", "X", "o", "b", "e", ".3", "+", "+4", ">w$", ">1$", "1$", ".*",
        "#?", "02x", "4.1", ">", "<", "0", " 4", ">04", "<04", "00", "99999",
    ] {
        let error = read(&format!("a {{v:{spec}}} b")).expect_err(spec);
        assert!(error.contains(&format!("`{{v:{spec}}}`")), "{error}");
    }
}

#[test]
fn test_1464_broken_strings_are_refused() {
    for format in [
        "{", "}", "a}b", "{x", "{{}", "{}}", "{a.b}", "{a b}", "{-1}",
    ] {
        read(format).expect_err(format);
    }
    let error = read("a } b").expect_err("lone brace");
    assert!(error.contains("Unmatched `}` in the format string `a } b`"));
    read("{99999999999999999999999}").expect_err("index");
}

proptest! {
    #[test]
    fn prop_1464_reader_is_total(format in "[a-z{}:0-9<>?$ é]{0,24}") {
        let _ = read(&format);
    }

    #[test]
    fn prop_1464_escaped_text_reads_back(plain in "[a-z{}:0-9<> é]{0,24}") {
        let escaped = plain.replace('{', "{{").replace('}', "}}");
        let expected = if plain.is_empty() { vec![] } else { vec![Piece::Text(plain)] };
        prop_assert_eq!(read(&escaped).expect("escaped text has no placeholder"), expected);
    }

    #[test]
    fn prop_1464_spec_round_trips(width in 1u16.., which in 0usize..4) {
        let layout = [Layout::Auto, Layout::Right, Layout::Left, Layout::Zero][which](width);
        prop_assert_eq!(Layout::from_spec(&layout.spec()), Some(layout));
    }
}
