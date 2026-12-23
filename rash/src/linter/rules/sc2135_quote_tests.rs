//! SC2135 on lines that hold quoted strings and comments.

use super::check;

fn count(code: &str) -> usize {
    check(code).diagnostics.len()
}

const OWNED_THEN: [&str; 9] = [
    r#"while read -r cop; do if true; then echo "$cop"; fi; done"#,
    r#"while read l; do if [ "$l" ]; then echo a; elif true; then echo b; fi; done"#,
    r#"for f in a b; do if true; then echo "$f"; fi; done"#,
    r#"for f in "a b" 'c'; do if true; then x="$f"; fi; done"#,
    r#"while read l; do echo "x; then y"; if true; then echo b; fi; done"#,
    r#"while read l; do echo "x; then y"; done"#,
    r#"while read l; do echo '$(x) then `y`'; done"#,
    "while true; do echo a; done # then",
    "while true; do if a; then b; fi; done;# done",
];

#[test]
fn test_sc2135_quoted_words_and_comments_ok() {
    let wrong: Vec<&str> = OWNED_THEN
        .iter()
        .copied()
        .filter(|c| count(c) != 0)
        .collect();
    assert!(wrong.is_empty(), "must not report: {wrong:#?}");
}

/// Bash rejects each of these, `for "x"` only when it runs, so the finding
/// must stay.
const BAD_LOOPS: [&str; 17] = [
    r#"while true then echo "x; then y"; done"#,
    "while true then echo 'then'; done",
    r#"while true then echo "$x"; if x; then echo b; fi; done"#,
    r#"while true; then echo "$x"; done"#,
    r#"for i in "a b"; then echo "$i"; done"#,
    r#"while true; do "if" a; then b; fi; done"#,
    r#"while true; do if a; "then" b; then c; "fi"; done"#,
    r#"for "x" in a; do if a; then b; fi; done"#,
    r#"while true; do if a; then b; fi; done"x""#,
    r#"while true; do if a; then b; fi; "x"done"#,
    "while true; do if a; then b; fi; done#x",
    "while true; do if a; then b; fi; # done",
    r#"while true; do if a; then echo "b; fi; done"#,
    r#"while true; do echo "a\"; if a; then echo "; fi; done"#,
    r#"echo "a\"; echo "; while true; then echo b; done; echo \""#,
    r#"echo "${a:-" '"}"; while true; then echo x; done #'"#,
    r#"echo "$[" '"]"; while true; then echo x; done #'"#,
];

#[test]
fn test_sc2135_quotes_and_comments_do_not_hide_a_bad_loop() {
    let missed: Vec<&str> = BAD_LOOPS
        .iter()
        .copied()
        .filter(|c| count(c) == 0)
        .collect();
    assert!(missed.is_empty(), "not reported: {missed:#?}");
}

#[test]
fn test_sc2135_nested_quotes_inside_a_loop_line_still_reported() {
    // In `"${..}"` and `"$[..]"` a quote opens a string of its own, so the next
    // `"` does not close the outer one. Such a line reports as before.
    for open in ["${a:-", "$[", "$(", "`"] {
        let code = format!(r#"while a; do if b; then echo "{open}" ; fi; done"#);
        assert_eq!(count(&code), 1, "must report: {code}");
    }
}

#[test]
fn test_sc2135_unclosed_quote_on_an_earlier_line_keeps_the_finding() {
    let code = "while a; do echo \"x; done\nwhile b; do if c; then d; fi; done\n";
    assert_eq!(count(code), 1, "must report: {code}");
}
