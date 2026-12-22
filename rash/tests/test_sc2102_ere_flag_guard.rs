//! Pins `has_ere_flag` in the SC2102 rule: a `grep` word is an ERE flag only
//! when it is a single-dash option with `E` or `P` after its first character.
//! Long options (`--…`) and non-flag words are not ERE flags, so a `+` range
//! in such a `grep` line is still flagged. Driven through the public
//! `sc2102::check` entry point.

use bashrs::linter::rules::sc2102::check;

fn sc2102_count(source: &str) -> usize {
    check(source).diagnostics.len()
}

#[test]
fn long_option_with_e_or_p_is_not_an_ere_flag() {
    // `--exclude=PATCH` holds P and `--include=README` holds E, but a long
    // option is never an ERE flag, so the `+` range is still reported.
    assert_eq!(sc2102_count("grep --exclude=PATCH '[0-9]+' file.txt"), 1);
    assert_eq!(sc2102_count("grep --include=README '[0-9]+' docs"), 1);
}

#[test]
fn non_flag_word_with_e_or_p_is_not_an_ere_flag() {
    // `README.md` and `APPS` hold E or P after the first character, but they
    // are file operands, not flags, so the `+` range is still reported.
    assert_eq!(sc2102_count("grep '[0-9]+' README.md"), 1);
    assert_eq!(sc2102_count("grep '[0-9]+' APPS"), 1);
}

#[test]
fn single_dash_combined_flag_with_e_or_p_is_an_ere_flag() {
    // `-cE` and `-oP` carry E or P after the dash, so the line is ERE and the
    // `+` is a valid quantifier: no diagnostic.
    assert_eq!(sc2102_count("grep -cE '[0-9]+' file.txt"), 0);
    assert_eq!(sc2102_count("grep -oP '[0-9]+' file.txt"), 0);
}
