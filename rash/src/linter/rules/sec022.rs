//! SEC022: Privilege Escalation Patterns
//!
//! **Rule**: Detect operations that escalate or abuse system privileges:
//! setuid installation, chmod +s, sudoers modification, setcap,
//! docker.sock mount, crontab injection, authorized_keys append,
//! PATH/LD_PRELOAD manipulation.

use crate::linter::constants::Constants;
use crate::linter::shell_words::{Reach, Script, ScriptCommand, WordRole, WRAPPER_COMMANDS};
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
    regex::Regex::new(r">>\s*(?:\S*/)?\.?ssh/authorized_keys").expect("valid regex")
});

static RE_ECHO_FUNC: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?:\bfunction\s+(?:echo|printf)\b|\b(?:echo|printf)\s*\(\s*\))").expect("valid regex")
});

fn line_byte_offset(source: &str, line_num: usize) -> usize {
    source
        .split_inclusive('\n')
        .take(line_num.saturating_sub(1))
        .map(str::len)
        .sum()
}

fn is_pure_single_quoted(raw: &str) -> bool {
    raw.len() >= 2
        && raw.starts_with('\'')
        && raw.ends_with('\'')
        && !raw[1..raw.len() - 1].contains('\'')
}

fn is_bare_command(c: &ScriptCommand, name: &str) -> bool {
    c.words().first().is_some_and(|w| {
        w.role == WordRole::CommandName
            && w.literal == name
            && w.expansions.is_empty()
            && w.substitutions.is_empty()
    })
}

fn script_has_dangerous_cmd(script: &Script<'_>) -> bool {
    script.commands().iter().any(|o| {
        let wrapped = o.words().first().is_some_and(|f| f.role == WordRole::Reserved);
        let wrapper_saturated = o
            .words()
            .iter()
            .filter(|w| w.role == WordRole::Reserved)
            .count()
            >= 8;
        let has_wrapper = o.words().iter().any(|w| {
            let base = w.literal.rsplit('/').next().unwrap_or(&w.literal);
            WRAPPER_COMMANDS.contains(&base)
        });
        let wrapped_dynamic = has_wrapper
            && o.words().iter().any(|w| {
                !w.expansions.is_empty() || !w.substitutions.is_empty() || w.raw.contains("$'")
            });
        if wrapper_saturated || wrapped_dynamic {
            return true;
        }
        o.words().iter().any(|w| {
            let dynamic_cmd = w.role == WordRole::CommandName
                && (!w.expansions.is_empty()
                    || !w.substitutions.is_empty()
                    || w.raw.contains("$'"));
            let bad_builtin = w.role != WordRole::RedirectTarget
                && matches!(
                    w.literal.as_str(),
                    "exec" | "alias" | "eval" | "source" | "enable" | "trap" | "mapfile" | "readarray"
                );
            let bad_dot = w.literal == "."
                && (matches!(w.role, WordRole::CommandName | WordRole::Reserved) || wrapped);
            dynamic_cmd || bad_builtin || bad_dot
        })
    })
}

fn is_inert_authkeys_literal(script: &Script<'_>, source: &str, line_num: usize) -> bool {
    let joined = source.replace("\\\r\n", "").replace("\\\n", "");
    if RE_ECHO_FUNC.is_match(&joined) || script_has_dangerous_cmd(script) {
        return false;
    }
    let line_start = line_byte_offset(source, line_num);
    let line = script.line(line_num);
    let mut matches = RE_AUTHKEYS.find_iter(line).peekable();
    if matches.peek().is_none() {
        return false;
    }
    let commands = script.commands();
    matches.all(|m| {
        let abs_start = line_start + m.start();
        let abs_end = line_start + m.end();
        commands.iter().any(|c| {
            let safe_printer = is_bare_command(c, "echo")
                || (is_bare_command(c, "printf")
                    && c.words()
                        .get(1)
                        .is_some_and(|w| !w.literal.starts_with('-') && !w.raw.contains("$'")));
            let cmd_end = c
                .words()
                .last()
                .map_or(c.start(), |w| w.col.saturating_sub(1) + w.raw.len());
            let followed_by_pipe = source
                .get(cmd_end..)
                .is_some_and(|rest| rest.trim_start_matches([' ', '\t']).starts_with('|'));
            c.reach == Reach::Code
                && safe_printer
                && !followed_by_pipe
                && c.parent.is_none()
                && c.blocks.is_empty()
                && c.redirects.is_empty()
                && !c.guarded
                && commands
                    .iter()
                    .filter(|o| o.reach == Reach::Code && o.pipeline == c.pipeline)
                    .count()
                    == 1
                && c.words()
                    .iter()
                    .all(|w| w.substitutions.is_empty() && w.expansions.is_empty())
                && c.words().iter().skip(1).any(|w| {
                    let w_start = w.col.saturating_sub(1);
                    let w_end = w_start + w.raw.len();
                    is_pure_single_quoted(&w.raw) && w_start < abs_start && abs_end < w_end
                })
        })
    })
}

