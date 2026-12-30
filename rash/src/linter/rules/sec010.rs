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
    let regions = crate::linter::quoting::QuotedRegions::analyze(source);
    let heredoc_body = regions.quoted_heredoc_lines();

    let lines: Vec<&str> = source.lines().collect();
    let masked = mask_child_shell_source(&lines, &taint, &regions);
    let mut cwd = CwdTaint::default();
    for (line_num, line) in lines.iter().enumerate() {
        let trimmed = line.trim();

        if trimmed.starts_with('#')
            || is_heredoc_pattern(line)
            || heredoc_body.contains(&(line_num + 1))
        {
            continue;
        }

        check_file_ops(
            &masked.for_file_ops[line_num],
            line_num,
            &taint,
            &mut result,
        );
        check_traversal_patterns(line, line_num, &mut result);
        track_cwd_taint(
            &masked.for_cwd[line_num],
            line_num,
            &taint,
            &mut cwd,
            &mut result,
        );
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

/// Maximum number of lines a single-quoted `sh -c '...'` child script may span.
const CHILD_SHELL_MAX_LINES: usize = 64;

struct MaskedChildSource {
    for_file_ops: Vec<String>,
    for_cwd: Vec<String>,
}

/// GH-528: the single-quoted script of `sh -c` / `bash -c` (single-line or
/// multi-line) is a different shell scope; its `$1`..`$9` / `$@` / `$*` are
/// that child's own positionals, not this script's input. Replace ONLY child
/// positional parameters for file-op checks (preserving spans and keeping all
/// non-positional variables, env vars, and child-internal sources visible), and
/// blank the child body for parent `CwdTaint` tracking, only when `QuotedRegions`
/// and conservative preceding-context, wrapper, forwarded-arg, and `set`/`eval`
/// checks all confirm a clean child shell scope.
fn mask_child_shell_source(
    lines: &[&str],
    taint: &TaintMap,
    regions: &crate::linter::quoting::QuotedRegions,
) -> MaskedChildSource {
    static CHILD_OPEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(?:ba|da|z|k)?sh\s+-[a-zA-Z]*c[a-zA-Z]*\s+'").unwrap()
    });
    let owned: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    let mut out = MaskedChildSource {
        for_file_ops: owned.clone(),
        for_cwd: owned,
    };
    if regions.has_unterminated() {
        return out;
    }
    let mut skip_until: Option<(usize, usize)> = None;
    for (idx, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with('#') || is_heredoc_line(regions, idx) {
            continue;
        }
        for m in CHILD_OPEN.find_iter(line) {
            try_mask_child_match(
                lines,
                idx,
                (m.start(), m.end()),
                taint,
                regions,
                &mut skip_until,
                &mut out,
            );
        }
    }
    out
}

fn is_heredoc_line(regions: &crate::linter::quoting::QuotedRegions, idx: usize) -> bool {
    regions
        .layout()
        .get(idx)
        .is_some_and(|l| l.heredoc != crate::linter::quoting::HeredocLine::None)
}

fn is_posix_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t')
}

fn has_non_blank_whitespace(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_whitespace() && !matches!(c, ' ' | '\t'))
}

fn line_has_shell_word(line: &str, word: &str) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(rel) = line[start..].find(word) {
        let pos = start + rel;
        let end = pos + word.len();
        let before_ok =
            pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        let after_ok =
            end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn line_has_unquoted_heredoc_op(
    line: &str,
    idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'<' && !regions.is_literal(idx + 1, i + 1) {
            if bytes.get(i + 2) == Some(&b'<') {
                i += 3;
                continue;
            }
            return true;
        }
        i += 1;
    }
    false
}

fn line_is_ambiguous_preceding(
    lines: &[&str],
    idx: usize,
    open_idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    let line = lines[idx];
    if has_non_blank_whitespace(line) || is_heredoc_line(regions, idx) {
        return true;
    }
    if line.trim_start().starts_with('#') {
        return false;
    }
    let cont_hash = idx < open_idx
        && ends_with_unescaped_backslash(line)
        && lines.get(idx + 1).is_some_and(|n| n.starts_with('#'));
    let multiline_cmdsub = idx < open_idx
        && line.contains("$(")
        && regions.layout().get(idx + 1).is_some_and(|l| l.joins);
    cont_hash
        || multiline_cmdsub
        || line.contains("$'")
        || line_has_shell_word(line, "case")
        || line_has_shell_word(line, "esac")
        || line_has_unquoted_heredoc_op(line, idx, regions)
        || line_has_unquoted_backtick(line, idx, regions)
        || line_has_ambiguous_hash(line, idx, regions)
        || line_has_complex_brace_expansion(line, idx, regions)
}

