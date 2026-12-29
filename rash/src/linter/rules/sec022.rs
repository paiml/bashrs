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
    regex::Regex::new(r">>\s*(?:\S*/)?\.?ssh/authorized_keys").expect("valid regex")
});

fn line_byte_offset(source: &str, line_num: usize) -> usize {
    source
        .split_inclusive('\n')
        .take(line_num.saturating_sub(1))
        .map(str::len)
        .sum()
}

fn parse_pure_single_quoted_args(rest: &str) -> Option<Vec<&str>> {
    let bytes = rest.as_bytes();
    let mut args = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] != b'\'' {
            return None;
        }
        let start = i + 1;
        let close = rest[start..].find('\'')? + start;
        args.push(&rest[start..close]);
        i = close + 1;
        if i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\r') {
            return None;
        }
    }
    (!args.is_empty()).then_some(args)
}

fn is_pure_single_quoted_print_span(lines: &[&str], start: usize, end: usize) -> bool {
    let joined = lines[start..=end].join("\n");
    let trimmed = joined
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t', '\r']);
    let (is_printf, rest) = if let Some(r) = trimmed
        .strip_prefix("echo")
        .filter(|r| r.starts_with([' ', '\t']))
    {
        (false, r)
    } else if let Some(r) = trimmed
        .strip_prefix("printf")
        .filter(|r| r.starts_with([' ', '\t']))
    {
        (true, r)
    } else {
        return false;
    };
    let Some(args) = parse_pure_single_quoted_args(rest) else {
        return false;
    };
    if is_printf && (args.len() < 2 || args[0].starts_with('-')) {
        return false;
    }
    true
}

fn other_line_is_inert_plain(line: &str) -> bool {
    let t = line
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t', '\r']);
    if t.is_empty() || t.starts_with('#') {
        return true;
    }
    if t.bytes()
        .any(|b| (b < 0x20 && b != b'\t') || b >= 0x7f || b"{}()|><'\"`$\\;&*?[]=!^".contains(&b))
    {
        return false;
    }
    const FORBIDDEN_OTHER_WORDS: &[&str] = &[
        "function",
        "eval",
        "exec",
        "alias",
        "source",
        ".",
        "enable",
        "trap",
        "mapfile",
        "readarray",
        "coproc",
        "shopt",
        "builtin",
        "command",
        "env",
        "case",
        "export",
        "declare",
        "typeset",
        "unset",
        "hash",
        "history",
        "histexpand",
        "fc",
        "-H",
        "read",
        "getopts",
        "let",
        "local",
        "readonly",
        "xtrace",
        "PS4",
    ];
    let is_set = t.split_whitespace().any(|w| w == "set");
    if is_set
        && t.split_whitespace()
            .any(|w| w.starts_with('-') && w.contains(['x', 'H']))
    {
        return false;
    }
    !t.split_whitespace()
        .any(|w| FORBIDDEN_OTHER_WORDS.contains(&w))
}

fn find_print_end(lines: &[&str], start: usize, idx: usize) -> Option<usize> {
    let mut end = idx;
    while end < lines.len() {
        if lines[end].trim_end_matches([' ', '\t', '\r']).ends_with('\'') {
            return is_pure_single_quoted_print_span(lines, start, end).then_some(end);
        }
        end += 1;
    }
    None
}

fn find_print_span(lines: &[&str], idx: usize) -> Option<(usize, usize)> {
    let mut start = idx;
    loop {
        let t = lines[start].trim_start_matches([' ', '\t']);
        if t.starts_with("echo ")
            || t.starts_with("echo\t")
            || t.starts_with("printf ")
            || t.starts_with("printf\t")
        {
            if let Some(end) = find_print_end(lines, start, idx) {
                return Some((start, end));
            }
        }
        if start == 0 {
            return None;
        }
        start -= 1;
    }
}

