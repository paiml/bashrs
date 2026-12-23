//! Issue #393: `bashrs --version` must name the commit it was built from. A development build
//! says instead that it did not record one (#1360).

use assert_cmd::Command;

#[test]
fn test_version_names_commit_393() {
    let out = Command::cargo_bin("bashrs")
        .unwrap()
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    let first = s.lines().next().unwrap_or("");
    assert!(
        first.starts_with(&format!("bashrs {}", env!("CARGO_PKG_VERSION"))),
        "version line lost: {first}"
    );
    let sha = first
        .split("commit: ")
        .nth(1)
        .map(|r| r.trim_end_matches(')').trim())
        .unwrap_or_else(|| panic!("no `commit: ` in {first:?}"));
    let asked = std::env::var_os("GIT_COMMIT").is_some()
        || std::env::var("BASHRS_REQUIRE_COMMIT").as_deref() == Ok("1");
    if cfg!(debug_assertions) && !asked {
        assert_eq!(sha, "not recorded in development builds");
        return;
    }
    let hex: String = sha.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    assert!(hex.len() >= 7, "commit must be >= 7 hex chars, got {sha:?}");
}
