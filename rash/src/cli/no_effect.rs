//! Options that are accepted, and do nothing (#1417)

/// Names on stderr each option that the user has set and that has no effect.
///
/// The name may go on after the option: "--runtime` without `--dockerfile".
pub(crate) fn warn(options: &[(&str, bool)]) {
    for (option, _) in options.iter().filter(|(_, is_set)| *is_set) {
        eprintln!("warning: `{option}` has no effect");
    }
}