fn has_ambiguous_preceding_context(
    lines: &[&str],
    open_idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    (0..=open_idx).any(|idx| line_is_ambiguous_preceding(lines, idx, open_idx, regions))
}

fn line_has_unquoted_backtick(
    line: &str,
    idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    line.as_bytes()
        .iter()
        .enumerate()
        .any(|(col, &b)| b == b'`' && !regions.is_literal(idx + 1, col + 1))
}

fn line_has_ambiguous_hash(
    line: &str,
    idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    let bytes = line.as_bytes();
    let mut prev_escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            prev_escaped = true;
            i += 2;
            continue;
        }
        if bytes[i] == b'#'
            && i > 0
            && !regions.is_literal(idx + 1, i + 1)
            && (prev_escaped || bytes[i - 1] == b')')
        {
            return true;
        }
        prev_escaped = false;
        i += 1;
    }
    false
}

fn brace_expansion_is_complex(bytes: &[u8], start: usize) -> bool {
    let mut j = start;
    while j < bytes.len() {
        let b = bytes[j];
        if b == b'}' {
            return false;
        }
        if matches!(b, b'\'' | b'"' | b'\\' | b'`' | b'(' | b'<' | b'{' | b';') {
            return true;
        }
        j += 1;
    }
    true
}

fn line_has_complex_brace_expansion(
    line: &str,
    idx: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$'
            && bytes[i + 1] == b'{'
            && !regions.is_literal(idx + 1, i + 1)
            && brace_expansion_is_complex(bytes, i + 2)
        {
            return true;
        }
        i += 1;
    }
    false
}

fn step_prefix_quoted(bytes: &[u8], i: &mut usize, quote: &mut Option<u8>) -> bool {
    let b = bytes[*i];
    if *quote == Some(b'\'') {
        if b == b'\'' {
            *quote = None;
        }
        *i += 1;
        return true;
    }
    if b == b'\\' {
        if *i + 1 >= bytes.len() {
            return false;
        }
        *i += 2;
        return true;
    }
    if b == b'"' {
        *quote = None;
    }
    *i += 1;
    true
}

fn step_prefix_unquoted(
    bytes: &[u8],
    i: &mut usize,
    quote: &mut Option<u8>,
    cmd_start: &mut usize,
) -> bool {
    let b = bytes[*i];
    if b == b'\\' {
        if *i + 1 >= bytes.len() {
            return false;
        }
        *i += 2;
        return true;
    }
    if b == b'#' {
        return false;
    }
    if b == b'\'' || b == b'"' {
        *quote = Some(b);
    } else if matches!(b, b';' | b'&' | b'|' | b'(') {
        *cmd_start = *i + 1;
    }
    *i += 1;
    true
}

fn find_command_segment_start(prefix: &str) -> Option<usize> {
    let bytes = prefix.as_bytes();
    let mut quote: Option<u8> = None;
    let mut cmd_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let ok = if quote.is_some() {
            step_prefix_quoted(bytes, &mut i, &mut quote)
        } else {
            step_prefix_unquoted(bytes, &mut i, &mut quote, &mut cmd_start)
        };
        if !ok {
            return None;
        }
    }
    quote.is_none().then_some(cmd_start)
}

fn is_valid_env_assign(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn consume_flag_options(
    tokens: &[&str],
    mut pos: usize,
    flags: &[&str],
    arg_flags: &[&str],
    allow_env: bool,
) -> Option<usize> {
    while let Some(&tok) = tokens.get(pos) {
        if tok == "--" {
            return Some(pos + 1);
        }
        if flags.contains(&tok) {
            pos += 1;
        } else if arg_flags.contains(&tok) {
            tokens.get(pos + 1)?;
            pos += 2;
        } else if allow_env && is_valid_env_assign(tok) {
            pos += 1;
        } else {
            break;
        }
    }
    Some(pos)
}

fn consume_timeout_wrapper(tokens: &[&str], pos: usize) -> Option<usize> {
    let pos = consume_flag_options(
        tokens,
        pos + 1,
        &["--preserve-status", "--foreground", "-v"],
        &["-s", "-k"],
        false,
    )?;
    let dur = tokens.get(pos)?;
    dur.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_digit)
        .then_some(pos + 1)
}

