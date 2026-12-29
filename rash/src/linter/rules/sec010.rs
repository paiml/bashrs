//! SEC010: Path Traversal Vulnerabilities
//!
//! **Rule**: Detect path traversal risks in file operations
//!
//! **Why this matters**:
//! Path traversal vulnerabilities allow attackers to access files outside intended directories
//! by using sequences like `../` or absolute paths. This can lead to unauthorized file access,
//! data theft, or system compromise.
//!
//! **Auto-fix**: Manual review required (context-dependent validation needed)
//!
//! ## Examples
//!
//! ❌ **CRITICAL VULNERABILITY**:
//! ```bash
//! # Dangerous - user could provide "../../../../etc/passwd"
//! cp "$USER_FILE" /destination/
//! cat "$INPUT_PATH"
//! tar -xf "$ARCHIVE"  # Could extract outside intended directory
//!
//! # Dangerous - no validation of path
//! mkdir -p "$USER_DIR"
//! cd "$USER_PATH"
//! ```
//!
//! ✅ **SAFE ALTERNATIVES**:
//! ```bash
//! # Validate path doesn't contain ../
//! if [[ "$USER_FILE" == *".."* ]] || [[ "$USER_FILE" == /* ]]; then
//!     echo "Invalid path" >&2
//!     exit 1
//! fi
//! cp "$USER_FILE" /destination/
//!
//! # Use realpath to resolve and validate
//! REAL_PATH=$(realpath -m "$USER_FILE")
//! if [[ "$REAL_PATH" != /safe/base/path/* ]]; then
//!     echo "Path outside allowed directory" >&2
//!     exit 1
//! fi
//! ```

use crate::linter::taint::{self, TaintKind, TaintMap};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// File operation commands that are path traversal vectors
const FILE_OPS: &[&str] = &["cp", "mv", "cat", "tar", "unzip", "rm", "mkdir", "cd", "ln"];

/// Patterns that indicate potential path traversal
const TRAVERSAL_PATTERNS: &[&str] = &[
    "..",  // Parent directory reference
    "../", // Parent directory path
    "/..", // Absolute parent reference
];

/// Check file operations for path traversal risks.
///
/// GH-227: a file operation is a traversal risk only when the path expression
/// can be influenced from outside the script. The old implementation asked
/// `contains_unvalidated_variable` alone, which matched `mkdir -p "$OUT_DIR"`
/// on the substring `DIR` even for a literal path.
fn check_file_ops(line: &str, line_num: usize, taint: &TaintMap, result: &mut LintResult) {
    let kind = taint.line_taint(line_num, line);
    if kind == TaintKind::Clean {
        return;
    }
    for file_op in FILE_OPS {
        let Some(cmd_col) = find_command(line, file_op) else {
            continue;
        };
        if !contains_unvalidated_variable(line, file_op, kind) {
            continue;
        }
        let span = Span::new(line_num + 1, cmd_col + 1, line_num + 1, line.len());
        let diag = Diagnostic::new(
            "SEC010",
            severity_for(kind),
            format!(
                "Path traversal risk in {} - validate paths don't contain '..' or start with '/'",
                file_op
            ),
            span,
        );
        result.add(diag);
        break;
    }
}

/// GH-227: grade the severity by provenance.
///
/// Proven external input reaching an unguarded path is a vulnerability and
/// keeps exit code 2. A variable this file never assigns is a *guess* about
/// the environment, and a guess must not break a build.
fn severity_for(kind: TaintKind) -> Severity {
    match kind {
        TaintKind::External => Severity::Error,
        _ => Severity::Warning,
    }
}

/// Check for explicit traversal patterns (e.g. ".." in literal paths)
fn check_traversal_patterns(line: &str, line_num: usize, result: &mut LintResult) {
    if !contains_file_operation(line)
        || line.contains("BASH_SOURCE")
        || line.contains("dirname")
        || is_validation_context(line)
    {
        return;
    }
    let Some(pos) = TRAVERSAL_PATTERNS.iter().find_map(|p| line.find(p)) else {
        return;
    };
    let span = Span::new(line_num + 1, pos + 1, line_num + 1, line.len());
    result.add(Diagnostic::new(
        "SEC010",
        Severity::Warning,
        "Path contains traversal sequence '..' - ensure this is intentional and validated",
        span,
    ));
}

