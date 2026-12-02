//! Arithmetic parity with ShellCheck 0.8.0 (#702): `$((...))` reports SC2004
//! only; the `((...))` command form keeps SC2245 and SC2285.

#![allow(clippy::unwrap_used)]

use bashrs::linter::rules::lint_shell;

fn codes(src: &str) -> Vec<String> {
    lint_shell(src)
        .diagnostics
        .iter()
        .map(|d| d.code.clone())
        .collect()
}

#[test]
fn test_dollar_arith_expansion_has_no_sc2245_sc2285_sc2309() {
    let c = codes("echo \"$(( $a + 1 ))\"\n");
    assert!(c.iter().any(|x| x == "SC2004"), "{c:?}");
    for bad in ["SC2245", "SC2285", "SC2309"] {
        assert!(c.iter().all(|x| x != bad), "{bad} must not fire: {c:?}");
    }
}

#[test]
fn test_command_arith_form_still_reports_sc2245_and_sc2285() {
    let c = codes("(( $count + 1 ))\n");
    assert!(c.iter().any(|x| x == "SC2245"), "{c:?}");
    assert!(c.iter().any(|x| x == "SC2285"), "{c:?}");
}