fn consume_nice_wrapper(tokens: &[&str], pos: usize) -> Option<usize> {
    let mut p = pos + 1;
    while let Some(&tok) = tokens.get(p) {
        if tok == "--" {
            return Some(p + 1);
        }
        if tok == "-n" {
            tokens.get(p + 1)?;
            p += 2;
        } else if tok.starts_with('-')
            && tok.len() > 1
            && tok[1..].bytes().all(|b| b.is_ascii_digit())
        {
            p += 1;
        } else {
            break;
        }
    }
    Some(p)
}

fn consume_stdbuf_wrapper(tokens: &[&str], pos: usize) -> Option<usize> {
    let mut p = pos + 1;
    while let Some(&tok) = tokens.get(p) {
        if tok == "--" {
            return Some(p + 1);
        }
        if matches!(tok, "-i" | "-o" | "-e") {
            tokens.get(p + 1)?;
            p += 2;
        } else if matches!(tok.as_bytes(), [b'-', b'i' | b'o' | b'e', _, ..]) {
            p += 1;
        } else {
            break;
        }
    }
    Some(p)
}

fn consume_allowed_wrapper(tokens: &[&str], pos: usize) -> Option<usize> {
    match *tokens.get(pos)? {
        "sudo" => consume_flag_options(
            tokens,
            pos + 1,
            &["-H", "-E", "-n", "-i", "-s", "-A", "-k", "-K", "-v"],
            &["-u", "-g", "-C", "-p", "-r", "-t"],
            true,
        ),
        "env" => consume_flag_options(tokens, pos + 1, &["-i", "-0"], &["-u", "-C"], true),
        "timeout" => consume_timeout_wrapper(tokens, pos),
        "nice" => consume_nice_wrapper(tokens, pos),
        "stdbuf" => consume_stdbuf_wrapper(tokens, pos),
        "ionice" => consume_flag_options(tokens, pos + 1, &["-t"], &["-c", "-n"], false),
        "nohup" | "command" | "time" | "setsid" => {
            consume_flag_options(tokens, pos + 1, &["-p", "-v", "-w"], &[], false)
        }
        "exec" => consume_flag_options(tokens, pos + 1, &["-c", "-l"], &["-a"], false),
        "chroot" => {
            let p = consume_flag_options(tokens, pos + 1, &[], &[], false)?;
            tokens.get(p)?.starts_with('/').then_some(p + 1)
        }
        _ => None,
    }
}

fn tokens_are_allowed_wrappers(tokens: &[&str]) -> bool {
    let mut pos = 0usize;
    while tokens
        .get(pos)
        .is_some_and(|t| matches!(*t, "if" | "then" | "else" | "elif" | "do" | "!"))
    {
        pos += 1;
    }
    while tokens.get(pos).is_some_and(|t| is_valid_env_assign(t)) {
        pos += 1;
    }
    while pos < tokens.len() {
        let Some(next) = consume_allowed_wrapper(tokens, pos) else {
            return false;
        };
        pos = next;
    }
    true
}

fn is_allowed_child_command(line: &str, match_start: usize) -> bool {
    let prefix = line.get(..match_start).unwrap_or("");
    let Some(cmd_start) = find_command_segment_start(prefix) else {
        return false;
    };
    if cmd_start > 0 && prefix[..cmd_start].contains('=') {
        return false;
    }
    let seg = &prefix[cmd_start..];
    if seg.contains(['\'', '"', '\\', '`', '$', '<', '>', '(', ')', '{', '}', '#']) {
        return false;
    }
    let tokens: Vec<&str> = seg.split_whitespace().collect();
    tokens_are_allowed_wrappers(&tokens)
}

fn is_clean_close_boundary(line: &str, close_col: usize) -> bool {
    match line.as_bytes().get(close_col + 1) {
        None => true,
        Some(&b) => is_posix_blank(b) || matches!(b, b';' | b'&' | b'|' | b')' | b'<' | b'>'),
    }
}

fn is_pure_set_flag(w: &str) -> bool {
    (w.starts_with('-') || w.starts_with('+'))
        && w.len() > 1
        && w[1..].bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_valid_set_option_name(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b'_' || b == b'-')
}

fn set_args_rebind(args: &[&str]) -> bool {
    let mut expect_opt = false;
    for &arg in args {
        if expect_opt {
            if !is_valid_set_option_name(arg) {
                return true;
            }
            expect_opt = false;
        } else if is_pure_set_flag(arg) {
            expect_opt = arg.ends_with('o');
        } else {
            return true;
        }
    }
    expect_opt
}

