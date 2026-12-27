//! Tests split for file health (<500 lines each).

use super::lexer::{Lexer, Token};
use super::parser::BashParser;

/// The script is one the parser takes.
fn assert_parses(input: &str, msg: &str) {
    let parsed = BashParser::new(input).and_then(|mut parser| parser.parse());
    assert!(parsed.is_ok(), "{msg}: {:?}", parsed.err());
}

/// The script is one the lexer takes, and more than its end comes out.
fn assert_tokenizes(input: &str, msg: &str) {
    let tokens = Lexer::new(input).tokenize();
    let some = matches!(&tokens, Ok(found) if found.iter().any(|t| !matches!(t, Token::Eof)));
    assert!(some, "{msg}: {tokens:?}");
}

mod part1;
mod part1_prop_expansion;
mod part1_prop_prefix;
mod part1_prop_string;
mod part1_tests_prop_until;
mod part2;
mod part2_10;
mod part2_2;
mod part2_3;
mod part2_4;
mod part2_5;
mod part2_6;
mod part2_7;
mod part2_8;
mod part2_9;
mod part2_s10;
mod part2_s2;
mod part2_s4;
mod part2_s5;
mod part2_s6;
mod part2_s7;
mod part2_s8;
mod part2_s9;
mod part3;
mod part3_2;
mod part3_3;
mod part3_4;
mod part3_5;
mod part3_6;
mod part3_7;
mod part3_8;
mod part3_9;
mod part3_s2;
mod part3_s3;
mod part3_s4;
mod part3_s5;
mod part3_s9;
mod part4;
mod part4_2;
mod part4_3;
mod part4_4;
mod part4_5;
mod part4_6;
mod part4_7;
mod part4_8;
mod part4_9;
mod part4_s2;
mod part4_s3;
mod part4_s5;
mod part4_s6;
mod part4_s7;
mod part5;
mod part5_10;
mod part5_2;
mod part5_3;
mod part5_4;
mod part5_5;
mod part5_6;
mod part5_7;
mod part5_8;
mod part5_9;
mod part5_d;
mod part5_s10;
mod part5_s2;
mod part5_s3;
mod part5_s4;
mod part5_s5;
mod part5_s6;
mod part5_s7;
mod part5_s8;
mod part5_s9;
mod part6;
