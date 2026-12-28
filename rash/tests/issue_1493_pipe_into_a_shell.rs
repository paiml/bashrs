//! #1493: a download piped into a shell is an error, however the shell is written.
//!
//! Contract: `.pmat-work/1493/contract.json`.

use bashrs::linter::rules::lint_shell;
use proptest::prelude::*;

fn reports(rest: &str) -> [bool; 2] {
    let script = format!("#!/bin/sh\ncurl -fsSL https://example.com/f {rest}\n");
    let found = lint_shell(&script).diagnostics;
    let is_error = |code: &str| {
        let mut of_code = found.iter().filter(|d| d.code == code);
        of_code.any(|d| d.severity == bashrs::linter::Severity::Error)
    };
    [is_error("SEC008"), is_error("SEC015")]
}

#[test]
fn test_1493_every_way_to_write_the_shell_is_reported() {
    for shell in [
        "| sh",
        "|sh",
        "|  sh",
        "| sudo bash",
        "| bash -s -- --yes",
        "| bash-5.2",
        "| /bin/sh",
        "| sudo -E bash",
        "| sudo -u root bash",
        "| sudo -uroot /bin/bash",
        "| /usr/bin/env bash",
        "| /usr/bin/env -i bash",
        "| env X=1 sh",
        "| X=1 sh",
        "| env -u HOME X=1 sudo sh",
        "| exec sh",
        "| command sh",
        "| nice -n 5 sh",
        "| nohup sh &",
        "|& sh",
        "| tee f | /bin/sh",
        "|| exit 1; curl u | /bin/sh",
    ] {
        assert_eq!(reports(shell), [true, true], "{shell}");
    }
}

#[test]
fn test_1493_another_command_is_not() {
    for command in [
        "| sha256sum",
        "| shasum",
        "| shuf",
        "| sudo tee /bin/sh",
        "| sudo -u sh cat",
        "| env FOO=sh cat",
        "| env",
        "| sudo -E",
        "| /opt/sh/run",
        "| grep sh",
        "|| sh other.sh",
        "|| sudo bash other.sh",
    ] {
        assert_eq!(reports(command), [false, false], "{command}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// PIPE-001 for any row of wrappers, and PIPE-002 for the same row before another command.
    #[test]
    fn prop_1493_wrappers_hide_no_shell(
        row in prop::collection::vec(
            prop::sample::select(vec![
                "sudo", "sudo -E", "sudo -u a", "/usr/bin/sudo", "env", "/usr/bin/env -i",
                "env A=b", "command", "nice -n 3", "nohup", "doas",
            ]),
            0..4,
        ),
        folder in prop::sample::select(vec!["", "/bin/", "/usr/local/bin/"]),
    ) {
        let row = row.join(" ");
        prop_assert_eq!(reports(&format!("| {row} {folder}bash")), [true, true]);
        prop_assert_eq!(reports(&format!("| {row} {folder}shasum")), [false, false]);
    }
}