fn is_clause_prefix_keyword(w: &str) -> bool {
    matches!(
        w,
        "if" | "then"
            | "else"
            | "elif"
            | "do"
            | "!"
            | "while"
            | "until"
            | "for"
            | "command"
            | "builtin"
            | "exec"
            | "time"
    )
}

fn clause_cmd_has_dollar(words: &[&str]) -> bool {
    let cmd = words
        .iter()
        .find(|&&w| !is_clause_prefix_keyword(w) && !is_valid_env_assign(w));
    cmd.is_some_and(|w| w.contains('$'))
}

fn clause_rebinds_positionals(part: &str) -> bool {
    let words: Vec<&str> = part
        .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
        .filter(|w| !w.is_empty())
        .collect();
    if clause_cmd_has_dollar(&words) {
        return true;
    }
    for (w_idx, &w) in words.iter().enumerate() {
        let canon: String = w.chars().filter(|&c| c != '\\' && c != '"').collect();
        if matches!(canon.as_str(), "eval" | "function" | "source" | ".") {
            return true;
        }
        if canon == "set" && set_args_rebind(&words[w_idx + 1..]) {
            return true;
        }
    }
    false
}

fn child_body_rebinds_positionals(
    lines: &[&str],
    start: (usize, usize),
    end: (usize, usize),
) -> bool {
    for (idx, line) in lines.iter().enumerate().take(end.0 + 1).skip(start.0) {
        let from = if idx == start.0 { start.1 } else { 0 };
        let to = if idx == end.0 { end.1 } else { line.len() };
        let Some(slice) = line.get(from..to) else {
            continue;
        };
        if ends_with_unescaped_backslash(slice)
            || slice.contains("$(")
            || slice.contains('`')
            || slice.contains("()")
        {
            return true;
        }
        if slice
            .split([';', '&', '|', '(', ')', '{', '}'])
            .any(clause_rebinds_positionals)
        {
            return true;
        }
    }
    false
}

fn try_mask_child_match(
    lines: &[&str],
    idx: usize,
    span: (usize, usize),
    taint: &TaintMap,
    regions: &crate::linter::quoting::QuotedRegions,
    skip_until: &mut Option<(usize, usize)>,
    out: &mut MaskedChildSource,
) {
    let (match_start, body_start) = span;
    if skip_until.is_some_and(|end| (idx, match_start) <= end) {
        return;
    }
    if regions.layout().get(idx).is_some_and(|l| l.joins)
        || regions.is_literal(idx + 1, match_start + 1)
        || has_ambiguous_preceding_context(lines, idx, regions)
        || !is_allowed_child_command(lines[idx], match_start)
    {
        return;
    }
    let Some((close_idx, close_col)) = find_child_close(lines, idx, body_start, regions) else {
        return;
    };
    *skip_until = Some((close_idx, close_col));
    if !is_clean_close_boundary(lines[close_idx], close_col)
        || !forwarded_args_are_clean(lines, idx, close_idx, close_col + 1, taint)
        || child_body_rebinds_positionals(lines, (idx, body_start), (close_idx, close_col))
    {
        return;
    }
    blank_child_positionals(
        &mut out.for_file_ops,
        (idx, body_start),
        (close_idx, close_col),
    );
    blank_child_span(&mut out.for_cwd, (idx, body_start), (close_idx, close_col));
}

fn find_child_close(
    lines: &[&str],
    start_idx: usize,
    start_col: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> Option<(usize, usize)> {
    let limit = (start_idx + CHILD_SHELL_MAX_LINES).min(lines.len());
    for (idx, line) in lines.iter().enumerate().take(limit).skip(start_idx) {
        if idx > start_idx && is_heredoc_line(regions, idx) {
            return None;
        }
        let from = if idx == start_idx { start_col } else { 0 };
        if let Some(rel) = line.get(from..)?.find('\'') {
            return Some((idx, from + rel));
        }
    }
    None
}

fn ends_with_unescaped_backslash(line: &str) -> bool {
    let trimmed = line.trim_end_matches('\r');
    let count = trimmed.bytes().rev().take_while(|&b| b == b'\\').count();
    count % 2 == 1
}

struct ForwardedCtx<'a> {
    lines: &'a [&'a str],
    taint: &'a TaintMap,
    open_idx: usize,
    end_idx: usize,
}

