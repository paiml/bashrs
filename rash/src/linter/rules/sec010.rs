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
    let mut active_child_cwd: Option<(usize, usize, CwdTaint)> = None;
    for (line_num, line) in lines.iter().enumerate() {
        let in_child = active_child_cwd.is_some() || masked.child_line_mask[line_num];
        let effective_trimmed = masked.for_parent_cwd[line_num].trim();

        if !in_child
            && (effective_trimmed.starts_with('#')
                || is_heredoc_pattern(line)
                || heredoc_body.contains(&(line_num + 1)))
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
        track_parent_and_child_cwd(
            &masked.for_parent_cwd[line_num],
            line_num,
            &taint,
            &masked.unmasked_child_spans,
            &mut cwd,
            &mut active_child_cwd,
            &mut result,
        );
    }

    result
}

/// GH-336 (multi-line): an unvalidated `cd "$VAR"` leaves the working directory
/// attacker-influenced for every later line, until a `cd` to a literal path.
/// The per-line check cannot see that, so a later `rm` whose operands are
/// relative literals is flagged here, at the severity of the `cd`'s taint.
#[derive(Default, Clone)]
struct CwdTaint {
    kind: Option<TaintKind>,
    oldpwd: Option<TaintKind>,
}

struct ChildCwdSpan {
    start_line: usize,
    match_start: usize,
    body_start: usize,
    end_line: usize,
    end_col: usize,
}

fn pad_outside(line: &str, from: usize, to: usize) -> String {
    let to = to.min(line.len());
    let from = from.min(to);
    if !line.is_char_boundary(from) || !line.is_char_boundary(to) {
        return " ".repeat(line.len());
    }
    let mut out = String::with_capacity(line.len());
    out.push_str(&" ".repeat(from));
    out.push_str(&line[from..to]);
    out.push_str(&" ".repeat(line.len() - to));
    out
}

fn resume_active_child_cwd(
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    active_child: &mut Option<(usize, usize, CwdTaint)>,
    result: &mut LintResult,
) -> Option<usize> {
    let Some((end_line, end_col, child_cwd)) = active_child.as_mut() else {
        return Some(0);
    };
    if line_num > *end_line {
        *active_child = None;
        return Some(0);
    }
    if line_num < *end_line {
        track_cwd_taint(line, line_num, taint, child_cwd, result);
        return None;
    }
    let end_col = *end_col;
    let child_part = pad_outside(line, 0, end_col);
    track_cwd_taint(&child_part, line_num, taint, child_cwd, result);
    *active_child = None;
    Some((end_col + 1).min(line.len()))
}

fn track_parent_and_child_cwd(
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    spans: &[ChildCwdSpan],
    cwd: &mut CwdTaint,
    active_child: &mut Option<(usize, usize, CwdTaint)>,
    result: &mut LintResult,
) {
    let Some(mut cursor) = resume_active_child_cwd(line, line_num, taint, active_child, result)
    else {
        return;
    };

    for span in spans.iter().filter(|s| s.start_line == line_num) {
        if span.match_start < cursor {
            continue;
        }
        if span.match_start > cursor {
            let prefix = pad_outside(line, cursor, span.match_start);
            track_cwd_taint(&prefix, line_num, taint, cwd, result);
        }
        let mut child_cwd = cwd.clone();
        if span.end_line == line_num {
            let child_part = pad_outside(line, span.body_start, span.end_col);
            track_cwd_taint(&child_part, line_num, taint, &mut child_cwd, result);
            cursor = (span.end_col + 1).min(line.len());
        } else {
            let child_part = pad_outside(line, span.body_start, line.len());
            track_cwd_taint(&child_part, line_num, taint, &mut child_cwd, result);
            *active_child = Some((span.end_line, span.end_col, child_cwd));
            return;
        }
    }

    if cursor < line.len() {
        if cursor == 0 {
            track_cwd_taint(line, line_num, taint, cwd, result);
        } else {
            let suffix = pad_outside(line, cursor, line.len());
            track_cwd_taint(&suffix, line_num, taint, cwd, result);
        }
    }
}

fn is_cwd_comment_start(bytes: &[u8], i: usize) -> bool {
    i == 0 || bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b';' | b'&' | b'|')
}

