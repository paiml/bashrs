//! Tests for `[[ ... ]]` conditional expression validation (#1433).
#![allow(clippy::unwrap_used)]

use super::parse_script;

#[test]
fn test_1433_refuses_six_invalid_conditions_with_line() {
    let cases = [
        "[[ a == ]]",
        "[[ -z a b ]]",
        "[[ a b ]]",
        "[[ ]]",
        "[[ -f ]]",
        "[[ a && ]]",
    ];

    for cond in cases {
        let single = format!("{cond}\n");
        let err = parse_script(&single).expect_err(cond);
        assert_eq!(err.line, 1, "expected line 1 for `{cond}`, got {err:?}");
        assert!(!err.reason.is_empty(), "empty reason for `{cond}`");

        let multiline = format!("#!/usr/bin/env bash\necho ok\n{cond}\n");
        let err3 = parse_script(&multiline).expect_err(cond);
        assert_eq!(err3.line, 3, "expected line 3 for `{cond}`, got {err3:?}");
        assert!(!err3.reason.is_empty(), "empty reason for `{cond}`");
    }
}

#[test]
fn test_1433_valid_and_invalid_edge_cases() {
    let valid = [
        "[[ a ]]",
        "[[ ! a ]]",
        "[[ ! ! a ]]",
        "[[ !(a) ]]",
        "[[ ! == ]]",
        "[[ -z a ]]",
        "[[ -z == ]]",
        "[[ -z ! ]]",
        "[[ -v arr[0] ]]",
        "[[ -R refvar ]]",
        "[[ -a file ]]",
        "[[ -o errexit ]]",
        "[[ -q ]]",
        r#"[[ "-z" ]]"#,
        r#"[[ "!" ]]"#,
        r"[[ \-z ]]",
        r"[[ \! ]]",
        r"[[ \== ]]",
        "[[ == ]]",
        "[[ a == == ]]",
        "[[ a == @(x|y) ]]",
        "[[ a == @(x|y)*z ]]",
        "[[ a == @(x|y)*(z) ]]",
        "[[ a == x@(a|b)y ]]",
        "[[ a == !@(x|y) ]]",
        "[[ a =~ (foo|bar) ]]",
        "[[ a =~ (foo bar) ]]",
        "[[ a =~ ^a(b|c)+$ ]]",
        "[[ a =~ (a|b) && c == d ]]",
        "[[ (a =~ (x|y)) ]]",
        "[[ a =~ |b ]]",
        "[[ a =~ | ]]",
        "[[ ( a =~ ) ]]",
        "[[ ( a =~ ) && a ]]",
        "[[ a =~ && b ]]",
        "[[ a =~ || ]]",
        "[[ a =~ a||b ]]",
        "[[ ( a && b ) || ( c != d ) ]]",
    ];
    for cond in valid {
        assert!(
            parse_script(&format!("{cond}\n")).is_ok(),
            "expected valid: {cond}"
        );
    }

    let invalid = [
        "[[ ! ]]",
        "[[ ! -z ]]",
        "[[ -z = a ]]",
        "[[ -q a ]]",
        "[[ == a ]]",
        "[[ && a ]]",
        "[[ a & b ]]",
        "[[ a | b ]]",
        "[[ ( ) ]]",
        "[[ ( a ]]",
        "[[ a ) ]]",
        r#"[[ "-z" a ]]"#,
        r#"[[ a "==" b ]]"#,
        r#"[[ a "&&" b ]]"#,
        "[[ ! == b ]]",
        "[[ ! -eq 1 ]]",
        "[[ ( a ) == b ]]",
        "[[ a == b == c ]]",
        "[[ a == (b) ]]",
        r"[[ a == \@(x|y) ]]",
        r#"[[ a == "@"(x|y) ]]"#,
        "[[ a == @(x|y)(z) ]]",
        "[[ a == @(x|y ]]",
        "[[ a =~ (foo ]]",
        "[[ a =~ foo) ]]",
        "[[ a =~ foo | bar ]]",
        "[[ a =~ a<b ]]",
        "[[ a =~ a&b ]]",
        "[[ a =~ && ]]",
        "[[ a =~ || b ]]",
        "[[ ( a =~ || b ) ]]",
        "[[ a =~ ) ]]",
        "[[ a -eq 1 -a b -eq 2 ]]",
    ];
    for cond in invalid {
        assert!(
            parse_script(&format!("{cond}\n")).is_err(),
            "expected invalid: {cond}"
        );
    }

    // Iterative validation handles 20,000 nested parens without stack overflow.
    let deep = format!("[[ {}a{} ]]\n", "( ".repeat(20_000), " )".repeat(20_000));
    assert!(parse_script(&deep).is_ok());
}

