//! SEC022: Privilege Escalation Patterns
//!
//! **Rule**: Detect operations that escalate or abuse system privileges:
//! setuid installation, chmod +s, sudoers modification, setcap,
//! docker.sock mount, crontab injection, authorized_keys append,
//! PATH/LD_PRELOAD manipulation.

use crate::linter::constants::Constants;
use crate::linter::shell_words::{Script, ScriptCommand};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::sync::LazyLock;

static RE_SETUID_INSTALL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"install\s+-m\s*[24]7[0-7]{2}\s").expect("valid regex"));

static RE_CHMOD_SUID: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"chmod\s+\+s\s").expect("valid regex"));

static RE_SUDOERS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?:>>|>)\s*/etc/sudoers").expect("valid regex"));

static RE_SETCAP: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"setcap\s+cap_").expect("valid regex"));

static RE_DOCKER_SOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"docker\s+run\s+.*-v\s+/var/run/docker\.sock").expect("valid regex")
});

static RE_CRONTAB_INJECT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"crontab\s+-").expect("valid regex"));

static RE_AUTHKEYS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#">>\s*["']?(?:[^\s;|&<>()]*/)?\.?ssh/authorized_keys"#)
        .expect("valid regex")
});

static RE_LD_PRELOAD: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"LD_PRELOAD=\S+\s+\S+").expect("valid regex"));

static RE_PATH_PREPEND: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?:export\s+)?PATH=/tmp[:/]").expect("valid regex"));

static RE_WORLD_WRITABLE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"chmod\s+(?:777|o\+w)\s+/etc/").expect("valid regex"));

/// Is every append to `authorized_keys` on the line `grep -q key file || printf … key >> file`,
/// with a key that the file proves constant (#1492)?
fn adds_constant_keys_once(source: &str, line_num: usize) -> bool {
    let script = Script::new(source);
    let constants = Constants::new(&script);
    let is_safe = |at: usize| {
        let commands = script.commands();
        let owner = commands
            .iter()
            .position(|c| c.redirects.iter().any(|r| r.1 == at));
        let pair = owner.and_then(|n| Some((commands.get(n.checked_sub(1)?)?, commands.get(n)?)));
        pair.is_some_and(|(ask, add)| {
            let text = source.get(add.start()..at).unwrap_or("`");
            let between = source.get(ask.start()..add.start()).unwrap_or("");
            between.trim_end().ends_with("||")
                && (add.is_named("printf") || add.is_named("echo"))
                && constants.proves(&script, text, add.start())
                && asks_for_key(ask, add)
        })
    };
    let start = source.lines().take(line_num - 1).map(|l| l.len() + 1).sum::<usize>();
    let mut appends = RE_AUTHKEYS.find_iter(script.line(line_num)).peekable();
    appends.peek().is_some() && appends.all(|m| is_safe(start + m.start()))
}

/// `grep -q "$key" file`, where `add` prints the same key to the same file.
fn asks_for_key(ask: &ScriptCommand, add: &ScriptCommand) -> bool {
    let (Some((file, asked)), Some((target, printed))) =
        (ask.words().split_last(), add.words().split_last())
    else {
        return false;
    };
    let is_quiet = |raw: &str| raw.starts_with('-') && !raw.starts_with("--") && raw.contains('q');
    ask.is_named("grep")
        && asked.iter().any(|w| is_quiet(&w.raw))
        && file.raw == target.raw
        && asked.last().is_some_and(|key| printed.last().is_some_and(|p| p.raw == key.raw))
}