#[derive(Clone, Copy)]
enum CwdSepKind {
    Semi,
    Cond,
    Pipe,
    Background,
}

fn is_redir_amp(bytes: &[u8], i: usize) -> bool {
    (i > 0 && matches!(bytes[i - 1], b'>' | b'<')) || bytes.get(i + 1) == Some(&b'>')
}

fn is_redir_pipe(bytes: &[u8], i: usize) -> bool {
    (i > 0 && bytes[i - 1] == b'>') || (i >= 2 && bytes[i - 2] == b'>' && bytes[i - 1] == b'&')
}

fn cwd_clause_sep(bytes: &[u8], i: usize) -> Option<(usize, CwdSepKind)> {
    match bytes[i] {
        b';' => Some((1, CwdSepKind::Semi)),
        b'&' if bytes.get(i + 1) == Some(&b'&') => Some((2, CwdSepKind::Cond)),
        b'|' if bytes.get(i + 1) == Some(&b'|') => Some((2, CwdSepKind::Cond)),
        b'&' if !is_redir_amp(bytes, i) => Some((1, CwdSepKind::Background)),
        b'|' if !is_redir_pipe(bytes, i) => Some((1, CwdSepKind::Pipe)),
        _ => None,
    }
}

enum CwdScanStep {
    Advance(usize),
    Comment,
    Separator(usize, CwdSepKind),
}

fn step_quoted_byte(bytes: &[u8], i: usize, quote: &mut u8) -> usize {
    let b = bytes[i];
    if *quote == b'"' && b == b'\\' && i + 1 < bytes.len() {
        return 2;
    }
    if b == *quote {
        *quote = 0;
    }
    1
}

fn update_group_depth(b: u8, depth: &mut usize) {
    match b {
        b'(' | b'{' => *depth = depth.saturating_add(1),
        b')' | b'}' => *depth = depth.saturating_sub(1),
        _ => {}
    }
}

fn step_cwd_clause_scan(
    bytes: &[u8],
    i: usize,
    quote: &mut u8,
    group_depth: &mut usize,
) -> CwdScanStep {
    if *quote != 0 {
        return CwdScanStep::Advance(step_quoted_byte(bytes, i, quote));
    }
    let b = bytes[i];
    if b == b'\\' && i + 1 < bytes.len() {
        return CwdScanStep::Advance(2);
    }
    if matches!(b, b'\'' | b'"') {
        *quote = b;
        return CwdScanStep::Advance(1);
    }
    if b == b'#' && is_cwd_comment_start(bytes, i) {
        return CwdScanStep::Comment;
    }
    if let Some((len, kind)) = cwd_clause_sep(bytes, i) {
        return CwdScanStep::Separator(len, kind);
    }
    update_group_depth(b, group_depth);
    CwdScanStep::Advance(1)
}

struct CwdClause<'a> {
    offset: usize,
    text: &'a str,
    conditional: bool,
    subshell: bool,
}

fn make_cwd_clause<'a>(
    offset: usize,
    text: &'a str,
    conditional: bool,
    subshell: bool,
) -> CwdClause<'a> {
    CwdClause {
        offset,
        text,
        conditional,
        subshell,
    }
}

fn split_cwd_clauses(line: &str) -> Vec<CwdClause<'_>> {
    let bytes = line.as_bytes();
    let mut clauses = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote = 0u8;
    let mut group_depth = 0usize;
    let mut clause_grouped = false;
    let mut next_cond = false;
    let mut in_pipe = false;
    while i < bytes.len() {
        match step_cwd_clause_scan(bytes, i, &mut quote, &mut group_depth) {
            CwdScanStep::Advance(n) => {
                clause_grouped |= group_depth > 0;
                i += n;
            }
            CwdScanStep::Comment => {
                let sub = clause_grouped || in_pipe;
                clauses.push(make_cwd_clause(start, &line[start..i], next_cond, sub));
                return clauses;
            }
            CwdScanStep::Separator(sep, kind) => {
                let sub = clause_grouped
                    || in_pipe
                    || matches!(kind, CwdSepKind::Pipe | CwdSepKind::Background);
                clauses.push(make_cwd_clause(start, &line[start..i], next_cond, sub));
                next_cond = matches!(kind, CwdSepKind::Cond);
                in_pipe = matches!(kind, CwdSepKind::Pipe);
                clause_grouped = group_depth > 0;
                i += sep;
                start = i;
            }
        }
    }
    let sub = clause_grouped || in_pipe;
    clauses.push(make_cwd_clause(start, &line[start..], next_cond, sub));
    clauses
}

