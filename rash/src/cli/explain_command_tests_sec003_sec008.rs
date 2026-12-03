use super::*;

// Regression for paiml/bashrs#804: the SEC003 and SEC008 texts were swapped.
// SEC003 is find -exec sh -c with {} (linter/rules/sec003.rs); SEC008 is curl | sh.

#[test]
fn test_issue_804_sec003_text_describes_find_exec() {
    assert!(
        explain_why("SEC003").contains("find -exec"),
        "SEC003 why must describe find -exec: {}",
        explain_why("SEC003")
    );
    assert!(
        explain_fix("SEC003").contains("find -exec") || explain_fix("SEC003").contains("{}"),
        "SEC003 fix must describe the find -exec fix: {}",
        explain_fix("SEC003")
    );
}

#[test]
fn test_issue_804_sec008_text_describes_curl_pipe_sh() {
    assert!(
        explain_why("SEC008").contains("curl"),
        "SEC008 why must describe curl | sh: {}",
        explain_why("SEC008")
    );
    assert!(
        explain_fix("SEC008").contains("curl"),
        "SEC008 fix must describe the curl | sh fix: {}",
        explain_fix("SEC008")
    );
}
