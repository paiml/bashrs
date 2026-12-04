//! Issue #718 (C2): printing the paiml.com help line makes no network call.
//!
//! The line is printed from a static clap `after_help` / `version` string. This
//! test runs the real `bashrs` binary inside a fresh network namespace
//! (`unshare -rn`), which has no interfaces other than loopback, so any attempt
//! to reach the network fails. The help text must still print in full.
//!
//! Skipped (with a message on stderr) where unprivileged user namespaces are
//! unavailable, so the check never reports a false red on such hosts.

use assert_cmd::Command;

/// True when `unshare -rn` can create a network namespace on this host.
fn no_network_sandbox_available() -> bool {
    Command::new("unshare")
        .args(["-rn", "true"])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Run `bashrs <flag>` inside a no-network namespace and return its stdout.
fn run_sandboxed(flag: &str) -> String {
    let bashrs = assert_cmd::cargo::cargo_bin("bashrs");
    let out = Command::new("unshare")
        .arg("-rn")
        .arg(&bashrs)
        .arg(flag)
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .output()
        .expect("failed to launch unshare");
    assert!(
        out.status.success(),
        "{flag} failed inside no-network namespace: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn test_718_paiml_line_no_network_help_c2() {
    if !no_network_sandbox_available() {
        eprintln!("skipped: unshare -rn unavailable (no unprivileged netns)");
        return;
    }
    let text = run_sandboxed("--help");
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "paiml.com",
        "--help inside no-network namespace must end with paiml.com, got {last:?}"
    );
}

#[test]
fn test_718_paiml_line_no_network_version_c2() {
    if !no_network_sandbox_available() {
        eprintln!("skipped: unshare -rn unavailable (no unprivileged netns)");
        return;
    }
    let text = run_sandboxed("--version");
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "paiml.com",
        "--version inside no-network namespace must end with paiml.com, got {last:?}"
    );
}