fn is_cd_flag(tok: &str) -> bool {
    tok.starts_with('-')
        && tok.len() > 1
        && tok[1..]
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || b == b'@')
}

fn cd_target_arg(args: &str) -> &str {
    let mut after_double_dash = false;
    for tok in args.split_whitespace() {
        if after_double_dash || tok == "-" {
            return tok;
        }
        if tok == "--" {
            after_double_dash = true;
            continue;
        }
        if tok.contains('>') || tok.contains('<') || is_cd_flag(tok) {
            continue;
        }
        return tok;
    }
    ""
}

fn apply_cd_clause(
    clause: &CwdClause<'_>,
    cd_col: usize,
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    cwd: &mut CwdTaint,
) {
    let args = clause.text.get(cd_col + 2..).unwrap_or("");
    let target = cd_target_arg(args);
    if target.contains('$') {
        let kind = taint.line_taint(line_num, line);
        if kind != TaintKind::Clean {
            cwd.oldpwd = cwd.kind;
            cwd.kind = Some(kind);
        }
        return;
    }
    let unquoted = target.trim_matches(|c| c == '"' || c == '\'');
    if unquoted == "-" {
        let next = cwd.oldpwd.or(cwd.kind);
        cwd.oldpwd = cwd.kind;
        cwd.kind = next;
        return;
    }
    if !clause.conditional && !clause.subshell && unquoted.starts_with('/') {
        cwd.oldpwd = cwd.kind;
        cwd.kind = None;
    }
}

fn check_rm_clause(
    clause: &str,
    clause_offset: usize,
    rm_col: usize,
    line_len: usize,
    line_num: usize,
    kind: TaintKind,
    result: &mut LintResult,
) {
    let args = clause.get(rm_col + 2..).unwrap_or("");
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
        let span = Span::new(
            line_num + 1,
            clause_offset + rm_col + 1,
            line_num + 1,
            line_len,
        );
        result.add(Diagnostic::new(
            "SEC010",
            severity_for(kind),
            "Path traversal risk in rm - working directory was changed by an unvalidated cd on an earlier line",
            span,
        ));
    }
}

fn track_cwd_taint(
    line: &str,
    line_num: usize,
    taint: &TaintMap,
    cwd: &mut CwdTaint,
    result: &mut LintResult,
) {
    for clause in split_cwd_clauses(line) {
        if let Some(cd_col) = find_command(clause.text, "cd") {
            apply_cd_clause(&clause, cd_col, line, line_num, taint, cwd);
            continue;
        }
        if let (Some(kind), Some(rm_col)) = (cwd.kind, find_command(clause.text, "rm")) {
            check_rm_clause(
                clause.text,
                clause.offset,
                rm_col,
                line.len(),
                line_num,
                kind,
                result,
            );
        }
    }
}

/// Maximum number of lines a single-quoted `sh -c '...'` child script may span.
const CHILD_SHELL_MAX_LINES: usize = 64;

struct MaskedChildSource {
    for_file_ops: Vec<String>,
    for_parent_cwd: Vec<String>,
    unmasked_child_spans: Vec<ChildCwdSpan>,
    child_line_mask: Vec<bool>,
}

/// GH-528: the single-quoted script of `sh -c` / `bash -c` (single-line or
/// multi-line) is a different shell scope; its `$1`..`$9` / `$@` / `$*` are
/// that child's own positionals, not this script's input. Replace ONLY child
/// positional parameters for file-op checks (preserving spans and keeping all
/// non-positional variables, env vars, and child-internal sources visible) when
/// positive allowlists across preceding context, opener prefix, forwarded-arg
/// provenance, and child body confirm a clean child shell scope with no
/// preceding directory changes.
fn mask_child_shell_source(
    lines: &[&str],
    taint: &TaintMap,
    regions: &crate::linter::quoting::QuotedRegions,
) -> MaskedChildSource {
    static CHILD_OPEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"\b(?:ba|da|z|k)?sh(?:[ \t]+(?:-[a-zA-Z0-9]+|--[a-zA-Z0-9-]+|-o[ \t]+[a-zA-Z0-9_-]+))*[ \t]+-[a-zA-Z]*c[a-zA-Z]*[ \t]+(?:--[ \t]+)?'",
        )
        .unwrap()
    });
    let owned: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    let mut out = MaskedChildSource {
        for_file_ops: owned.clone(),
        for_parent_cwd: owned,
        unmasked_child_spans: Vec::new(),
        child_line_mask: vec![false; lines.len()],
    };
    let allow_positional_mask = !regions.has_unterminated();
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
                allow_positional_mask,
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