fn line_has_secondary_assign(line: &str, assign: &str) -> bool {
    if line.trim_start().starts_with('#') {
        return false;
    }
    if line_has_shell_word(line, "printf") && line.contains("-v") {
        return true;
    }
    let Some(pos) = line.find(assign) else {
        return false;
    };
    line[..pos].contains([';', '&', '|', '('])
}

fn var_is_clean(ctx: &ForwardedCtx<'_>, name: &str) -> bool {
    let taint_clean = (ctx.open_idx..=ctx.end_idx + 1)
        .all(|at| ctx.taint.var_taint(at, name) == TaintKind::Clean);
    if !taint_clean {
        return false;
    }
    let assign = format!("{name}=");
    !ctx.lines
        .iter()
        .take(ctx.open_idx + 1)
        .any(|line| line_has_secondary_assign(line, &assign))
}

fn consume_clean_dollar(rest: &str, i: usize, ctx: &ForwardedCtx<'_>) -> Option<usize> {
    let bytes = rest.as_bytes();
    let Some(&next) = bytes.get(i + 1) else {
        return Some(i + 1);
    };
    if is_posix_blank(next) || matches!(next, b'"' | b';' | b'&' | b'|' | b')') {
        return Some(i + 1);
    }
    if next == b'{' {
        return consume_clean_braced(rest, i + 2, ctx);
    }
    if !(next.is_ascii_alphabetic() || next == b'_') {
        return None;
    }
    let mut end = i + 2;
    while bytes
        .get(end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        end += 1;
    }
    let name = rest.get(i + 1..end)?;
    var_is_clean(ctx, name).then_some(end)
}

fn consume_clean_braced(rest: &str, start: usize, ctx: &ForwardedCtx<'_>) -> Option<usize> {
    let bytes = rest.as_bytes();
    let first = *bytes.get(start)?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut end = start + 1;
    while bytes
        .get(end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        end += 1;
    }
    if bytes.get(end) != Some(&b'}') {
        return None;
    }
    let name = rest.get(start..end)?;
    var_is_clean(ctx, name).then_some(end + 1)
}

fn join_forwarded_lines(
    lines: &[&str],
    close_idx: usize,
    start_col: usize,
) -> Option<(String, usize)> {
    let limit = (close_idx + 4).min(lines.len());
    let mut logical = String::new();
    for (idx, line) in lines.iter().enumerate().take(limit).skip(close_idx) {
        let rest = if idx == close_idx {
            line.get(start_col..).unwrap_or("")
        } else {
            line
        };
        if !ends_with_unescaped_backslash(rest) {
            logical.push_str(rest);
            return Some((logical, idx));
        }
        let trimmed = rest.trim_end_matches('\r');
        logical.push_str(trimmed.strip_suffix('\\').unwrap_or(trimmed));
    }
    None
}

fn forwarded_args_are_clean(
    lines: &[&str],
    open_idx: usize,
    close_idx: usize,
    start_col: usize,
    taint: &TaintMap,
) -> bool {
    let Some((logical, end_idx)) = join_forwarded_lines(lines, close_idx, start_col) else {
        return false;
    };
    let ctx = ForwardedCtx {
        lines,
        taint,
        open_idx,
        end_idx,
    };
    scan_clean_forwarded_line(&logical, &ctx)
}

fn is_word_start_comment(bytes: &[u8], i: usize) -> bool {
    i == 0
        || is_posix_blank(bytes[i - 1])
        || matches!(bytes[i - 1], b';' | b'&' | b'|' | b'(' | b')')
}

fn is_command_terminator(bytes: &[u8], i: usize, prev_escaped: bool) -> bool {
    match bytes[i] {
        b';' | b')' => true,
        b'#' => !prev_escaped && is_word_start_comment(bytes, i),
        b'&' => {
            let after_redir = !prev_escaped && i > 0 && matches!(bytes[i - 1], b'>' | b'<');
            let before_redir = bytes.get(i + 1) == Some(&b'>');
            !after_redir && !before_redir
        }
        b'|' => !(!prev_escaped && i > 0 && bytes[i - 1] == b'>'),
        _ => false,
    }
}

enum ScanStep {
    Continue,
    Done,
    Reject,
}

