#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// #845 (UG-10h, first slice): the six depth-3 commands get tool-noun-verb names.
//   comply track discover   -> artifact discover
//   comply track list       -> artifact list
//   installer keyring init  -> keyring init
//   installer keyring add   -> keyring add
//   installer keyring list  -> keyring list
//   installer keyring remove -> keyring remove
// Old names keep working. Uses assert_cmd (MANDATORY per CLAUDE.md).

use assert_cmd::Command;

#[allow(deprecated)]
fn bashrs_cmd() -> Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Each new name must resolve through the CLI: `--help` exits 0 and names its verb.
#[test]
fn renamed_commands_resolve_under_new_names() {
    let cases: &[(&[&str], &str)] = &[
        (&["artifact", "--help"], "discover"),
        (&["artifact", "--help"], "list"),
        (&["artifact", "discover", "--help"], "--scope"),
        (&["artifact", "list", "--help"], "--scope"),
        (&["keyring", "--help"], "init"),
        (&["keyring", "--help"], "add"),
        (&["keyring", "--help"], "list"),
        (&["keyring", "--help"], "remove"),
    ];
    for (args, expect) in cases {
        let out = bashrs_cmd().args(*args).output().expect("run bashrs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "`bashrs {}` must resolve, got:\n{stderr}",
            args.join(" ")
        );
        assert!(
            stdout.contains(expect),
            "`bashrs {}` help must mention {expect}:\n{stdout}",
            args.join(" ")
        );
    }
}

/// Old names are kept as aliases: they still resolve.
#[test]
fn old_names_still_resolve() {
    for args in [
        &["comply", "track", "--help"][..],
        &["installer", "keyring", "--help"][..],
    ] {
        let out = bashrs_cmd().args(args).output().expect("run bashrs");
        assert!(
            out.status.success(),
            "`bashrs {}` must still resolve",
            args.join(" ")
        );
    }
}