fn consume_simple_braced_ident(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut j = start + 1;
    while bytes
        .get(j)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        j += 1;
    }
    (bytes.get(j) == Some(&b'}')).then_some(j + 1)
}

fn consume_simple_cmdsub(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start;
    while j < bytes.len() && bytes[j] != b')' {
        let b = bytes[j];
        if !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b' ' | b'.' | b'-' | b'/')) {
            return None;
        }
        j += 1;
    }
    (j > start && j < bytes.len()).then_some(j + 1)
}

fn consume_simple_preceding_dollar(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes.get(i + 1) {
        Some(b'{') => consume_simple_braced_ident(bytes, i + 2),
        Some(b'(') => consume_simple_cmdsub(bytes, i + 2),
        _ => Some(i + 1),
    }
}

fn step_self_contained_quoted(bytes: &[u8], i: &mut usize, quote: &mut Option<u8>) -> bool {
    let b = bytes[*i];
    if Some(b) == *quote {
        *quote = None;
        *i += 1;
        return true;
    }
    if *quote == Some(b'"') && b == b'$' {
        let Some(next) = consume_simple_preceding_dollar(bytes, *i) else {
            return false;
        };
        *i = next;
        return true;
    }
    *i += 1;
    true
}

const PRECEDING_ALLOWED_COMMANDS: &[&str] = &[
    "true",
    "false",
    ":",
    "exit",
    "echo",
    "mkdir",
    "touch",
    "rm",
    "cp",
    "mv",
    "ln",
    "cat",
    "chmod",
    "chown",
    "chgrp",
    "install",
    "test",
    "[",
    "cd",
    "pwd",
    "ls",
    "git",
    "mktemp",
    "dirname",
    "basename",
    "sleep",
    "date",
    "id",
    "uname",
    "whoami",
    "grep",
    "sed",
    "head",
    "tail",
    "cut",
    "tr",
    "sort",
    "uniq",
    "wc",
    "tee",
    "tar",
    "gzip",
    "curl",
    "wget",
    "systemctl",
    "forjar",
];

fn is_sensitive_env_var(name: &str) -> bool {
    name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || matches!(
            name,
            "PATH"
                | "path"
                | "IFS"
                | "ENV"
                | "BASH_ENV"
                | "CDPATH"
                | "cdpath"
                | "SHELLOPTS"
                | "BASHOPTS"
                | "TMPDIR"
                | "HOME"
                | "ZDOTDIR"
                | "PS4"
                | "FPATH"
                | "fpath"
                | "MODULE_PATH"
                | "module_path"
                | "SHELL"
                | "SUDO_ASKPASS"
                | "GCONV_PATH"
                | "BASH_LOADABLES_PATH"
                | "PWD"
                | "OLDPWD"
                | "DIRSTACK"
                | "dirstack"
                | "_"
        )
}

fn step_self_contained_unquoted(bytes: &[u8], i: &mut usize, quote: &mut Option<u8>) -> bool {
    let b = bytes[*i];
    if matches!(b, b'#' | b'(' | b')' | b'{' | b'}') {
        return false;
    }
    if b == b'\'' || b == b'"' {
        *quote = Some(b);
        *i += 1;
        return true;
    }
    if b == b'$' {
        let Some(next) = consume_simple_preceding_dollar(bytes, *i) else {
            return false;
        };
        *i = next;
        return true;
    }
    *i += 1;
    true
}

fn step_self_contained_byte(bytes: &[u8], i: &mut usize, quote: &mut Option<u8>) -> bool {
    if quote.is_some() {
        step_self_contained_quoted(bytes, i, quote)
    } else {
        step_self_contained_unquoted(bytes, i, quote)
    }
}