/// Check for path traversal vulnerabilities
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let taint = taint::analyze(source);
    // GH-227: the body of a quoted heredoc is data, not shell. The taint pass
    // deliberately ignores it, so the rule must ignore it too — otherwise a
    // variable "assigned" inside the body reads as unknown-provenance and the
    // rule fires on a line the script never executes.
    let heredoc_body = crate::linter::heredoc::quoted_heredoc_lines(source);

    let mut cwd = CwdTaint::default();
    let (mut in_child_script, mut child_had_file_op) = (false, false);
    for (line_num, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if in_child_script {
            child_had_file_op |= contains_child_file_op(line.split_once('\'').map_or(line, |(b, _)| b));
            let masked = mask_child_shell_line(line, &mut in_child_script);
            if !in_child_script {
                if !masked.trim().is_empty() {
                    check_file_ops(&masked, line_num, &taint, &mut result);
                    check_traversal_patterns(&masked, line_num, &mut result);
                    track_cwd_taint(&masked, line_num, &taint, &mut cwd, &mut result);
                    if child_had_file_op && taint.line_taint(line_num, &masked) == TaintKind::External {
                        result.add(Diagnostic::new("SEC010", Severity::Error, "Path traversal risk in sh -c - tainted argument passed to child file operation", Span::new(line_num + 1, 1, line_num + 1, line.len())));
                    }
                }
                child_had_file_op = false;
            }
            continue;
        }
        if trimmed.starts_with('#') || is_heredoc_pattern(line) || heredoc_body.contains(&(line_num + 1)) { continue; }
        let masked = mask_child_shell_line(line, &mut in_child_script);
        if in_child_script { child_had_file_op = line.rfind('\'').is_some_and(|i| contains_child_file_op(&line[i + 1..])); }
        check_file_ops(&masked, line_num, &taint, &mut result);
        check_traversal_patterns(line, line_num, &mut result);
        track_cwd_taint(&masked, line_num, &taint, &mut cwd, &mut result);
    }

    result
}

/// GH-336 (multi-line): an unvalidated `cd "$VAR"` leaves the working directory
/// attacker-influenced for every later line, until a `cd` to a literal path.
/// The per-line check cannot see that, so a later `rm` whose operands are
/// relative literals is flagged here, at the severity of the `cd`'s taint.
#[derive(Default)]
struct CwdTaint {
    kind: Option<TaintKind>,
}

fn track_cwd_taint(
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    cwd: &mut CwdTaint,
    result: &mut LintResult,
) {
    let Some(cd_col) = find_command(line, "cd") else {
        if let (Some(kind), Some(rm_col)) = (cwd.kind, find_command(line, "rm")) {
            let args = line.get(rm_col + 2..).unwrap_or("");
            // Strip quotes so `rm -rf "/tmp/x"` is read as absolute, not relative.
            let operands: Vec<&str> = args
                .split_whitespace()
                .filter(|t| !t.starts_with('-'))
                .map(|t| t.trim_matches(|c| c == '"' || c == '\''))
                .collect();
            let relative_literal = !operands.is_empty()
                && operands
                    .iter()
                    .all(|t| !t.contains('$') && !t.starts_with('/') && !t.starts_with('~'));
            if relative_literal {
                let span = Span::new(line_num + 1, rm_col + 1, line_num + 1, line.len());
                result.add(Diagnostic::new(
                    "SEC010",
                    severity_for(kind),
                    "Path traversal risk in rm - working directory was changed by an unvalidated cd on an earlier line",
                    span,
                ));
            }
        }
        return;
    };
    let args = line.get(cd_col + 2..).unwrap_or("");
    let target = args
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|'))
        .find(|t| !t.is_empty())
        .unwrap_or("");
    if target.contains('$') {
        let kind = taint.line_taint(line_num, line);
        if kind != TaintKind::Clean {
            cwd.kind = Some(kind);
        }
    } else {
        cwd.kind = None;
    }
}