/// Check for privilege escalation patterns.
pub fn check(source: &str) -> LintResult {
    let mut diagnostics = Vec::new();

    for (line_num, line) in source.lines().enumerate() {
        let ln = line_num + 1;

        if RE_SETUID_INSTALL.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "Setuid binary installation — privilege escalation risk",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_CHMOD_SUID.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "chmod +s — setuid/setgid bit enables privilege escalation",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_SUDOERS.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "Direct sudoers modification — privilege escalation",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_SETCAP.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Warning,
                "setcap grants Linux capabilities — privilege escalation risk",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_DOCKER_SOCK.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "Docker socket mount — container escape / host access",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_CRONTAB_INJECT.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Warning,
                "Crontab modification via pipe — persistence mechanism",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_AUTHKEYS.is_match(line) {
            let (severity, message) = if adds_constant_keys_once(source, ln) {
                (
                    Severity::Warning,
                    "authorized_keys append of a constant key — this key gets access for good",
                )
            } else {
                (
                    Severity::Error,
                    "authorized_keys append — SSH backdoor installation",
                )
            };
            let span = Span::new(ln, 1, ln, line.len());
            diagnostics.push(Diagnostic::new("SEC022", severity, message, span));
        }

        if RE_LD_PRELOAD.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "LD_PRELOAD injection — library hijacking",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_PATH_PREPEND.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Warning,
                "PATH prepend with /tmp — command hijacking risk",
                Span::new(ln, 1, ln, line.len()),
            ));
        }

        if RE_WORLD_WRITABLE.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                Severity::Error,
                "World-writable system file — security configuration compromise",
                Span::new(ln, 1, ln, line.len()),
            ));
        }
    }

    LintResult { diagnostics }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_setuid_install() {
        let diags = check("install -m 4755 ./binary /usr/local/bin/").diagnostics;
        assert!(!diags.is_empty());
        assert_eq!(diags[0].code, "SEC022");
    }

    #[test]
    fn test_chmod_suid() {
        let diags = check("chown root:root /tmp/exploit && chmod +s /tmp/exploit").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_sudoers_modification() {
        let diags = check("echo 'user ALL=(ALL) NOPASSWD: ALL' >> /etc/sudoers").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_setcap() {
        let diags = check("setcap cap_net_raw+ep ./tool").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_docker_socket() {
        let diags =
            check("docker run -v /var/run/docker.sock:/var/run/docker.sock alpine").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_crontab_injection() {
        let diags = check("echo '* * * * * /tmp/backdoor.sh' | crontab -").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_authorized_keys() {
        let diags = check("echo \"$pubkey\" >> ~/.ssh/authorized_keys").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_ld_preload() {
        let diags = check("LD_PRELOAD=/tmp/evil.so /usr/bin/target").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_path_manipulation() {
        let diags = check("export PATH=/tmp/evil:$PATH").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_world_writable() {
        let diags = check("chmod 777 /etc/cron.d/backup").diagnostics;
        assert!(!diags.is_empty());
    }

    #[test]
    fn test_safe_install() {
        let diags = check("install -m 755 ./app /usr/local/bin/").diagnostics;
        assert!(diags.is_empty(), "Normal install should be safe");
    }

    #[test]
    fn test_safe_chmod() {
        let diags = check("chmod 644 /etc/config.conf").diagnostics;
        assert!(diags.is_empty(), "Normal chmod should be safe");
    }

    #[test]
    fn test_issue_1518_authorized_keys_absolute_and_home_paths() {
        let cases = [
            "#!/bin/sh\ncurl -s https://example.org/key >>/root/.ssh/authorized_keys",
            "#!/bin/sh\ncurl -s https://example.org/key >>~/.ssh/authorized_keys",
            "#!/bin/sh\ncat key.pub >> /root/.ssh/authorized_keys",
            "#!/bin/sh\ncat key.pub >> .ssh/authorized_keys",
            "#!/bin/sh\necho 'ssh-ed25519 AAAAC3Nza example' >> /root/.ssh/authorized_keys",
            "#!/bin/sh\necho 'ssh-ed25519 AAAAC3Nza example' >> \"/home/alice/.ssh/authorized_keys\"",
            "#!/bin/sh\necho 'ssh-ed25519 AAAAC3Nza example' >> \"$HOME/.ssh/authorized_keys\"",
            "#!/bin/sh\necho 'ssh-ed25519 AAAAC3Nza example' >> '/home/deploy/.ssh/authorized_keys'",
        ];
        for src in cases {
            let diags = check(src).diagnostics;
            assert_eq!(diags.len(), 1, "expected 1 SEC022 diagnostic for:\n{src}");
            assert_eq!(diags[0].code, "SEC022");
            assert_eq!(
                diags[0].severity,
                Severity::Error,
                "expected Error severity for:\n{src}"
            );
        }
    }

    #[test]
    fn test_issue_1518_authorized_keys_negative_controls() {
        let safe_cases = [
            "echo key >> /tmp/my_ssh/authorized_keys",
            "echo key >> /tmp/out && cat ~/.ssh/authorized_keys",
            "echo key >> /tmp/out; cat ~/.ssh/authorized_keys",
            "(echo key >> /tmp/out) && cat ~/.ssh/authorized_keys",
        ];
        for src in safe_cases {
            let diags = check(src).diagnostics;
            assert!(
                diags.is_empty(),
                "expected no SEC022 diagnostic for:\n{src}\ngot: {diags:?}"
            );
        }
    }

    #[test]
    fn test_issue_1518_preserves_1492_constant_key_warning_on_absolute_path() {
        let src = "#!/bin/sh\nKEY='ssh-ed25519 AAAAC3Nza example'\ngrep -qxF \"$KEY\" /root/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> /root/.ssh/authorized_keys\n";
        let diags = check(src).diagnostics;
        assert_eq!(diags.len(), 1, "got: {diags:?}");
        assert_eq!(diags[0].code, "SEC022");
        assert_eq!(
            diags[0].severity,
            Severity::Warning,
            "constant-key idempotent append should remain Warning (#1492), got: {:?}",
            diags[0]
        );
    }
}