fn is_single_shell_word(rhs: &str) -> bool {
    let mut quote: Option<u8> = None;
    for &b in rhs.as_bytes() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if is_posix_blank(b) {
            return false;
        } else if b == b'\'' || b == b'"' {
            quote = Some(b);
        }
    }
    quote.is_none()
}

fn is_safe_set_opts(clause: &str) -> bool {
    let Some(rest) = clause
        .strip_prefix("set ")
        .or_else(|| clause.strip_prefix("set\t"))
    else {
        return false;
    };
    let mut iter = rest.split_whitespace();
    let mut seen = false;
    while let Some(tok) = iter.next() {
        seen = true;
        match tok {
            "-e" | "-u" | "-eu" | "-ue" | "-x" | "-ex" | "-eux" => {}
            "-o" | "-euo" => {
                let Some(opt) = iter.next() else {
                    return false;
                };
                if !matches!(opt, "pipefail" | "errexit" | "nounset") {
                    return false;
                }
            }
            _ => return false,
        }
    }
    seen
}

fn is_export_or_readonly_prefix(rest: &str) -> bool {
    rest.starts_with("export ")
        || rest.starts_with("export\t")
        || rest.starts_with("readonly ")
        || rest.starts_with("readonly\t")
}

fn is_allowed_preceding_assign(rest: &str) -> Option<bool> {
    let (lhs, rhs) = rest.split_once('=')?;
    is_bare_shell_ident(lhs)
        .then(|| !is_sensitive_env_var(lhs) && (is_mktemp_cmdsub(rhs) || is_single_shell_word(rhs)))
}

fn clause_is_allowed_preceding(clause: &str) -> bool {
    let trimmed = clause.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with(['<', '>']) {
        return false;
    }
    let rest = trimmed
        .strip_prefix("! ")
        .or_else(|| trimmed.strip_prefix("!\t"))
        .map_or(trimmed, str::trim_start);
    if rest.is_empty() {
        return true;
    }
    if is_export_or_readonly_prefix(rest) {
        return is_pure_export_or_readonly(rest);
    }
    if rest.starts_with("set ") || rest.starts_with("set\t") {
        return is_safe_set_opts(rest);
    }
    if let Some(ok) = is_allowed_preceding_assign(rest) {
        return ok;
    }
    rest.split_whitespace()
        .next()
        .is_some_and(|cmd| PRECEDING_ALLOWED_COMMANDS.contains(&cmd))
}

fn line_is_strictly_self_contained(line: &str) -> bool {
    let trimmed_end = line.trim_end();
    if trimmed_end.ends_with('&')
        || trimmed_end.ends_with('|')
        || line.contains(['\\', '`'])
        || line.contains("<<")
        || line.contains("[[")
        || line.contains("$'")
        || (line.contains("${") && line.contains('='))
        || !line.split([';', '&', '|']).all(clause_is_allowed_preceding)
    {
        return false;
    }
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        if !step_self_contained_byte(bytes, &mut i, &mut quote) {
            return false;
        }
    }
    quote.is_none()
}

fn preceding_lines_are_simple(lines: &[&str], open_idx: usize) -> bool {
    for &line in &lines[..open_idx] {
        if has_non_blank_whitespace(line) {
            return false;
        }
        if line.trim_start().starts_with('#') {
            continue;
        }
        if !line_is_strictly_self_contained(line) {
            return false;
        }
    }
    true
}

fn is_valid_env_assign(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    is_bare_shell_ident(name) && !is_sensitive_env_var(name)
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
            &["-H", "-E", "-n", "-i", "-k", "-K", "-v"],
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
    if match_start > 0 && !is_posix_blank(line.as_bytes()[match_start - 1]) {
        return false;
    }
    let prefix = line.get(..match_start).unwrap_or("");
    if has_non_blank_whitespace(prefix)
        || prefix.contains([
            ';', '&', '|', '<', '>', '(', ')', '{', '}', '\'', '"', '\\', '`', '$', '#', '*', '?',
            '[', '~',
        ])
    {
        return false;
    }
    let tokens: Vec<&str> = prefix.split_whitespace().collect();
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

fn slice_has_only_child_positionals(slice: &str) -> bool {
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let Some(len) = child_positional_len(bytes, i, bytes.len()) else {
                return false;
            };
            i += len;
            continue;
        }
        if bytes[i] == b'{' || bytes[i] == b'}' {
            return false;
        }
        i += 1;
    }
    true
}