static RE_LD_PRELOAD: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"LD_PRELOAD=\S+\s+\S+").expect("valid regex"));

static RE_PATH_PREPEND: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?:export\s+)?PATH=/tmp[:/]").expect("valid regex"));

static RE_WORLD_WRITABLE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"chmod\s+(?:777|o\+w)\s+/etc/").expect("valid regex"));

/// Is every append to `authorized_keys` on the line `grep -q key file || printf … key >> file`,
/// with a key that the file proves constant (#1492)?
fn adds_constant_keys_once(script: &Script<'_>, source: &str, line_num: usize) -> bool {
    let constants = Constants::new(script);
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
                && constants.proves(script, text, add.start())
                && asks_for_key(ask, add)
        })
    };
    let start = line_byte_offset(source, line_num);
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
        && asked
            .last()
            .is_some_and(|key| printed.last().is_some_and(|p| p.raw == key.raw))
}

/// Check for privilege escalation patterns.
fn check_basic_priv_esc(line: &str, ln: usize, diagnostics: &mut Vec<Diagnostic>) {
    let rules: [(&regex::Regex, Severity, &str); 6] = [
        (
            &RE_SETUID_INSTALL,
            Severity::Error,
            "Setuid binary installation — privilege escalation risk",
        ),
        (
            &RE_CHMOD_SUID,
            Severity::Error,
            "chmod +s — setuid/setgid bit enables privilege escalation",
        ),
        (
            &RE_SUDOERS,
            Severity::Error,
            "Direct sudoers modification — privilege escalation",
        ),
        (
            &RE_SETCAP,
            Severity::Warning,
            "setcap grants Linux capabilities — privilege escalation risk",
        ),
        (
            &RE_DOCKER_SOCK,
            Severity::Error,
            "Docker socket mount — container escape / host access",
        ),
        (
            &RE_CRONTAB_INJECT,
            Severity::Warning,
            "Crontab modification via pipe — persistence mechanism",
        ),
    ];
    for (re, sev, msg) in rules {
        if re.is_match(line) {
            diagnostics.push(Diagnostic::new(
                "SEC022",
                sev,
                msg,
                Span::new(ln, 1, ln, line.len()),
            ));
        }
    }
}

