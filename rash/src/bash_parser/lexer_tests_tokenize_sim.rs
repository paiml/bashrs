
use super::*;

#[test]
fn test_tokenize_simple_assignment() {
    let mut lexer = Lexer::new("FOO=bar");
    let tokens = lexer.tokenize().unwrap();

    assert_eq!(tokens[0], Token::Identifier("FOO".to_string()));
    assert_eq!(tokens[1], Token::Assign);
    assert_eq!(tokens[2], Token::Identifier("bar".to_string()));
}

#[test]
fn test_tokenize_if_statement() {
    let mut lexer = Lexer::new("if [ $x == 1 ]; then");
    let tokens = lexer.tokenize().unwrap();

    assert_eq!(tokens[0], Token::If);
    assert_eq!(tokens[1], Token::LeftBracket);
    assert!(matches!(tokens[2], Token::Variable(_)));
}

#[test]
fn test_tokenize_string() {
    let mut lexer = Lexer::new(r#""hello world""#);
    let tokens = lexer.tokenize().unwrap();

    assert_eq!(tokens[0], Token::String("hello world".to_string()));
}

#[test]
fn test_tokenize_comment() {
    let mut lexer = Lexer::new("# This is a comment");
    let tokens = lexer.tokenize().unwrap();

    assert!(matches!(tokens[0], Token::Comment(_)));
}

// EXTREME TDD - RED Phase: Test for date +FORMAT support
// This test is EXPECTED TO FAIL until lexer enhancement is implemented
#[test]
fn test_lexer_plus_in_command_args() {
    let input = "date +%s";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();

    // Expected tokens: [Identifier("date"), Identifier("+%s"), Eof]
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0], Token::Identifier("date".to_string()));
    assert_eq!(tokens[1], Token::Identifier("+%s".to_string()));
    assert_eq!(tokens[2], Token::Eof);
}

#[test]
fn test_lexer_date_format_quoted() {
    let input = r#"date '+%Y-%m-%d %H:%M:%S'"#;
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();

    // Expected tokens: [Identifier("date"), String("+%Y-%m-%d %H:%M:%S"), Eof]
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0], Token::Identifier("date".to_string()));
    assert_eq!(tokens[1], Token::String("+%Y-%m-%d %H:%M:%S".to_string()));
    assert_eq!(tokens[2], Token::Eof);
}

#[test]
fn test_lexer_plus_in_various_contexts() {
    // Test +%Y%m%d%H%M%S format
    let input = "date +%Y%m%d%H%M%S";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();
    assert_eq!(tokens[1], Token::Identifier("+%Y%m%d%H%M%S".to_string()));

    // Test bare +x flag
    let input2 = "some_cmd +x";
    let mut lexer2 = Lexer::new(input2);
    let tokens2 = lexer2.tokenize().unwrap();
    assert_eq!(tokens2[1], Token::Identifier("+x".to_string()));
}

#[test]
fn test_lexer_arithmetic_expansion_basic() {
    let input = "y=$((x + 1))";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();

    // Expected: [Identifier("y"), Assign, ArithmeticExpansion("x + 1"), Eof]
    assert_eq!(tokens.len(), 4);
    assert_eq!(tokens[0], Token::Identifier("y".to_string()));
    assert_eq!(tokens[1], Token::Assign);
    assert_eq!(tokens[2], Token::ArithmeticExpansion("x + 1".to_string()));
    assert_eq!(tokens[3], Token::Eof);
}

#[test]
fn test_lexer_arithmetic_expansion_complex() {
    let input = "sum=$((a + b))";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();

    assert_eq!(tokens[2], Token::ArithmeticExpansion("a + b".to_string()));

    let input2 = "diff=$((a - b))";
    let mut lexer2 = Lexer::new(input2);
    let tokens2 = lexer2.tokenize().unwrap();

    assert_eq!(tokens2[2], Token::ArithmeticExpansion("a - b".to_string()));
}

#[test]
fn test_lexer_arithmetic_expansion_nested_parens() {
    let input = "result=$(((a + b) * c))";
    let mut lexer = Lexer::new(input);
    let tokens = lexer.tokenize().unwrap();

    assert_eq!(
        tokens[2],
        Token::ArithmeticExpansion("(a + b) * c".to_string())
    );
}

// ============================================================================
// Token Display Tests
// ============================================================================

#[test]
fn test_token_display_if() {
    assert_eq!(format!("{}", Token::If), "if");
}

#[test]
fn test_token_display_then() {
    assert_eq!(format!("{}", Token::Then), "then");
}

#[test]
fn test_token_display_identifier() {
    assert_eq!(
        format!("{}", Token::Identifier("foo".to_string())),
        "Identifier(foo)"
    );
}

#[test]
fn test_token_display_string() {
    assert_eq!(
        format!("{}", Token::String("hello".to_string())),
        "String(hello)"
    );
}

#[test]
fn test_token_display_number() {
    assert_eq!(format!("{}", Token::Number(42)), "Number(42)");
}

