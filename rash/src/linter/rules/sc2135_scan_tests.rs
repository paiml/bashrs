//! SC2135 on one-line loops with pipes, `&&` and `$x`.

use super::check;

const OWNED: [&str; 4] = [
    r#"printf '%s\n' "$rows" | while read -r cop; do if has "$cop" && ! up $cop; then echo "$cop"; fi; done"#,
    "while read l; do if a; then echo $l; fi; done",
    "while true; do if x; y; then z; fi; done",
    "until a; do if b || c; then while d; do e; done; elif f; then g; else h; fi; done | sort",
];

#[test]
fn test_sc2135_loops_with_expansions_ok() {
    let wrong: Vec<_> = OWNED
        .iter()
        .filter(|c| !check(c).diagnostics.is_empty())
        .collect();
    assert!(wrong.is_empty(), "must not report: {wrong:#?}");
}

/// Bash rejects each of these, so the finding must stay.
const MISPLACED: [&str; 7] = [
    "while $a; then b; done",
    "while $a; if b; then c; fi; done",
    "while $a; do if b then c; fi; done",
    "while $a; do echo if b; then c; fi; done",
    "while $a; do if x | ! y; then z; fi; done",
    "while $a; do if b[; then c; fi; done",
    "while $a; do if b; then c; fi; done | ",
];

#[test]
fn test_sc2135_misplaced_keywords_still_reported() {
    let missed: Vec<_> = MISPLACED
        .iter()
        .filter(|c| check(c).diagnostics.is_empty())
        .collect();
    assert!(missed.is_empty(), "not reported: {missed:#?}");
}
