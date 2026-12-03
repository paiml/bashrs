//! RA-4 (#852): labels a shellcheck-drift comparison.
//!
//! A changed shellcheck expectation is reported as `shellcheck changed`; a changed bashrs
//! output is reported as `bashrs regressed`. Both labels are returned when both changed.

/// Labels for one comparison, in the order shellcheck then bashrs.
pub fn drift_findings(shellcheck_changed: bool, bashrs_changed: bool) -> Vec<&'static str> {
    let mut findings = Vec::new();
    if shellcheck_changed {
        findings.push("shellcheck changed");
    }
    if bashrs_changed {
        findings.push("bashrs regressed");
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_852_shellcheck_expectation_change_is_reported() {
        assert_eq!(drift_findings(true, false), vec!["shellcheck changed"]);
    }

    #[test]
    fn test_852_bashrs_output_change_is_reported_as_regression() {
        assert_eq!(drift_findings(false, true), vec!["bashrs regressed"]);
    }

    #[test]
    fn test_852_no_change_reports_nothing() {
        assert!(drift_findings(false, false).is_empty());
    }

    #[test]
    fn test_852_both_changes_report_both_labels() {
        assert_eq!(
            drift_findings(true, true),
            vec!["shellcheck changed", "bashrs regressed"]
        );
    }
}