#[test]
fn test_1433_newlines_continuations_and_special_param_extglob() {
    let valid_multiline = [
        "[[\n a ]]",
        "[[ (\n a ) ]]",
        "[[ !\n a ]]",
        "[[ a &&\nb ]]",
        "[[ a ||\nb ]]",
        "[[ -f a\n]]",
        "[[ -f a\n&& b ]]",
        "[[ a == b\n]]",
        "[[ a == b\n&& c ]]",
        "[[ ( a )\n]]",
        "[[ ( a )\n&& b ]]",
        "[[ a =~ b\n]]",
        "[[ a =~ (foo\nbar) ]]",
        "[[ a == @(foo\nbar) ]]",
        "[[ \"a\nb\" == c ]]",
    ];
    for cond in valid_multiline {
        assert!(
            parse_script(&format!("{cond}\n")).is_ok(),
            "expected valid multiline: {cond:?}"
        );
    }

    let invalid_multiline = [
        "[[ a\n]]",
        "[[ ! a\n]]",
        "[[ ( a\n) ]]",
        "[[ a\n&& b ]]",
        "[[ a\n|| b ]]",
        "[[ -f\na ]]",
        "[[ a ==\nb ]]",
        "[[ a\n== b ]]",
        "[[ a =~\nb ]]",
        "[[ a -eq\n1 ]]",
        "[[ a <\nb ]]",
        "[[ a =~\n&& b ]]",
        "[[ ( a =~\n) ]]",
    ];
    for cond in invalid_multiline {
        assert!(
            parse_script(&format!("{cond}\n")).is_err(),
            "expected invalid multiline: {cond:?}"
        );
    }

    // Error line on `[[\n a ==\n]]` must be line 2 (matching bash -n).
    let err = parse_script("[[\n a ==\n]]\n").expect_err("missing rhs before newline");
    assert_eq!(err.line, 2, "expected line 2, got {err:?}");

    // Backslash-newline continuations in extglob and regex RHS.
    let valid_continuations = [
        "[[ a == @\\\n(x|y) ]]",
        "[[ a == @(x|y)\\\nz ]]",
        "[[ a =~ a\\\n(b) ]]",
        "[[ a =~ (a)\\\nb ]]",
        "[[ a =~ a\\\n|b ]]",
        "[[ a =~ a|\\\nb ]]",
    ];
    for cond in valid_continuations {
        assert!(
            parse_script(&format!("{cond}\n")).is_ok(),
            "expected valid continuation: {cond:?}"
        );
    }

    // Special parameters `$@`, `$?`, `$*`, `$!` before `(` on pattern RHS.
    let valid_param_extglob = [
        "[[ a == $@(x|y) ]]",
        "[[ a == $?(x|y) ]]",
        "[[ a == $*(x|y) ]]",
        "[[ a == $!(x|y) ]]",
        "[[ a == a$@(x|y) ]]",
        "[[ a == @(x)$@(y) ]]",
    ];
    for cond in valid_param_extglob {
        assert!(
            parse_script(&format!("{cond}\n")).is_ok(),
            "expected valid param extglob: {cond}"
        );
    }

    let invalid_param_extglob = [
        r#"[[ a == "$@"(x|y) ]]"#,
        "[[ a == ${@}(x|y) ]]",
        "[[ a == $x(x|y) ]]",
    ];
    for cond in invalid_param_extglob {
        assert!(
            parse_script(&format!("{cond}\n")).is_err(),
            "expected invalid param extglob: {cond}"
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod bash_oracle_props {
    use super::parse_script;
    use proptest::prelude::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn bash_n_accepts(script: &str) -> bool {
        let mut child = Command::new("bash")
            .arg("-n")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("bash must be available for #1433 property test");
        child
            .stdin
            .as_mut()
            .expect("piped stdin")
            .write_all(script.as_bytes())
            .expect("write script to bash -n");
        child.wait().expect("wait for bash -n").success()
    }

    fn token_strategy() -> impl Strategy<Value = &'static str> {
        prop::sample::select(vec![
            "a", "b", "1", "\"\"", "\"-z\"", "\"==\"", "\"&&\"", "\"!\"", "\"(\"", "$x", "-z",
            "-n", "-f", "-d", "-a", "-o", "-v", "-R", "-q", "==", "=", "!=", "<", ">", "-eq",
            "-lt", "-nt", "=~", "!", "&&", "||", "(", ")", "&", "|",
        ])
    }

    fn operand_strategy() -> impl Strategy<Value = String> {
        prop::sample::select(vec![
            "a".to_string(),
            "b".to_string(),
            "1".to_string(),
            "$x".to_string(),
            "\"\"".to_string(),
            "\"-z\"".to_string(),
            "\"==\"".to_string(),
        ])
    }

    fn structured_cond_tokens() -> impl Strategy<Value = Vec<String>> {
        let unary = (
            prop::sample::select(vec!["-z", "-n", "-f", "-d", "-e", "-a", "-o", "-v", "-R"]),
            operand_strategy(),
        )
            .prop_map(|(op, arg)| vec![op.to_string(), arg]);

        let binary = (
            operand_strategy(),
            prop::sample::select(vec![
                "==", "=", "!=", "<", ">", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot",
                "-ef",
            ]),
            operand_strategy(),
        )
            .prop_map(|(l, op, r)| vec![l, op.to_string(), r]);

        let special = prop::sample::select(vec![
            vec!["a".into(), "==".into(), "@(x|y)".into()],
            vec!["a".into(), "==".into(), "@(x|y)*z".into()],
            vec!["a".into(), "=~".into(), "(foo|bar)".into()],
            vec!["a".into(), "=~".into(), "^a(b|c)+$".into()],
        ]);

        let leaf = prop_oneof![
            operand_strategy().prop_map(|w| vec![w]),
            unary,
            binary,
            special,
        ];

        leaf.prop_recursive(3, 16, 2, |inner| {
            prop_oneof![
                inner.clone().prop_map(|mut v| {
                    v.insert(0, "!".to_string());
                    v
                }),
                inner.clone().prop_map(|mut v| {
                    v.insert(0, "(".to_string());
                    v.push(")".to_string());
                    v
                }),
                (inner.clone(), prop::sample::select(vec!["&&", "||"]), inner).prop_map(
                    |(mut l, op, r)| {
                        l.push(op.to_string());
                        l.extend(r);
                        l
                    }
                ),
            ]
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn prop_1433_random_tokens_match_bash_n(
            tokens in prop::collection::vec(token_strategy(), 0..=7)
        ) {
            let script = format!("[[ {} ]]\n", tokens.join(" "));
            let ours = parse_script(&script).is_ok();
            let bash = bash_n_accepts(&script);
            prop_assert_eq!(
                ours,
                bash,
                "mismatch for `{}`: parse_script={}, bash -n={}",
                script.trim(),
                ours,
                bash
            );
        }

        #[test]
        fn prop_1433_structured_and_mutated_conditions_match_bash_n(
            mut tokens in structured_cond_tokens(),
            mutation in 0u8..5,
            idx in 0usize..16,
            extra in token_strategy(),
        ) {
            match mutation {
                0 => {} // keep valid structured condition
                1 if !tokens.is_empty() => {
                    let pos = idx % tokens.len();
                    tokens.remove(pos);
                }
                2 if !tokens.is_empty() => {
                    let pos = idx % tokens.len();
                    let dup = tokens[pos].clone();
                    tokens.insert(pos, dup);
                }
                3 => {
                    let pos = if tokens.is_empty() { 0 } else { idx % (tokens.len() + 1) };
                    tokens.insert(pos, extra.to_string());
                }
                _ => {
                    tokens.push(extra.to_string());
                }
            }
            let script = format!("[[ {} ]]\n", tokens.join(" "));
            let ours = parse_script(&script).is_ok();
            let bash = bash_n_accepts(&script);
            prop_assert_eq!(
                ours,
                bash,
                "mismatch for `{}`: parse_script={}, bash -n={}",
                script.trim(),
                ours,
                bash
            );
        }

        #[test]
        fn prop_1433_multiline_tokens_match_bash_n(
            tokens in structured_cond_tokens(),
            seps in prop::collection::vec(prop::bool::ANY, 0..=20),
            leading_nl in prop::bool::ANY,
            trailing_nl in prop::bool::ANY,
        ) {
            let mut body = String::new();
            body.push_str(if leading_nl { "\n" } else { " " });
            for (idx, tok) in tokens.iter().enumerate() {
                if idx > 0 {
                    let nl = seps.get(idx).copied().unwrap_or(false);
                    body.push(if nl { '\n' } else { ' ' });
                }
                body.push_str(tok);
            }
            body.push_str(if trailing_nl { "\n" } else { " " });
            let script = format!("[[{body}]]\n");
            let ours = parse_script(&script).is_ok();
            let bash = bash_n_accepts(&script);
            prop_assert_eq!(
                ours,
                bash,
                "multiline mismatch for `{:?}`: parse_script={}, bash -n={}",
                script,
                ours,
                bash
            );
        }
    }
}