#[test]
fn test_token_display_variable() {
    assert_eq!(format!("{}", Token::Variable("x".to_string())), "$x");
}

#[test]
fn test_token_display_arithmetic() {
    assert_eq!(
        format!("{}", Token::ArithmeticExpansion("1+2".to_string())),
        "$((1+2)"
    );
}

#[test]
fn test_token_display_command_sub() {
    assert_eq!(
        format!("{}", Token::CommandSubstitution("ls".to_string())),
        "$(ls)"
    );
}

#[test]
fn test_token_display_comment() {
    assert_eq!(format!("{}", Token::Comment("test".to_string())), "#test");
}

#[test]
fn test_token_display_eof() {
    assert_eq!(format!("{}", Token::Eof), "EOF");
}

#[test]
fn test_token_display_other() {
    // Other tokens use Debug format
    let output = format!("{}", Token::Semicolon);
    assert!(output.contains("Semicolon"));
}

// ============================================================================
// LexerError Tests
// ============================================================================
include!("lexer_tests_extracted_lexer.rs");

/// The text of the only word in `input`, and whether it was in quotes.
fn only_word(input: &str) -> (String, bool) {
    let tokens = Lexer::new(input).tokenize().unwrap();
    match &tokens[..] {
        [Token::Identifier(text), Token::Eof] => (text.clone(), false),
        [Token::String(text), Token::Eof] => (text.clone(), true),
        other => panic!("{input:?} is not one word: {other:?}"),
    }
}

#[test]
fn test_PARSER_1356_line_continuation_joins_a_word() {
    let bare = |text: &str| (text.to_string(), false);
    let quoted = |text: &str| (text.to_string(), true);
    assert_eq!(only_word("/etc/\\\npasswd"), bare("/etc/passwd"));
    assert_eq!(only_word("/a\\\n\\\nb"), bare("/ab"));
    assert_eq!(only_word("\"hello \\\nworld\""), quoted("hello world"));
    assert_eq!(only_word("\"\\\n\""), quoted(""));
    // An escaped backslash does not join the lines
    assert_eq!(only_word("\"a\\\\\nb\""), quoted("a\\\nb"));
    // In single quotes both characters are text, also inside `$(...)`
    assert_eq!(only_word("'a\\\nb'"), quoted("a\\\nb"));
    // A string with a command in it stays in double quotes, so the shell joins it
    for inside in [
        "$(echo 'a\\\nb')",
        "$(echo ')' 'a\\\nb') \\\nc",
        "$(case a in a) echo 'a\\\nb';; esac)",
        "$(echo # )\necho 'a\\\nb')",
        "`echo ')'` \\\nc",
    ] {
        assert_eq!(only_word(&format!("\"{inside}\"")), quoted(inside));
    }
}

#[test]
fn test_PARSER_1356_line_continuation_joins_names_and_numbers() {
    let one = |input: &str| match &Lexer::new(input).tokenize().unwrap()[..] {
        [token, Token::Eof] => token.clone(),
        other => panic!("{input:?} is not one token: {other:?}"),
    };
    let name = |text: &str| Token::Identifier(text.to_string());
    assert_eq!(one("ec\\\nho"), name("echo"));
    assert_eq!(one("src/\\\nmain.rs"), name("src/main.rs"));
    assert_eq!(one("a.\\\n\\\nb-\\\nc\\\n.d"), name("a.b-c.d"));
    assert_eq!(one("el\\\nse"), Token::Else);
    assert_eq!(one("then\\\necho"), name("thenecho"));
    assert_eq!(one("1\\\n\\\n2"), Token::Number(12));
    assert_eq!(one("$HO\\\nME"), Token::Variable("HOME".to_string()));
    // A blank on the next line still ends the word
    let words = Lexer::new("a\\\n b").tokenize().unwrap();
    assert_eq!(words, vec![name("a"), name("b"), Token::Eof]);
}

#[test]
fn test_PARSER_1356_line_continuation_counts_one_line() {
    let error = Lexer::new("echo a \\\n b\\\nc\n \"x").tokenize().unwrap_err();
    assert!(matches!(error, LexerError::UnterminatedString(4, 2)), "{error}");
}

proptest::proptest! {
    /// Wherever a double-quoted text is split, it stays the same text.
    #[test]
    fn prop_PARSER_1356_line_continuation_in_double_quotes(
        text in "[a-z *?.'/-]{1,20}",
        at in 0usize..20,
    ) {
        let (start, end) = text.split_at(at.min(text.len()));
        let split = only_word(&format!("\"{start}\\\n{end}\""));
        proptest::prop_assert_eq!(split, (text, true));
    }

    /// The text of a command in double quotes is not touched, whatever it holds.
    #[test]
    fn prop_PARSER_1356_line_continuation_in_a_quoted_command(
        text in r"([a-m )'#;]|\\\n){0,24}",
    ) {
        let command = format!("$({text})");
        proptest::prop_assert_eq!(only_word(&format!("\"{command}\"")), (command, true));
    }
}