fn contains_child_file_op(l: &str) -> bool {
    contains_file_operation(l) || find_command(l, "chmod").is_some() || find_command(l, "chown").is_some()
}
fn scan_code_prefix(line: &str, limit: usize) -> (usize, bool) {
    let (b, mut q, mut i, end) = (line.as_bytes(), None::<u8>, 0, limit.min(line.len()));
    while i < end {
        match q {
            Some(b'"') if b[i] == b'\\' => i += 1,
            Some(c) if b[i] == c => q = None,
            Some(_) => {}
            None if b[i] == b'\\' => i += 1,
            None if b[i] == b'\'' || b[i] == b'"' => q = Some(b[i]),
            None if b[i] == b'#' && (i == 0 || b[i - 1].is_ascii_whitespace()) => return (i, false),
            None => {}
        }
        i += 1;
    }
    (end, q.is_none())
}
/// GH-528: mask single-quoted `sh -c` / `bash -c` scripts (single-line and multi-line).
fn mask_child_shell_line(line: &str, in_child: &mut bool) -> String {
    static CHILD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\b(?:ba|da|z|k)?sh\s+-[a-zA-Z]*c[a-zA-Z]*\s+'([^']*)'").unwrap());
    static CHILD_OPEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\b(?:ba|da|z|k)?sh\s+-[a-zA-Z]*c[a-zA-Z]*\s+'([^']*)$").unwrap());
    let (mut out, mut scan_from) = (line.to_string(), 0);
    if *in_child {
        let Some(close) = line.find('\'') else { return " ".repeat(line.len()); };
        out.replace_range(0..=close, &" ".repeat(close + 1));
        *in_child = false;
        scan_from = close + 1;
    }
    let mut last_end = scan_from;
    for caps in CHILD.captures_iter(&line[scan_from..]) {
        let (m0, body) = (caps.get(0).expect("g0"), caps.get(1).expect("g1"));
        if scan_code_prefix(line, scan_from + m0.start()).1 {
            out.replace_range(scan_from + body.start()..scan_from + body.end(), &" ".repeat(body.len()));
            last_end = scan_from + m0.end();
        }
    }
    if let Some(caps) = CHILD_OPEN.captures(&line[last_end..]) {
        let (m0, body) = (caps.get(0).expect("g0"), caps.get(1).expect("g1"));
        if scan_code_prefix(line, last_end + m0.start()).1 {
            out.replace_range(last_end + body.start()..last_end + body.end(), &" ".repeat(body.len()));
            *in_child = true;
        }
    }
    out
}

/// Find a command in a line (word boundary detection)
fn find_command(line: &str, cmd: &str) -> Option<usize> {
    if let Some(pos) = line.find(cmd) {
        let before_ok = if pos == 0 {
            true
        } else {
            let char_before = line.chars().nth(pos - 1);
            matches!(char_before, Some(' ' | '\t' | ';' | '&' | '|' | '(' | '\n'))
        };

        let after_idx = pos + cmd.len();
        let after_ok = if after_idx >= line.len() {
            true
        } else {
            let char_after = line.chars().nth(after_idx);
            matches!(char_after, Some(' ' | '\t' | ';' | '&' | '|' | ')'))
        };

        if before_ok && after_ok {
            return Some(pos);
        }
    }
    None
}

/// Issue #73: Known-safe patterns that should not trigger SEC010
// These are checked as exact variable names (with $ or ${} wrapper)
const SAFE_VAR_PATTERNS: &[&str] = &[
    "$PWD",        // Current directory is intentional
    "${PWD}",      // Current directory is intentional
    "$HOME",       // User's home directory is safe
    "${HOME}",     // User's home directory is safe
    "$TMPDIR",     // Temp directory is safe
    "${TMPDIR}",   // Temp directory is safe
    "BASH_SOURCE", // Script's own directory is safe
    "dirname",     // dirname of script is safe
    "XDG_",        // XDG directories are safe
];