pub fn check(source: &str) -> LintResult {
    let mut diagnostics = Vec::new();
    let script = source
        .contains("authorized_keys")
        .then(|| Script::new(source));

    for (line_num, line) in source.lines().enumerate() {
        let ln = line_num + 1;
        check_basic_priv_esc(line, ln, &mut diagnostics);

        if RE_AUTHKEYS.is_match(line)
            && !script
                .as_ref()
                .is_some_and(|s| is_inert_authkeys_literal(s, source, ln))
        {
            let (severity, message) = if script
                .as_ref()
                .is_some_and(|s| adds_constant_keys_once(s, source, ln))
            {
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
    fn test_authorized_keys_single_quoted_echo_literal_safe() {
        for script in [
            "echo 'command=\"/usr/local/bin/sync\",no-pty >> ~/.ssh/authorized_keys'\n",
            "printf '%s\\n' 'unobservable: echo key >> ~/.ssh/authorized_keys'\n",
        ] {
            let diags = check(script).diagnostics;
            assert!(
                diags.is_empty(),
                "single-quoted literal should not trigger SEC022: {diags:?}"
            );
        }
    }

    #[test]
    fn test_authorized_keys_bypasses_still_flagged() {
        let must_flag = [
            "echo $'ssh-ed25519 AAAA key\\'' >> ~/.ssh/authorized_keys # '\n",
            "printf '%s\\n' \"$k\" $'#\\'' >> ~/.ssh/authorized_keys # '\n",
            "echo 'echo \"$key\" >> ~/.ssh/authorized_keys' \\\n  | sh\n",
            "echo \"$key\" >> ~/.ssh/authorized_keys\r\n",
            "sudo sh -c 'echo \"$key\" >> /root/.ssh/authorized_keys'\n",
            "eval \"echo key >> ~/.ssh/authorized_keys\"\n",
            "echo '>> ~/.ssh/authorized_keys' | sh\n",
            "echo 'ok' 1>> ~/.ssh/authorized_keys\n",
            "echo \"$(evil)\" '>> ~/.ssh/authorized_keys'\n",
            "echo \"${x+\"'\"}$key\" >> ~/.ssh/authorized_keys # '\n",
            "{\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "eval \"$(\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n)\"\n",
            "printf -v cmd 'echo \"%s\" >> ~/.ssh/authorized_keys' \"$key\"\neval \"$cmd\"\n",
            "printf '-v' cmd 'echo \"%s\" >> ~/.ssh/authorized_keys' \"$key\"\neval \"$cmd\"\n",
            "printf \"-v\" cmd 'echo \"%s\" >> ~/.ssh/authorized_keys' \"$key\"\n",
            "echo 'echo \"$key\" >> ~/.ssh/authorized_keys' | (sh)\n",
            "echo() { eval \"$*\"; }\necho 'printf \"%s\\n\" \"$key\" >> ~/.ssh/authorized_keys'\n",
            "exec > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "eval echo 'ssh-ed25519 AAAA >> ~/.ssh/authorized_keys'\n",
            "eval printf '%s\\n' 'ssh-ed25519 AAAA >> ~/.ssh/authorized_keys'\n",
            "FOO=1 printf -v cmd 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "builtin printf -v cmd 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "coproc echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "eval 'exec > >(sh)'\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "ec\\\nho() { eval \"$*\"; }\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "PATH=/var/tmp/d:/usr/bin env echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "e=exec\n\"$e\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "command -p -p -p -p -p -p -p -p eval 'exec > >(sh)'\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "trap 'trap - DEBUG; exec > >(sh)' DEBUG\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "{\n  command -v } >/dev/null || true\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  A=1 } 2>/dev/null || true\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  time command -v } >/dev/null 2>&1 || true\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  [[ } ]]\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  'time' } 2>/dev/null || true\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  time -p -p } 2>/dev/null || true\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  time case a in a) :;; esac\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "$'\\x65xec' > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "printf $'\\x2dv' cmd 'echo \"%s\" >> ~/.ssh/authorized_keys' \"$key\"\neval \"$cmd\"\n",
            "mapfile -C 'exec > >(sh) #' -c 1 <<< x\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "e=exec\ncommand -p -p -p -p -p -p -p -p \"$e\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "e=exec\nenv -u FOO \"$e\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "echo 'echo \"$key\" >> ~/.ssh/authorized_keys' |& sh\n",
        ];
        for s in must_flag {
            let diags = check(s).diagnostics;
            assert!(
                diags.iter().any(|d| d.severity == Severity::Error),
                "expected SEC022 Error for: {s:?}"
            );
        }
        let crlf_const = "set -eu\r\nKEY='ssh-ed25519 AAAA user@host'\r\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\r\n";
        assert!(
            !check(crlf_const)
                .diagnostics
                .iter()
                .any(|d| d.severity == Severity::Error),
            "CRLF constant-key append must not escalate to SEC022 Error"
        );
    }
}
