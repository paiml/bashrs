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
    let (mut in_child, mut child_op, mut pending_args) = (false, false, false);
    for (line_num, line) in source.lines().enumerate() {
        let trimmed = line.trim();

        if trimmed.starts_with('#')
            || is_heredoc_pattern(line)
            || heredoc_body.contains(&(line_num + 1))
        {
            continue;
        }
        if pending_args {
            check_child_forwarded_args(line, line_num, &taint, &mut result);
            pending_args = line.trim_end_matches('\r').ends_with('\\');
        }
        check_traversal_patterns(line, line_num, &mut result);
        let was_in_child = in_child;
        let cl = mask_child_shell_line(line, &mut in_child);
        if was_in_child {
            child_op |= cl.closed_op;
            if !cl.closed {
                continue;
            }
            if child_op {
                check_child_forwarded_args(&cl.masked, line_num, &taint, &mut result);
                pending_args = line.trim_end_matches('\r').ends_with('\\');
            }
            child_op = cl.open_op;
        } else if in_child {
            child_op = cl.open_op;
        }
        if cl.single_op {
            check_child_forwarded_args(&cl.masked, line_num, &taint, &mut result);
            pending_args |= line.trim_end_matches('\r').ends_with('\\');
        }
        check_file_ops(&cl.masked, line_num, &taint, &mut result);
        track_cwd_taint(&cl.masked, line_num, &taint, &mut cwd, &mut result);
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

fn check_child_forwarded_args(
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    result: &mut LintResult,
) {
    if taint::var_names(line)
        .iter()
        .any(|v| taint.var_taint(line_num, v) == TaintKind::External)
    {
        let span = Span::new(line_num + 1, 1, line_num + 1, line.len());
        result.add(Diagnostic::new("SEC010", Severity::Error, "Path traversal risk in child shell - validate forwarded arguments don't contain '..' or start with '/'", span));
    }
}

fn is_unquoted_code_pos(s: &str, target: usize) -> bool {
    if s.contains("$'") {
        return false;
    }
    let (b, mut q, mut i) = (s.as_bytes(), None, 0);
    while i < target && i < b.len() {
        if taint::quote_step(b, &mut i, &mut q) {
            continue;
        }
        if b[i] == b'#' && (i == 0 || b" \t;|&({".contains(&b[i - 1])) {
            return false;
        }
        i += 1;
    }
    q.is_none()
}

struct ChildLine {
    masked: String,
    closed: bool,
    closed_op: bool,
    open_op: bool,
    single_op: bool,
}

/// GH-528: the single-quoted script of `sh -c` / `bash -c` is a different shell
/// scope; its `$1` is that child's own positional, not this script's input.
/// Blank it (same length, so spans stay valid) before the rule looks at the line.
fn mask_child_shell_line(line: &str, in_child: &mut bool) -> ChildLine {
    static CHILD: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:ba|da|z|k)?sh\s+-[a-zA-Z]*c[a-zA-Z]*\s+'([^']*)'").unwrap()
    });
    static CHILD_OPEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:ba|da|z|k)?sh\s+-[a-zA-Z]*c[a-zA-Z]*\s+'[^']*$").unwrap()
    });
    let (mut out, mut scan_from, mut closed, mut closed_op) = (line.to_string(), 0, false, false);
    if *in_child {
        let Some(close) = line.find('\'') else {
            return ChildLine {
                masked: String::new(),
                closed: false,
                closed_op: contains_file_operation(line),
                open_op: false,
                single_op: false,
            };
        };
        closed_op = contains_file_operation(&line[..close]);
        out.replace_range(..=close, &" ".repeat(close + 1));
        (*in_child, closed, scan_from) = (false, true, close + 1);
    }
    let (tail, mut last_end, mut open_op, mut single_op) = (&line[scan_from..], 0, false, false);
    for caps in CHILD.captures_iter(tail) {
        let (m, body) = (caps.get(0).expect("g0"), caps.get(1).expect("g1"));
        if is_unquoted_code_pos(tail, m.start()) {
            single_op |= contains_file_operation(body.as_str());
            out.replace_range(
                scan_from + body.start()..scan_from + body.end(),
                &" ".repeat(body.len()),
            );
            last_end = m.end();
        }
    }
    if let Some(m) = CHILD_OPEN
        .find(&tail[last_end..])
        .filter(|m| is_unquoted_code_pos(tail, last_end + m.start()))
    {
        let abs = scan_from + last_end + m.start();
        if let Some(q) = line[abs..].find('\'') {
            open_op = contains_file_operation(&line[abs + q + 1..]);
            out.replace_range(abs + q + 1.., &" ".repeat(line.len() - (abs + q + 1)));
        }
        *in_child = true;
    }
    ChildLine {
        masked: out,
        closed,
        closed_op,
        open_op,
        single_op,
    }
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
/// Heredocs like `cat <<EOF` or `cat <<'EOF'` are not file reads
fn is_heredoc_pattern(line: &str) -> bool {
    // Check for heredoc operators: << or <<<
    if line.contains("<<") {
        // Common heredoc patterns with file commands
        // cat <<EOF, cat <<'EOF', cat <<"EOF", cat <<-EOF
        // Also handles here-string: cat <<<
        let heredoc_patterns = [
            "cat <<", "cat<<<", "cat <<-", "echo <<", "read <<", "tee <<",
        ];

        for pattern in &heredoc_patterns {
            if line.contains(pattern) {
                return true;
            }
        }

        // Also check for $(...) containing heredoc
        // e.g., content=$(cat <<EOF ... EOF)
        if line.contains("$(cat <<") || line.contains("$(cat<<") {
            return true;
        }
    }

    false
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
mod sec010_v3_tests {
    use super::*;

    fn has_error(s: &str) -> bool {
        check(s)
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    #[test]
    fn test_sec010_fp_fixes_green() {
        assert!(!has_error(
            "got=$(awk '{print $1}' /etc/hosts)\nrm -f \"$got\"\n"
        ));
        assert!(!has_error(
            "t=$(mktemp ~/.ssh/.tmpkey.XXXXXX)\nrm -f \"$t\"\n"
        ));
        assert!(!has_error("fp=$(ssh-keygen -lf /tmp/k)\nrm -f \"$fp\"\n"));
        assert!(!has_error(
            "t=$(mktemp /tmp/x.XXXXXX)\nsh -c '\n  rm -f \"$1\"\n' _ \"$t\"\n"
        ));
        assert!(!has_error(
            "t=$(mktemp /tmp/x.XXXXXX)\nsh -c 'rm -f \"$1\"' _ \"$t\"\n"
        ));
        assert!(!has_error(
            "find /tmp/work -type f | while read -r f; do\n  rm -f \"$f\"\ndone\n"
        ));
        assert!(!has_error(
            "d=/tmp/work\n(cd \"$d\" && find . -type f) | cut -f2 \\\n  | awk '{print $1}' | while read -r f; do\n  rm -f \"$f\"\ndone\n"
        ));
        assert!(!has_error(
            "l=/usr/local/lib/android-libs\nfrom() { cat \"$l/$1\"-*.sha256 | cut -c67- | while read -r p; do printf 'url = \"%s/%s\"\\n' \"$2\" \"$p\"; done; }\n"
        ));
    }

    #[test]
    fn test_sec010_taint_bypasses_stay_red() {
        for s in [
            "x=$'a\\'b'\"$1\"\nrm -rf \"$x\"\n",
            "x=\"$(echo case) ' $1\"\nrm -rf \"$x\"\n",
            "x=\"$(case a in a) echo \"$(echo ok)\" \"it's $1\";; esac)\"\nrm -rf \"$x\"\n",
            "x=$(\"/usr/bin/curl\" -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(/usr/bin/env curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(2>/dev/null curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(UA=\"Mozilla 5.0\" curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(eval curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "x=$(sh -c 'curl -s https://example.org/p')\nrm -rf \"$x\"\n",
            "x=$(./curl -s https://example.org/p)\nrm -rf \"$x\"\n",
            "echo $'a\\'|'; curl -s https://example.org/l | while read -r f; do rm -rf \"$f\"; done\n",
            "x=a; case \"$x\" in a|b) read -r f;; esac\nrm -rf \"$f\"\n",
            "echo ok | true & read -r f\nrm -rf \"$f\"\n",
            "head - | while read -r f; do rm -rf \"$f\"; done\n",
            "head -n 10 <&0 | while read -r f; do rm -rf \"$f\"; done\n",
            "tee /tmp/log | while read -r f; do rm -rf \"$f\"; done\n",
            "curl -s https://example.org/l | while read -r f; do rm -rf \"$f\"; done\n",
            "curl -s https://example.org/l | while read -r f; do printf \"$(rm -rf \"$f\")\"; done\n",
            "curl -s https://example.org/l | while read -r f; do printf '%s' \"$f\" | xargs rm -rf; done\n",
            "curl -s https://example.org/l | while read -r f; do printf '%s' \"$f\"; rm -rf \"$f\"; done\n",
            "cat \"$1\" | while read -r p; do printf '%s\\n' \"$p\"; done\n",
        ] {
            assert!(has_error(s), "expected SEC010 Error for:\n{s}");
        }
    }

    #[test]
    fn test_sec010_child_shell_and_heredoc_bypasses_stay_red() {
        for s in [
            "true;# sh -c '\nrm -rf \"$1\"\n",
            "echo $'a\\' sh -c '\nrm -rf \"$1\"\n",
            "sh -c '\n  echo ok\n' ; echo \\' ; rm -rf \"$1\" ; sh -c '\n  echo ok\n'\n",
            "sh -c '\n  rm -rf \"$1\"\n' _ \\\n  \"$1\"\n",
            "sh -c 'rm -rf \"$1\"' _ \"$1\"\n",
            "cat<<'EOF' && rm -rf \"$1\"\nfoo\nEOF\n",
        ] {
            assert!(has_error(s), "expected SEC010 Error for:\n{s}");
        }
        let trav = "sh -c '\n  cat \"../../etc/passwd\"\n'\n";
        assert!(
            !check(trav).diagnostics.is_empty(),
            "expected SEC010 traversal diagnostic inside multi-line sh -c"
        );
    }
}
