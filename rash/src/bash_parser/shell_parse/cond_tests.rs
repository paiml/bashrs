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
    use std::sync::OnceLock;

    fn bash_n_accepts(script: &str) -> bool {
        let mut child = Command::new("bash")
            .arg("-n")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("bash must be available for #1433 property test");
        {
            let mut stdin = child.stdin.take().expect("piped stdin");
            if let Err(err) = stdin.write_all(script.as_bytes()) {
                if err.kind() != std::io::ErrorKind::BrokenPipe {
                    panic!("write script to bash -n: {err}");
                }
            }
        }
        let out = child.wait_with_output().expect("wait for bash -n");
        out.status.success() && out.stderr.is_empty()
    }

    /// GNU bash 5.2.0..5.2.15 (shipped in Debian 12 bookworm) has an upstream
    /// `parse.y` `cond_error()` regression where `bash -n` exits 0 with empty
    /// stderr on `[[  ]]`, `[[ ! ]]`, and `[[ a && ]]`. Probe once whether the
    /// host `bash` rejects these invalid forms; when sound, run both the
    /// independent reference grammar AND live `bash -n`.
    fn bash_oracle_is_sound() -> bool {
        static SOUND: OnceLock<bool> = OnceLock::new();
        *SOUND.get_or_init(|| {
            !bash_n_accepts("[[  ]]\n")
                && !bash_n_accepts("[[ ! ]]\n")
                && !bash_n_accepts("[[ -z ]]\n")
                && !bash_n_accepts("[[ a && ]]\n")
        })
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum RefPunct {
        Newline,
        LParen,
        RParen,
        And,
        Or,
        Amp,
        Pipe,
    }

    fn ref_is_unary_op(s: &str) -> bool {
        matches!(
            s,
            "-a" | "-b"
                | "-c"
                | "-d"
                | "-e"
                | "-f"
                | "-g"
                | "-h"
                | "-k"
                | "-n"
                | "-o"
                | "-p"
                | "-r"
                | "-s"
                | "-t"
                | "-u"
                | "-v"
                | "-w"
                | "-x"
                | "-z"
                | "-G"
                | "-L"
                | "-N"
                | "-O"
                | "-R"
                | "-S"
        )
    }

    fn ref_is_binary_op(s: &str) -> bool {
        matches!(
            s,
            "=" | "=="
                | "!="
                | "<"
                | ">"
                | "=~"
                | "-eq"
                | "-ne"
                | "-lt"
                | "-le"
                | "-gt"
                | "-ge"
                | "-nt"
                | "-ot"
                | "-ef"
        )
    }

    /// Independent cursor-based recursive-descent reference parser for `[[ ... ]]`
    /// scripts (models GNU bash `parse.y:cond_expr/cond_term`, toggling `PST_REGEXP`
    /// and extglob RHS strictly from parser state). Always runs deterministically.
    fn ref_cond_accepts(script: &str) -> bool {
        let trimmed = script.strip_suffix('\n').unwrap_or(script);
        let Some(rest) = trimmed.strip_prefix("[[") else {
            return false;
        };
        let Some(body) = rest.strip_suffix("]]") else {
            return false;
        };
        let mut parser = RefCondParser { body, pos: 0 };
        parser.parse_or() && {
            parser.skip_spaces();
            parser.pos == parser.body.len()
        }
    }

    fn is_regex_stop(bytes: &[u8], i: usize) -> bool {
        matches!(bytes[i], b' ' | b'\t' | b'\n')
            || (bytes[i] == b'&' && bytes.get(i + 1) == Some(&b'&'))
    }

    fn is_regex_bad_meta(bytes: &[u8], i: usize) -> bool {
        matches!(bytes[i], b'<' | b'>') || (bytes[i] == b'&' && bytes.get(i + 1) != Some(&b'&'))
    }

    fn ref_scan_regex_rhs(body: &str, mut i: usize) -> Result<(bool, usize), ()> {
        let bytes = body.as_bytes();
        let start = i;
        let mut depth = 0usize;
        let mut in_dq = false;
        while i < bytes.len() {
            let c = bytes[i];
            match c {
                b'"' => in_dq = !in_dq,
                _ if in_dq => {}
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                _ if depth == 0 && is_regex_bad_meta(bytes, i) => return Err(()),
                _ if depth == 0 && is_regex_stop(bytes, i) => break,
                _ => {}
            }
            i += 1;
        }
        if in_dq || depth != 0 {
            return Err(());
        }
        let slice = body[start..i].trim_end_matches([' ', '\t']);
        Ok((slice.is_empty(), i))
    }

    fn ref_skip_double_quoted(bytes: &[u8], mut i: usize) -> Result<usize, ()> {
        i += 1;
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err(());
        }
        Ok(i + 1)
    }

    fn ref_skip_extglob(bytes: &[u8], mut i: usize) -> Result<usize, ()> {
        let mut depth = 1usize;
        i += 2;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            return Err(());
        }
        Ok(i)
    }

    fn is_extglob_start(bytes: &[u8], i: usize) -> bool {
        matches!(bytes[i], b'@' | b'?' | b'*' | b'+' | b'!') && bytes.get(i + 1) == Some(&b'(')
    }

    fn ref_scan_word(
        body: &str,
        mut i: usize,
        allow_extglob: bool,
    ) -> Result<(String, bool, usize), ()> {
        let bytes = body.as_bytes();
        let start = i;
        let mut quoted = false;
        while i < bytes.len() {
            let c = bytes[i];
            if c == b'"' {
                quoted = true;
                i = ref_skip_double_quoted(bytes, i)?;
            } else if allow_extglob && is_extglob_start(bytes, i) {
                i = ref_skip_extglob(bytes, i)?;
            } else if matches!(c, b' ' | b'\t' | b'\n' | b'(' | b')' | b'&' | b'|') {
                break;
            } else {
                i += 1;
            }
        }
        Ok((body[start..i].to_string(), quoted, i))
    }

    fn ref_scan_punct(bytes: &[u8], i: usize) -> Option<(RefPunct, usize)> {
        match bytes[i] {
            b'\n' => Some((RefPunct::Newline, i + 1)),
            b'(' => Some((RefPunct::LParen, i + 1)),
            b')' => Some((RefPunct::RParen, i + 1)),
            b'&' if bytes.get(i + 1) == Some(&b'&') => Some((RefPunct::And, i + 2)),
            b'&' => Some((RefPunct::Amp, i + 1)),
            b'|' if bytes.get(i + 1) == Some(&b'|') => Some((RefPunct::Or, i + 2)),
            b'|' => Some((RefPunct::Pipe, i + 1)),
            _ => None,
        }
    }

    fn is_valid_word_operand(word: &(String, bool)) -> bool {
        word.1 || (word.0 != "<" && word.0 != ">")
    }

    struct RefCondParser<'a> {
        body: &'a str,
        pos: usize,
    }

    impl RefCondParser<'_> {
        fn skip_spaces(&mut self) {
            let bytes = self.body.as_bytes();
            while self.pos < bytes.len() && matches!(bytes[self.pos], b' ' | b'\t') {
                self.pos += 1;
            }
        }

        fn skip_ws_and_nl(&mut self) {
            let bytes = self.body.as_bytes();
            while self.pos < bytes.len() && matches!(bytes[self.pos], b' ' | b'\t' | b'\n') {
                self.pos += 1;
            }
        }

        fn peek_punct(&self) -> Option<(RefPunct, usize)> {
            let bytes = self.body.as_bytes();
            let mut i = self.pos;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                i += 1;
            }
            if i >= bytes.len() {
                return None;
            }
            ref_scan_punct(bytes, i)
        }

        fn take_punct(&mut self, expected: RefPunct) -> bool {
            if let Some((tok, end)) = self.peek_punct() {
                if tok == expected {
                    self.pos = end;
                    return true;
                }
            }
            false
        }

        fn next_word(&mut self, allow_extglob: bool) -> Result<Option<(String, bool)>, ()> {
            self.skip_spaces();
            let bytes = self.body.as_bytes();
            if self.pos >= bytes.len() || ref_scan_punct(bytes, self.pos).is_some() {
                return Ok(None);
            }
            let (text, quoted, next_pos) = ref_scan_word(self.body, self.pos, allow_extglob)?;
            self.pos = next_pos;
            Ok(Some((text, quoted)))
        }

        fn parse_or(&mut self) -> bool {
            if !self.parse_and() {
                return false;
            }
            while self.take_punct(RefPunct::Or) {
                if !self.parse_and() {
                    return false;
                }
            }
            true
        }

        fn parse_and(&mut self) -> bool {
            if !self.parse_term() {
                return false;
            }
            while self.take_punct(RefPunct::And) {
                if !self.parse_term() {
                    return false;
                }
            }
            true
        }

        fn parse_paren_term(&mut self) -> bool {
            if !self.parse_or() || !self.take_punct(RefPunct::RParen) {
                return false;
            }
            self.skip_ws_and_nl();
            true
        }

        fn parse_regex_rhs(&mut self) -> bool {
            self.skip_spaces();
            let bytes = self.body.as_bytes();
            if self.pos >= bytes.len() || bytes[self.pos] == b'\n' {
                return false;
            }
            let Ok((empty, next_pos)) = ref_scan_regex_rhs(self.body, self.pos) else {
                return false;
            };
            self.pos = next_pos;
            if empty {
                // GNU bash PST_REGEXP allows empty regex before `&&` or `)`.
                return matches!(
                    self.peek_punct(),
                    Some((RefPunct::And | RefPunct::RParen, _))
                );
            }
            self.skip_ws_and_nl();
            true
        }

        fn parse_word_term(&mut self) -> bool {
            let saved = self.pos;
            let Ok(Some((op, false))) = self.next_word(false) else {
                self.pos = saved;
                return true;
            };
            if op == "=~" {
                return self.parse_regex_rhs();
            }
            if !ref_is_binary_op(&op) {
                self.pos = saved;
                return true;
            }
            let allow_extglob = matches!(op.as_str(), "=" | "==" | "!=");
            let Ok(Some(rhs)) = self.next_word(allow_extglob) else {
                return false;
            };
            if !is_valid_word_operand(&rhs) {
                return false;
            }
            self.skip_ws_and_nl();
            true
        }

        fn parse_term(&mut self) -> bool {
            self.skip_ws_and_nl();
            if self.take_punct(RefPunct::LParen) {
                return self.parse_paren_term();
            }
            let Ok(Some(word)) = self.next_word(false) else {
                return false;
            };
            if !word.1 && word.0 == "!" {
                return self.parse_term();
            }
            if !word.1 && ref_is_unary_op(&word.0) {
                let Ok(Some(arg)) = self.next_word(false) else {
                    return false;
                };
                if !is_valid_word_operand(&arg) {
                    return false;
                }
                self.skip_ws_and_nl();
                return true;
            }
            if !is_valid_word_operand(&word) {
                return false;
            }
            self.parse_word_term()
        }
    }

    #[test]
    fn test_1433_reference_grammar_rejects_invalid_and_accepts_valid() {
        for invalid in [
            "[[  ]]\n",
            "[[ -z ]]\n",
            "[[ a == ]]\n",
            "[[ ( a ]]\n",
            "[[ a && || b ]]\n",
            "[[ a && ]]\n",
            "[[ ! a\n== a ]]\n",
            "[[ a =~ < ]]\n",
            "[[ a =~ > ]]\n",
            "[[ a =~ & ]]\n",
            "[[ ( a =~ < ) ]]\n",
            "[[ a =~ & && b ]]\n",
        ] {
            assert!(
                !ref_cond_accepts(invalid),
                "reference grammar should reject {invalid:?}"
            );
            assert!(
                parse_script(invalid).is_err(),
                "parse_script should reject {invalid:?}"
            );
            if bash_oracle_is_sound() {
                assert!(
                    !bash_n_accepts(invalid),
                    "sound bash -n should reject {invalid:?}"
                );
            }
        }
        for valid in [
            "[[ -z \"$a\" ]]\n",
            "[[ a == @(x|y) ]]\n",
            "[[ a == @(foo\nbar) ]]\n",
            "[[ a =~ (foo|bar) ]]\n",
            "[[ a =~ ( < ) ]]\n",
            "[[ ( a == b ) && ! -z \"$x\" ]]\n",
            "[[ a == =~ && b ]]\n",
            "[[ a == =~ || b ]]\n",
            "[[ ( a == =~ ) ]]\n",
            "[[ a -eq =~ && b ]]\n",
            "[[ == =~ ( a ) ]]\n",
            "[[ == =~ && b ]]\n",
        ] {
            assert!(
                ref_cond_accepts(valid),
                "reference grammar should accept {valid:?}"
            );
            assert!(
                parse_script(valid).is_ok(),
                "parse_script should accept {valid:?}"
            );
            if bash_oracle_is_sound() {
                assert!(
                    bash_n_accepts(valid),
                    "sound bash -n should accept {valid:?}"
                );
            }
        }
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
            let ref_ok = ref_cond_accepts(&script);
            prop_assert_eq!(
                ours,
                ref_ok,
                "reference-grammar mismatch for `{}`: parse_script={}, ref={}",
                script.trim(),
                ours,
                ref_ok
            );
            if bash_oracle_is_sound() {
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
            let ref_ok = ref_cond_accepts(&script);
            prop_assert_eq!(
                ours,
                ref_ok,
                "reference-grammar mismatch for `{}`: parse_script={}, ref={}",
                script.trim(),
                ours,
                ref_ok
            );
            if bash_oracle_is_sound() {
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
            let ref_ok = ref_cond_accepts(&script);
            prop_assert_eq!(
                ours,
                ref_ok,
                "reference-grammar multiline mismatch for `{:?}`: parse_script={}, ref={}",
                script,
                ours,
                ref_ok
            );
            if bash_oracle_is_sound() {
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
}
