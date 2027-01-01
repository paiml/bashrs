//! #1464: `bashrs build` either writes a script that prints what the Rust program prints, or refuses
//! the program and names the form. `rustc` is the judge.
//!
//! Contract: `.pmat-work/1464/contract.json`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

include!("fragments/rustc_judges_programs.rs");

#[test]
fn test_1464_printing_forms_match_rustc_or_are_refused() {
    assert_faithful(include_str!("fixtures/issue_1464.txt"), 38);
}

/// The judge itself: it must find a script that differs, a build that should be refused, and a wrong
/// error text.
#[test]
fn test_1464_the_judge_reports_each_kind_of_fault() {
    let judge = |text: &str| fault(&programs(text)[0]);
    let reads_its_name = "## same: name\nfn main() { println!(\"{}\", env(\"HOME\").len()); }\n\
                          fn env(_: &str) -> String { String::new() }\n";
    assert!(judge(reads_its_name).is_some());
    let fine = "fn main() { println!(\"a\"); }\n";
    assert!(judge(&format!("## same: fine\n{fine}")).is_none());
    assert!(judge(&format!("## refused: fine | closure\n{fine}")).is_some());
    let closure = "fn main() { let f = |x: u32| x; println!(\"{}\", f(1)); }\n";
    assert!(judge(&format!("## refused: closure | closure\n{closure}")).is_none());
    assert!(judge(&format!("## refused: closure | struct\n{closure}")).is_some());
}