/// Substrings that suggest untrusted or user-provided input.
///
/// GH-227 note: this is a NAME heuristic over the whole line, not a dataflow
/// fact. It is now only one of two necessary conditions — `check_file_ops`
/// also requires `crate::linter::taint` to say the line can be influenced from
/// outside the script.
const USER_INPUT_PATTERNS: &[&str] = &[
    "USER",      // USER_FILE, USER_PATH, etc.
    "INPUT",     // INPUT_PATH, INPUT_FILE, etc.
    "UPLOAD",    // Uploaded files
    "ARCHIVE",   // Archive files (could be user-provided)
    "UNTRUSTED", // Explicitly untrusted
    "EXTERNAL",  // External input
    "REMOTE",    // Remote data
    "ARG",       // Command line arguments
    "NAME",      // Could be user-provided name
    "FILE",      // Generic file variables
    "PATH",      // Generic path variables (but not PATH env var)
    "DIR",       // Generic directory variables
];

/// Issue #73: the line uses only patterns known to be safe.
fn is_known_safe_line(line: &str) -> bool {
    if SAFE_VAR_PATTERNS.iter().any(|p| line.contains(p)) {
        return true;
    }
    // Script directory parent (..) with BASH_SOURCE is intentional:
    // `cd "$(dirname "${BASH_SOURCE[0]}")/.."`
    line.contains("dirname") && line.contains("..")
}

/// Every `PATH` mention on the line is the `PATH` environment variable.
fn only_path_env_var(line: &str) -> bool {
    if !line.contains("$PATH") && !line.contains("${PATH}") {
        return false;
    }
    let path_count = line.matches("PATH").count();
    let dollar_path_count = line.matches("$PATH").count() + line.matches("${PATH}").count();
    path_count == dollar_path_count
}

/// Check if line contains unvalidated variable in file operation
fn contains_unvalidated_variable(line: &str, _cmd: &str, kind: TaintKind) -> bool {
    // Look for variable usage: $VAR, ${VAR}, "$VAR"
    if !line.contains('$') {
        return false;
    }

    if is_known_safe_line(line) || only_path_env_var(line) {
        return false;
    }

    // GH-336: proven External taint is the signal; do not also demand that the
    // line's text happen to contain a suspicious substring (the old whole-line
    // heuristic matched "ARG" inside "cargo" and so keyed on the command).
    if kind == TaintKind::External {
        return true;
    }

    // Otherwise the NAME heuristic, applied to the variable names only.
    let names = variable_names_text(line).to_uppercase();
    USER_INPUT_PATTERNS
        .iter()
        .any(|pattern| names.contains(pattern))
}

/// The identifiers interpolated on the line (`$X`, `${X}`), concatenated.
fn variable_names_text(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find('$') {
        rest = rest[i + 1..].trim_start_matches('{');
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        out.push_str(&rest[..end]);
        out.push(' ');
        rest = &rest[end..];
    }
    out
}

/// Check if line contains any file operation
fn contains_file_operation(line: &str) -> bool {
    FILE_OPS.iter().any(|op| find_command(line, op).is_some())
}

/// Check if this is a validation context (checking for ..)
fn is_validation_context(line: &str) -> bool {
    // Common validation patterns
    let validation_keywords = ["if", "case", "grep", "=~", "==", "!="];

    validation_keywords.iter().any(|kw| line.contains(kw))
}

/// Issue #106: Check if this is a heredoc pattern
/// Heredocs like `cat <<EOF`, `cat <<'EOF'`, or `cat <<-EOF` are not file reads
fn is_heredoc_pattern(line: &str) -> bool {
    static HEREDOC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:cat|echo|read|tee)\s*<<").unwrap()
    });
    let code = &line[..scan_code_prefix(line, line.len()).0];
    let Some(m) = HEREDOC.find(code) else { return false; };
    let (before, after) = (&code[..m.start()], &code[m.end()..]);
    !before.contains(';') && !before.contains("&&") && !before.contains("||") && !after.contains(';')
        && !code.split_once('>').is_some_and(|(_, r)| r.contains('$'))
        && (!after.contains('$') || (!m.as_str().starts_with("tee") && !after.starts_with('<')))
}