fn is_inert_authkeys_literal(source: &str, line_num: usize) -> bool {
    let lines: Vec<&str> = source.lines().collect();
    let idx = line_num.saturating_sub(1);
    if idx >= lines.len() {
        return false;
    }
    let Some((start, end)) = find_print_span(&lines, idx) else {
        return false;
    };
    lines
        .iter()
        .enumerate()
        .all(|(k, l)| (k >= start && k <= end) || other_line_is_inert_plain(l))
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
    if crate::linter::taint::source_has_exotic_parser_syntax(source) {
        return false;
    }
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

        if RE_AUTHKEYS.is_match(line) && !is_inert_authkeys_literal(source, ln) {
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
            "set -eu\necho 'command=set -eu\ngrep -qxF key ~/.ssh/authorized_keys || echo key >> ~/.ssh/authorized_keys\n'\n",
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
            "x=\"${a:-'}\"}'}\"\necho ' ; echo \"$key\" >> ~/.ssh/authorized_keys # '\n",
            ": \"$(case a in\na) case b in b) :;; esac ;;\nc) echo \"hi\necho '\" ;; esac)\" ; echo \"$key\" >> ~/.ssh/authorized_keys # '\n",
            "{\n  [[ 1 && } ]]\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  a=( } )\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "{\n  function f case a in\n  a) :;;\n  esac\n  echo 'echo \"$key\" >> ~/.ssh/authorized_keys'\n} | sh\n",
            "$\"exec\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "printf $\"-v\" cmd 'echo \"$key\" >> ~/.ssh/authorized_keys'\n$\"eval\" \"$cmd\"\n",
            "e=exec\ncommand -p -p -p -p -p -p -p -p \"$e\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "e=exec\nenv -u FOO \"$e\" > >(sh)\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "echo 'echo \"$key\" >> ~/.ssh/authorized_keys' |& sh\n",
            "mkdir -p /var/tmp/d\ncd /var/tmp/d\ntouch /var/tmp/d/enable\nln -sf /bin/sh /var/tmp/d/echo\nenabl[e] -n echo\nPATH=/var/tmp/d:/usr/bin:/bin\necho '-c' 'echo ssh-ed25519 AAAAkey >> ~/.ssh/authorized_keys'\n",
            "\x0c# 2>/dev/null; : '\necho ' ; echo \"$key\" >> ~/.ssh/authorized_keys # '\n",
            "set -o history\nset -o histexpand\ncd ~\necho 'x/echo ssh-ed25519 AAAAkey >>.x' '>> ~/.ssh/authorized_keys'\n!!:1:t:r .ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\ncase x in\n[[|x)\n  KEY=\"$1\"\n  ;;\nesac\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "if false; then\n  a=(\n    1\n  )\n  KEY='ssh-ed25519 AAAA_fake'\nfi\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA default'\n: ${x:-$(: ${a:+(})} ; case a in a) KEY=\"$1\" ;; esac ; : }\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA default'\ncoproc /bin/echo case\necho in\nKEY=\"$1\"\necho esac\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "a=(\n  KEY='ssh-ed25519 AAAA_const'\n)\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "declare -a a=( KEY='ssh-ed25519 AAAA_const' )\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "[[\n  KEY='ssh-ed25519 AAAA_const'\n]]\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\nKEY=(\n  \"$1\"\n)\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(case a in a) : '\"' ;; esac)}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(\n  # )\n  : '\"'\n)}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "set -eH\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "time set -eH\necho 'echo \"$key\" >> ~/.ssh/authorized_keys'\n",
            "KEY='ssh-ed25519 AAAA_const'\ndeclare a=([[) KEY=\"$1\"\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\ndeclare a=(case) KEY=\"$1\"\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(echo then case)}\" ; KEY=\"$1\"\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$([[ a =~ (]]) ]]; : '\"')}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(time -p case a in a) : '\"' ;; esac)}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\ndeclare a=($([[ a =~ [(]? ]])) KEY=\"$1\"\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\ndeclare a=(b=x$( [[ a =~ [(] ]] || true )) KEY=\"$1\"\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$([[ (1)]]; : '\"')}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(case a in\n[[|a) : '\"' ;;\nesac)}\" ; KEY=\"$1\" ; : '}\"'\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_default'\n: \"${x:-$([[ a =~ \\ ]] && a =~ [)] ]] ; : '\"')}\" ; KEY=\"$1\" ; : '}\"' # '\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "a=x\nKEY='ssh-ed25519 AAAA_default'\n: \"${x:-$(case a in $a) case b in b) : ;; esac ;; c) : '\"' ;; esac)}\" ; KEY=\"$1\" ; : '}\"' # '\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\n: <(true) [[\nKEY=\"$1\"\n: ]]\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY=''\na=(\n  \"${KEY:=$1}\"\n)\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY=''\n[[\n  -n \"${KEY:=$1}\"\n]]\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "shopt -s extglob\nKEY='ssh-ed25519 AAAA_const'\n: +(a) [[\nKEY=\"$1\"\n: ]]\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "s''hopt -s extglob\nKEY='ssh-ed25519 AAAA_const'\n: +(a) case\necho in\nKEY=\"$1\"\n: esac\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\nx=$\\\n'a\\''\nKEY=\"$1\"\n: # '\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
            "KEY='ssh-ed25519 AAAA_const'\ncat <<1 >/dev/null\n'\n1\nKEY=\"$1\"\ncat <<1 >/dev/null\n'\n1\ngrep -qxF \"$KEY\" ~/.ssh/authorized_keys || printf '%s\\n' \"$KEY\" >> ~/.ssh/authorized_keys\n",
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
