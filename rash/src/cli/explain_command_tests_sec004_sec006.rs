use super::*;

// Regression for paiml/bashrs#805: the SEC004, SEC005 and SEC006 texts were shifted by one rule.
// SEC004 is wget/curl without TLS verification (linter/rules/sec004.rs); SEC005 is hardcoded
// secrets (sec005.rs); SEC006 is unsafe temporary file creation (sec006.rs).

#[test]
fn test_issue_805_sec004_text_describes_tls_verification() {
    assert!(
        explain_why("SEC004").contains("TLS"),
        "SEC004 why must describe TLS verification: {}",
        explain_why("SEC004")
    );
    assert!(
        explain_fix("SEC004").contains("TLS") || explain_fix("SEC004").contains("certificate"),
        "SEC004 fix must describe enabling TLS verification: {}",
        explain_fix("SEC004")
    );
}

#[test]
fn test_issue_805_sec005_text_describes_hardcoded_secrets() {
    assert!(
        explain_why("SEC005").to_lowercase().contains("secret"),
        "SEC005 why must describe hardcoded secrets: {}",
        explain_why("SEC005")
    );
    assert!(
        explain_fix("SEC005").to_lowercase().contains("secret"),
        "SEC005 fix must describe a secrets store: {}",
        explain_fix("SEC005")
    );
}

#[test]
fn test_issue_805_sec006_text_describes_temporary_files() {
    assert!(
        explain_why("SEC006")
            .to_lowercase()
            .contains("temporary file"),
        "SEC006 why must describe temporary file creation: {}",
        explain_why("SEC006")
    );
    assert!(
        explain_fix("SEC006").contains("mktemp"),
        "SEC006 fix must describe mktemp: {}",
        explain_fix("SEC006")
    );
    assert!(
        !explain_why("SEC006").contains("777"),
        "SEC006 must not be explained as chmod 777: {}",
        explain_why("SEC006")
    );
}