#[cfg(test)]
#[path = "sec010_tests_sec010_detec.rs"]
mod tests_ext;

#[cfg(test)]
#[path = "sec010_tests_gh336.rs"]
mod tests_gh336;

#[cfg(test)]
mod only_path_env_var_tests {
    use super::only_path_env_var;

    #[test]
    fn test_only_path_env_var_bare_and_braced_expansion() {
        assert!(only_path_env_var("echo $PATH"));
        assert!(only_path_env_var("cat ${PATH}/bin"));
    }

    #[test]
    fn test_only_path_env_var_whole_line_is_expansion() {
        // Boundary: the expansion is the entire line.
        assert!(only_path_env_var("$PATH"));
    }

    #[test]
    fn test_only_path_env_var_equal_bare_and_expanded_mentions() {
        // One expansion of each form, two mentions in total: still only PATH.
        assert!(only_path_env_var("echo ${PATH} $PATH"));
    }

    #[test]
    fn test_only_path_env_var_bare_name_beside_expansion_is_false() {
        // The bare `PATH=` assignment mentions PATH without expanding it.
        assert!(!only_path_env_var("echo $PATH; PATH=/tmp"));
        assert!(!only_path_env_var("PATH=/x:$PATH"));
    }

    #[test]
    fn test_only_path_env_var_no_expansion_is_false() {
        assert!(!only_path_env_var("echo hello"));
        assert!(!only_path_env_var("echo PATH"));
        // One character short of the variable name.
        assert!(!only_path_env_var("echo $PAT"));
        assert!(!only_path_env_var(""));
    }
}

#[cfg(test)]
mod sec010_fp_regression_tests {
    use super::check;
    use crate::linter::Severity;

