//! Pins `has_closing_keyword` in the REPL multi-line detector: a closing
//! keyword (`fi`, `done`, `esac`) closes its block only as an exact word,
//! after trailing semicolons are trimmed. Driven through the public
//! `is_incomplete` entry point.

use bashrs::repl::multiline::is_incomplete;

#[test]
fn closing_keyword_fi_exact_word() {
    // `fi` as a standalone word closes an `if` block
    assert!(!is_incomplete("if true; then echo hi; fi"));
    // A trailing semicolon after the closing keyword is stripped first
    assert!(!is_incomplete("if false; then echo yo; fi;"));
}

#[test]
fn closing_keyword_fi_prefix_does_not_close() {
    // One step under the keyword: `fin` is not `fi`
    assert!(is_incomplete("if true; then echo fin"));
    // Keyword as a prefix of a longer word does not close the block
    assert!(is_incomplete("if true; then echo fiddle"));
}

#[test]
fn closing_keyword_done_with_semicolon() {
    assert!(!is_incomplete("for i in 1 2; do echo $i; done;"));
    assert!(!is_incomplete("while read x; do echo x; done;"));
}

#[test]
fn closing_keyword_done_inside_word_does_not_close() {
    // `undone` contains `done` but is not the word `done`
    assert!(is_incomplete("while read x; do echo undone"));
    assert!(is_incomplete("until read x; do echo mydone"));
}

#[test]
fn closing_keyword_until_semicolon_closes() {
    assert!(!is_incomplete("until false; do echo wait; done;"));
}

#[test]
fn closing_keyword_esac_with_semicolon_closes() {
    assert!(!is_incomplete("case $v in foo) echo bar;; esac;"));
    assert!(!is_incomplete("case $v in foo) echo bar;; esac"));
}

#[test]
fn closing_keyword_esac_prefix_does_not_close() {
    // A word that merely starts with `esac` is not the closing keyword
    assert!(is_incomplete("case esac_mode in"));
    assert!(is_incomplete("case $v in foo) echo bar;; esacx"));
}
