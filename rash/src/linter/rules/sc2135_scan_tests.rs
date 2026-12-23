//! SC2135 on one-line loops with pipes, `&&` and `$x`.

use super::check;

const OWNED: [&str; 11] = [
    "for f in $(ls); do if a; then b $f; fi; done 2>/dev/null",
    "for f in $(ls); do if a; then b $f; fi 2>&1; done >x 2>&1",
    r#"bad=$(printf '%s\n' "$rows" | while IFS=$'\t' read -r cop sock; do if tmux -L "$sock" has 2>/dev/null && ! up "pull@$cop.timer"; then echo "$cop"; fi; done)"#,
    "for f in $(ls); do if a; then b $f; fi; done | sort",
    "a && for f in *.txt; do if b >x 2>&1; then c < $f; fi; done > out",
    "for f in; do if $(a); then b; fi; done",
    r"while a; do if b $'\'' c; then d; fi; done",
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
const MISPLACED: [&str; 20] = [
    "x=$(while a; do if b; then c; fi; done",
    "while $a; do if b; then c; fi; done)",
    "while $a; do if$(b); then c; fi; done",
    "while $a; do >x if b; then c; fi; done",
    "while $a; do if b > ; then c; fi; done",
    "while $a; do if b; then c; fi > x y; done",
    "while $a; do if $(b; then c; fi); done",
    "for f in $a | b; do if c; then d; fi; done",
    "for f in $a; b; do if c; then d; fi; done",
    "for f in $a > x; do if c; then d; fi; done",
    "while $a; do if b; then c $$'\\' ) '; fi; done",
    "while $a; do if b; then c; fi > 2>x; done",
    "for f $a; do if c; then d; fi; done",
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