fn step_quoted_clean(
    rest: &str,
    i: &mut usize,
    quote: &mut Option<u8>,
    ctx: &ForwardedCtx<'_>,
) -> bool {
    let Some(q) = *quote else {
        return true;
    };
    let bytes = rest.as_bytes();
    let b = bytes[*i];
    if b == q {
        *quote = None;
        *i += 1;
        return true;
    }
    if q == b'\'' {
        *i += 1;
        return true;
    }
    if b == b'\\' {
        if *i + 1 >= bytes.len() {
            return false;
        }
        *i += 2;
        return true;
    }
    if b == b'`' {
        return false;
    }
    if b == b'$' {
        let Some(next) = consume_clean_dollar(rest, *i, ctx) else {
            return false;
        };
        *i = next;
        return true;
    }
    *i += 1;
    true
}

fn step_unquoted_clean(
    rest: &str,
    i: &mut usize,
    quote: &mut Option<u8>,
    prev_escaped: &mut bool,
    ctx: &ForwardedCtx<'_>,
) -> ScanStep {
    let bytes = rest.as_bytes();
    let b = bytes[*i];
    if b == b'\\' {
        if *i + 1 >= bytes.len() {
            return ScanStep::Reject;
        }
        *i += 2;
        *prev_escaped = true;
        return ScanStep::Continue;
    }
    let was_escaped = *prev_escaped;
    *prev_escaped = false;
    if b == b'\'' || b == b'"' {
        *quote = Some(b);
        *i += 1;
        return ScanStep::Continue;
    }
    if b == b'(' || b == b'`' {
        return ScanStep::Reject;
    }
    if b == b'$' {
        let Some(next) = consume_clean_dollar(rest, *i, ctx) else {
            return ScanStep::Reject;
        };
        *i = next;
        return ScanStep::Continue;
    }
    if is_command_terminator(bytes, *i, was_escaped) {
        return ScanStep::Done;
    }
    *i += 1;
    ScanStep::Continue
}

fn scan_clean_forwarded_line(rest: &str, ctx: &ForwardedCtx<'_>) -> bool {
    if has_non_blank_whitespace(rest) {
        return false;
    }
    let len = rest.len();
    let mut quote: Option<u8> = None;
    let mut prev_escaped = false;
    let mut i = 0;
    while i < len {
        if quote.is_some() {
            prev_escaped = false;
            if !step_quoted_clean(rest, &mut i, &mut quote, ctx) {
                return false;
            }
            continue;
        }
        match step_unquoted_clean(rest, &mut i, &mut quote, &mut prev_escaped, ctx) {
            ScanStep::Continue => {}
            ScanStep::Done => return true,
            ScanStep::Reject => return false,
        }
    }
    quote.is_none()
}

fn blank_child_span(out: &mut [String], start: (usize, usize), end: (usize, usize)) {
    for (idx, line) in out.iter_mut().enumerate().take(end.0 + 1).skip(start.0) {
        let from = if idx == start.0 { start.1 } else { 0 };
        let to = if idx == end.0 { end.1 } else { line.len() };
        if from < to && to <= line.len() && line.is_char_boundary(from) && line.is_char_boundary(to)
        {
            line.replace_range(from..to, &" ".repeat(to - from));
        }
    }
}

fn blank_child_positionals(out: &mut [String], start: (usize, usize), end: (usize, usize)) {
    for (idx, line) in out.iter_mut().enumerate().take(end.0 + 1).skip(start.0) {
        let from = if idx == start.0 { start.1 } else { 0 };
        let to = if idx == end.0 { end.1 } else { line.len() };
        if from < to && to <= line.len() && line.is_char_boundary(from) && line.is_char_boundary(to)
        {
            blank_positionals_in_range(line, from, to);
        }
    }
}

fn blank_positionals_in_range(line: &mut String, from: usize, to: usize) {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = from;
    while i + 1 < to {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        if let Some(len) = child_positional_len(bytes, i, to) {
            spans.push((i, i + len));
            i += len;
        } else {
            i += 1;
        }
    }
    for (s, e) in spans {
        line.replace_range(s..e, &" ".repeat(e - s));
    }
}

fn child_positional_len(bytes: &[u8], i: usize, to: usize) -> Option<usize> {
    let next = *bytes.get(i + 1)?;
    if matches!(next, b'1'..=b'9' | b'@' | b'*') {
        return Some(2);
    }
    if next == b'{' && i + 3 < to {
        let inner = bytes[i + 2];
        if matches!(inner, b'1'..=b'9' | b'@' | b'*') && bytes[i + 3] == b'}' {
            return Some(4);
        }
    }
    None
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