fn child_clause_is_safe(part: &str) -> bool {
    let words: Vec<&str> = part.split_whitespace().collect();
    for (w_idx, &w) in words.iter().enumerate() {
        let canon: String = w.chars().filter(|&c| c != '"').collect();
        if matches!(
            canon.as_str(),
            "eval"
                | "alias"
                | "trap"
                | "function"
                | "source"
                | "."
                | "read"
                | "shopt"
                | "enable"
                | "zmodload"
                | "autoload"
        ) {
            return false;
        }
        if canon == "set" && set_args_rebind(&words[w_idx + 1..]) {
            return false;
        }
    }
    true
}

fn child_body_is_safe_to_scope(lines: &[&str], start: (usize, usize), end: (usize, usize)) -> bool {
    for (idx, line) in lines.iter().enumerate().take(end.0 + 1).skip(start.0) {
        let from = if idx == start.0 { start.1 } else { 0 };
        let to = if idx == end.0 { end.1 } else { line.len() };
        let Some(slice) = line.get(from..to) else {
            return false;
        };
        if has_non_blank_whitespace(slice)
            || slice.contains(['\\', '`', '(', ')', '<', '>'])
            || !slice_has_only_child_positionals(slice)
            || !slice.split([';', '&', '|']).all(child_clause_is_safe)
        {
            return false;
        }
    }
    true
}

fn is_simple_sh_c_open(open_text: &str) -> bool {
    let mut parts = open_text.split_whitespace();
    let Some(_sh) = parts.next() else {
        return false;
    };
    let Some(flag) = parts.next() else {
        return false;
    };
    let Some(quote) = parts.next() else {
        return false;
    };
    flag.starts_with('-') && !flag.starts_with("--") && quote == "'" && parts.next().is_none()
}

