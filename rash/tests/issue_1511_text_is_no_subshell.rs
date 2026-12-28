//! #1511: `(name=value` in a string was read as a subshell.
//!
//! Contract: `.pmat-work/1511/contract.json`.
#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;
use proptest::prelude::*;

const RULES: [&str; 3] = ["SC2030", "SC2098", "BRS0022"];

/// Which of the three rules report `script`, with the column.
fn found(script: &str) -> Vec<(String, usize)> {
    let found = lint_shell(script).diagnostics.into_iter();
    let found = found.filter(|d| RULES.contains(&d.code.as_str()));
    let mut found: Vec<_> = found.map(|d| (d.code, d.span.start_col)).collect();
    found.sort();
    found
}

#[test]
fn test_1511_text_is_no_subshell() {
    for script in [
        "show \"python -c 'f(effort=\\\"none\\\")'\"",
        "echo \"call f(a=1)\"",
        "echo 'it is (a=1)' \"(b=2)\"",
        "echo ok # (a=1)",
        "python3 -c 'f(a=1)'",
        "cat <<'E'\nf(a=1)\nE",
    ] {
        assert_eq!(found(script), [], "{script}");
    }
}

#[test]
fn test_1511_a_subshell_keeps_its_findings() {
    let all = |at: usize| {
        let place = [("BRS0022", 1), ("SC2030", at), ("SC2098", at)];
        place.map(|(rule, at)| (rule.to_string(), at)).to_vec()
    };
    assert_eq!(found("(a=1)"), all(1));
    assert_eq!(found("echo \"abcd\"; (a=1)"), all(14));
    assert_eq!(found("echo \"f(a=1)\"; (a=1)"), all(16));
    assert_eq!(found("true && (a=1)"), all(9));
    assert!(!found("sh -c '(a=1)'").is_empty());
    assert!(!found("bash <<E\n(a=1)\nE").is_empty());
    assert_eq!(found("(a=1; echo \"$a\")"), all(1)[1..]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn prop_1511_the_quotes_decide(name in "[a-z][a-z0-9_]{0,8}", value in "[a-z0-9]{1,8}", word in "[a-z]{1,6}") {
        let text = format!("({name}={value})");
        let quoted = format!("echo \"{word}{text}\" '{word}{text}'");
        prop_assert!(found(&quoted).is_empty(), "{}", quoted);
        let code = format!("echo {word}; {text}");
        prop_assert_eq!(found(&code).len(), 3, "{}", code);
    }
}