    fn has_error(script: &str) -> bool {
        check(script)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error)
    }

    fn has_diag(script: &str) -> bool {
        check(script).diagnostics.iter().any(|d| d.code == "SEC010")
    }

    #[test]
    fn test_sec010_no_error_quoted_heredoc_cat() {
        let script1 = "seat=\"$(cat <<'EOF'\nfoo\nEOF\n)\"\nrm -f \"$seat\"\n";
        assert!(!has_error(script1), "quoted heredoc cat must not fire SEC010 Error");
        let script2 = "seat=\"$(cat<<'EOF'\nfoo\nEOF\n)\"\nrm -f \"$seat\"\n";
        assert!(!has_error(script2), "no-space heredoc cat<< must not fire SEC010 Error");
        // Same-shape must-stay-red controls
        assert!(has_error("cat <<'EOF' > \"$1\"\nfoo\nEOF\n"));
        assert!(!super::is_heredoc_pattern("tee <<'EOF' \"$1\""));
        assert!(has_error("rm -rf \"$1\"; cat<<'EOF'\nfoo\nEOF\n"));
        assert!(has_error("rm -rf \"$1\" # cat <<EOF\n"));
    }

    #[test]
    fn test_sec010_no_error_awk_single_quoted_positional() {
        let script = "tmp=/opt/models/m.bin\ngot=\"$(sha256sum \"$tmp\" | awk '{print $1}')\"\nrm -f \"$got\"\n";
        assert!(
            !has_error(script),
            "$1 inside single-quoted awk must not taint as external"
        );
        let sed_script = "got=\"$(printf 'a' | sed 's/$1/b/')\"\nrm -f \"$got\"\n";
        assert!(!has_error(sed_script), "$1 inside single-quoted sed must not taint");
        // Same-shape must-stay-red controls
        assert!(has_error("got=\"$(sha256sum /etc/hosts | awk \"{print $1}\")\"\nrm -f \"$got\"\n"));
        assert!(has_error("x=$'a\\'b'\"$1\"\nrm -rf \"$x\"\n"));
        assert!(has_error("x=\"$(case a in a) echo \"it's\" \"$1\";; esac)\"\nrm -rf \"$x\"\n"));
    }

    #[test]
    fn test_sec010_no_error_dot_ssh_path_in_mktemp() {
        let script = "kf=$(mktemp ~/.ssh/.tmpkey.XXXXXX)\nrm -f \"${kf:?}\"\n";
        assert!(
            !has_error(script),
            ".ssh path segment must not match ssh in EXTERNAL_DATA_CMDS"
        );
        let keygen = "pub=$(ssh-keygen -y -f /etc/ssh/key)\nrm -f \"$pub\"\n";
        assert!(
            !has_error(keygen),
            "hyphenated ssh-keygen must not match ssh in EXTERNAL_DATA_CMDS"
        );
        // Same-shape must-stay-red controls
        for cmd in [
            "x=$(/usr/bin/ssh host cat path)\nrm -rf \"$x\"\n",
            "x=$(/usr/bin/curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(sudo -u root curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(env -i ssh host cat path)\nrm -rf \"$x\"\n",
            "x=$(command -p curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(timeout 5 curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(\\curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(\"curl\" -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(if curl -s https://example.org/p; then :; fi)\nrm -rf \"$x\"\n",
        ] {
            assert!(has_error(cmd), "external cmd control must fire Error: {cmd:?}");
        }
    }

    #[test]
    fn test_sec010_no_error_multiline_sh_c_positional() {
        let script = "t=$(mktemp -d)\nsh -c '\n  cd \"$1\" && git init -q\n' _ \"$t\"\n";
        assert!(
            !has_error(script),
            "multi-line sh -c '...' positional must not fire SEC010 Error"
        );
        // Same-shape must-stay-red controls
        assert!(has_error(": # sh -c '\nrm -rf \"$1\"\n"));
        assert!(has_error("echo \"sh -c '\"\nrm -rf \"$1\"\n"));
        assert!(has_diag("sh -c '\n  echo ok\n' ; cat \"../../etc/passwd\"\n"));
        assert!(has_error("sh -c '\n  rm -rf \"$1\"\n' _ \"$1\"\n"));
        assert!(has_error("sh -c \"\n  cd \\\"$1\\\"\n\"\n"));
    }

    #[test]
    fn test_sec010_no_error_local_pipe_while_read() {
        let script1 = "find /sys/fs/cgroup -name cgroup.procs -exec cat {} + | while read -r p; do cat \"/proc/$p/comm\"; done\n";
        assert!(!has_error(script1));
        let script1_multi = "find /sys/fs/cgroup -name cgroup.procs -exec cat {} + | while read -r p; do\n  cat \"/proc/$p/comm\"\ndone\n";
        assert!(!has_error(script1_multi));
        let script2 = "d=/opt/tools\n(cd \"$d\" && find . ! -type d) | while read -r f; do rm -f \"${d:?}/$f\"; done\n";
        assert!(!has_error(script2));
        // Same-shape must-stay-red controls
        for script in [
            "echo ok | true; read -r f\nrm -rf \"$f\"\n",
            "x=$(ls | head -1); read -r f\nrm -rf \"$f\"\n",
            "echo \"a\\\"|\"; curl -s https://example.org/l | while read -r f; do rm -rf \"$f\"; done\n",
            "curl -s https://example.org/l \\\n  | while read -r f; do rm -rf \"$f\"; done\n",
            "head -n 10 | while read -r f; do rm -rf \"$f\"; done\n",
            "cat \"$1\" | while read -r f; do rm -rf \"$f\"; done\n",
        ] {
            assert!(has_error(script), "pipe/read control must fire Error: {script:?}");
        }
    }

    #[test]
    fn test_sec010_still_fires_error_on_real_external_inputs() {
        assert!(has_error("cat \"$1\"\n"), "positional $1 must still fire Error");
        assert!(has_error("read -r f\ncat \"$f\"\n"), "unpiped stdin read must still fire Error");
        assert!(has_error("curl -s https://example.org/list | while read -r f; do rm -rf \"$f\"; done\n"));
        assert!(has_error("x=$(ssh host cat path)\nrm -rf \"$x\"\n"));
        assert!(has_error("x=$(cat)\nrm -rf \"$x\"\n"));
    }
}