fn mark_child_lines(mask: &mut [bool], start_line: usize, end_line: usize) {
    let last = end_line.min(mask.len().saturating_sub(1));
    for slot in mask.iter_mut().take(last + 1).skip(start_line) {
        *slot = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn try_mask_child_match(
    lines: &[&str],
    idx: usize,
    span: (usize, usize),
    taint: &TaintMap,
    regions: &crate::linter::quoting::QuotedRegions,
    allow_positional_mask: bool,
    skip_until: &mut Option<(usize, usize)>,
    out: &mut MaskedChildSource,
) {
    let (match_start, body_start) = span;
    if skip_until.is_some_and(|end| (idx, match_start) <= end) {
        return;
    }
    if regions.is_literal(idx + 1, match_start + 1) {
        return;
    }
    let line_joins = regions.layout().get(idx).is_some_and(|l| l.joins);
    let simple_open = lines[idx]
        .get(match_start..body_start)
        .is_some_and(is_simple_sh_c_open);
    let bounded_close = find_child_close(lines, idx, body_start, regions, CHILD_SHELL_MAX_LINES);
    let escaped_close = find_child_close_with_escapes(lines, idx, body_start, regions);
    let has_quote_escape = escaped_close != bounded_close;
    let Some((close_idx, close_col)) = escaped_close.or(bounded_close) else {
        return;
    };
    *skip_until = Some((close_idx, close_col));
    mark_child_lines(&mut out.child_line_mask, idx, close_idx);
    if !allow_positional_mask
        || line_joins
        || !simple_open
        || bounded_close.is_none()
        || has_quote_escape
        || !preceding_lines_are_simple(lines, idx)
        || !is_allowed_child_command(lines[idx], match_start)
        || !is_clean_close_boundary(lines[close_idx], close_col)
        || !forwarded_args_are_clean(lines, idx, close_idx, close_col + 1, taint)
        || !child_body_is_safe_to_scope(lines, (idx, body_start), (close_idx, close_col))
        || file_changes_dir(&lines[..idx])
    {
        out.unmasked_child_spans.push(ChildCwdSpan {
            start_line: idx,
            match_start,
            body_start,
            end_line: close_idx,
            end_col: close_col,
        });
        return;
    }
    blank_child_positionals(
        &mut out.for_file_ops,
        (idx, body_start),
        (close_idx, close_col),
    );
    blank_child_span(
        &mut out.for_parent_cwd,
        (idx, body_start.saturating_sub(1)),
        (close_idx, (close_col + 1).min(lines[close_idx].len())),
    );
}

fn squote_concat_skip_len(bytes: &[u8], i: usize) -> usize {
    if bytes.get(i..i + 4) == Some(b"'\\''") {
        4
    } else if bytes.get(i..i + 5) == Some(b"'\"'\"'") {
        5
    } else if bytes.get(i + 1) == Some(&b'\'') {
        2
    } else {
        0
    }
}

fn find_unconcatenated_squote(line: &str, from: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            let skip = squote_concat_skip_len(bytes, i);
            if skip > 0 {
                i += skip;
                continue;
            }
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_child_close_with_escapes(
    lines: &[&str],
    start_idx: usize,
    start_col: usize,
    regions: &crate::linter::quoting::QuotedRegions,
) -> Option<(usize, usize)> {
    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        if idx > start_idx && is_heredoc_line(regions, idx) {
            return None;
        }
        let from = if idx == start_idx { start_col } else { 0 };
        if let Some(col) = find_unconcatenated_squote(line, from) {
            return Some((idx, col));
        }
    }
    None
}

fn find_child_close(
    lines: &[&str],
    start_idx: usize,
    start_col: usize,
    regions: &crate::linter::quoting::QuotedRegions,
    max_lines: usize,
) -> Option<(usize, usize)> {
    let limit = start_idx.saturating_add(max_lines).min(lines.len());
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

fn is_bare_shell_ident(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_pure_export_or_readonly(line: &str) -> bool {
    let s = line.trim();
    let Some(rest) = s
        .strip_prefix("export ")
        .or_else(|| s.strip_prefix("export\t"))
        .or_else(|| s.strip_prefix("readonly "))
        .or_else(|| s.strip_prefix("readonly\t"))
    else {
        return false;
    };
    let rest = rest.trim_start();
    if let Some((lhs, rhs)) = rest.split_once('=') {
        is_bare_shell_ident(lhs) && !is_sensitive_env_var(lhs) && is_pure_clean_rhs(rhs)
    } else {
        is_bare_shell_ident(rest) && !is_sensitive_env_var(rest)
    }
}

fn is_mktemp_cmdsub(rhs: &str) -> bool {
    let inner = rhs
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(rhs);
    let Some(body) = inner.strip_prefix("$(").and_then(|s| s.strip_suffix(')')) else {
        return false;
    };
    (body == "mktemp" || body.starts_with("mktemp "))
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b' ' | b'.' | b'-' | b'/'))
}

fn is_pure_clean_rhs(rhs: &str) -> bool {
    if is_mktemp_cmdsub(rhs) {
        return true;
    }
    if rhs.contains([
        ';', '&', '|', '$', '`', '(', ')', '<', '>', '\\', '~', '*', '?', '[',
    ]) {
        return false;
    }
    if let Some(inner) = rhs.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return !inner.contains('\'');
    }
    if let Some(inner) = rhs.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return !inner.contains('"');
    }
    !rhs.contains([' ', '\t', '\'', '"'])
}

fn is_pure_clean_assignment_line(line: &str, name: &str) -> bool {
    let mut s = line.trim();
    if let Some(rest) = s
        .strip_prefix("export ")
        .or_else(|| s.strip_prefix("readonly "))
    {
        s = rest.trim_start();
    }
    let Some(rest) = s.strip_prefix(name) else {
        return false;
    };
    let Some(rhs) = rest.strip_prefix('=') else {
        return false;
    };
    is_pure_clean_rhs(rhs)
}

fn line_writes_var(line: &str, name: &str) -> bool {
    if line.trim_start().starts_with('#') {
        return false;
    }
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(rel) = line[start..].find(name) {
        let pos = start + rel;
        let end = pos + name.len();
        let before_ok =
            pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
        if before_ok
            && (line[end..].starts_with('=')
                || line[end..].starts_with("+=")
                || line[end..].starts_with('['))
        {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn file_changes_dir(lines: &[&str]) -> bool {
    lines.iter().any(|l| {
        !l.trim_start().starts_with('#')
            && (line_has_shell_word(l, "cd")
                || line_has_shell_word(l, "chdir")
                || line_has_shell_word(l, "pushd")
                || line_has_shell_word(l, "popd"))
    })
}

fn var_is_clean(ctx: &ForwardedCtx<'_>, name: &str) -> bool {
    let preceding = &ctx.lines[..ctx.open_idx];
    if name == "_"
        || (matches!(name, "PWD" | "OLDPWD" | "DIRSTACK" | "dirstack")
            && file_changes_dir(preceding))
    {
        return false;
    }
    let taint_clean = (ctx.open_idx..=ctx.end_idx + 1)
        .all(|at| ctx.taint.var_taint(at, name) == TaintKind::Clean);
    if !taint_clean || line_writes_var(ctx.lines[ctx.open_idx], name) {
        return false;
    }
    let mut writes = 0usize;
    for &line in preceding {
        if line_writes_var(line, name) {
            if !is_pure_clean_assignment_line(line, name) {
                return false;
            }
            writes += 1;
        }
    }
    if writes > 0 {
        return true;
    }
    matches!(name, "HOME" | "TMPDIR") || (name == "PWD" && !file_changes_dir(preceding))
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

fn is_command_terminator(bytes: &[u8], i: usize, prev_escaped: bool, prev_redir: bool) -> bool {
    match bytes[i] {
        b';' | b')' => true,
        b'#' => !prev_escaped && !prev_redir && is_word_start_comment(bytes, i),
        b'&' => {
            let after_redir = !prev_escaped && i > 0 && matches!(bytes[i - 1], b'>' | b'<');
            let before_redir = bytes.get(i + 1) == Some(&b'>');
            !after_redir && !before_redir
        }
        b'|' => prev_escaped || !is_redir_pipe(bytes, i),
        _ => false,
    }
}

enum ScanStep {
    Continue,
    Done,
    Reject,
}

#[derive(Default)]
struct ForwardedScanState {
    quote: Option<u8>,
    prev_escaped: bool,
    prev_redir: bool,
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

fn step_unquoted_clean(rest: &str, i: &mut usize, st: &mut ForwardedScanState) -> ScanStep {
    let bytes = rest.as_bytes();
    let b = bytes[*i];
    if b == b'\\' {
        if *i + 1 >= bytes.len() {
            return ScanStep::Reject;
        }
        *i += 2;
        st.prev_escaped = true;
        st.prev_redir = false;
        return ScanStep::Continue;
    }
    let was_escaped = st.prev_escaped;
    let was_redir = st.prev_redir;
    st.prev_escaped = false;
    st.prev_redir = false;
    if b == b'\'' || b == b'"' {
        st.quote = Some(b);
        *i += 1;
        return ScanStep::Continue;
    }
    if matches!(b, b'(' | b'`' | b'~' | b'*' | b'?' | b'[' | b'$') {
        return ScanStep::Reject;
    }
    if is_command_terminator(bytes, *i, was_escaped, was_redir) {
        return ScanStep::Done;
    }
    if matches!(b, b'&' | b'|') {
        st.prev_redir = true;
    }
    *i += 1;
    ScanStep::Continue
}

fn scan_clean_forwarded_line(rest: &str, ctx: &ForwardedCtx<'_>) -> bool {
    if has_non_blank_whitespace(rest) {
        return false;
    }
    let len = rest.len();
    let mut st = ForwardedScanState::default();
    let mut i = 0;
    while i < len {
        if st.quote.is_some() {
            st.prev_escaped = false;
            st.prev_redir = false;
            if !step_quoted_clean(rest, &mut i, &mut st.quote, ctx) {
                return false;
            }
            continue;
        }
        match step_unquoted_clean(rest, &mut i, &mut st) {
            ScanStep::Continue => {}
            ScanStep::Done => return true,
            ScanStep::Reject => return false,
        }
    }
    st.quote.is_none()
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
            replace_positionals_in_range(line, from, to, b' ');
        }
    }
}

fn replace_positionals_in_range(line: &mut String, from: usize, to: usize, fill: u8) {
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
    let ch = char::from(fill);
    for (s, e) in spans {
        let rep: String = std::iter::repeat_n(ch, e - s).collect();
        line.replace_range(s..e, &rep);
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
