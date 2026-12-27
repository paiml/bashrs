//! SC2164: Use cd ... || exit in case cd fails
//!
//! # Examples
//!
//! Bad:
//! ```bash
//! cd /some/directory
//! ./script.sh  # Runs in wrong directory if cd fails!
//! ```
//!
//! Good:
//! ```bash
//! cd /some/directory || exit
//! ./script.sh
//! ```
//!
//! # Rationale
//!
//! If cd fails, subsequent commands run in the wrong directory:
//! - Can cause data loss
//! - Can execute wrong scripts
//! - Hard to debug failures
//!
//! Always check cd exit status or use `set -e`.
//!
//! # Auto-fix
//!
//! Add || exit to cd command

use crate::linter::shell_words::mask_text;
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};
use regex::Regex;

/// Check for cd without error handling
static PATTERN: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\bcd\s+([^\s;&|]+)").unwrap());

static COND_END: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"(?:^|[;\s])(?:then|do)(?:[;\s]|$)").unwrap());

/// Offset of `cd` in a command segment (optionally `!`-negated), if it starts
/// with `cd` plus whitespace. `base` is the segment's byte offset in the line.
fn cd_start_in(seg: &str, base: usize) -> Option<usize> {
    let lead = seg.len() - seg.trim_start().len();
    let t = seg.trim_start();
    let neg = t.strip_prefix('!').map_or(t, |r| r.trim_start());
    let off = base + lead + (t.len() - neg.len());
    let after = neg.strip_prefix("cd")?;
    after.starts_with(char::is_whitespace).then_some(off)
}

/// Byte offset of the cd whose exit status is tested: the LAST command of the
/// condition list of if/elif/while/until (optionally `!`-negated). Earlier
/// commands in the list, and a standalone `! cd`, are still checked.
fn condition_cd_offset(line: &str) -> Option<usize> {
    let t = line.trim_start();
    let word_end = t.find(char::is_whitespace)?;
    if !["if", "elif", "while", "until"].contains(&&t[..word_end]) {
        return None;
    }
    let rest = &t[word_end..];
    let base = line.len() - rest.len();
    let end = COND_END.find(rest).map_or(rest.len(), |m| m.start());
    let cond = rest[..end].trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    let last = cond.rfind(';').map_or(0, |i| i + 1);
    cd_start_in(&cond[last..], base + last)
}

/// Whole-line skips: comments or inline handling.
fn is_skipped_line(line: &str) -> bool {
    line.trim_start().starts_with('#')
        || line.contains("|| exit")
        || line.contains("|| return")
        || line.contains("&& ")
}

/// Any `||` handler after the cd counts as handled (shellcheck parity, #587).
fn has_or_handler(rest: &str) -> bool {
    rest.contains("||")
}

fn build_diagnostic(line_num: usize, line: &str, cap: &regex::Captures<'_>) -> Diagnostic {
    let full_match = cap.get(0).unwrap();
    let directory = line.get(cap.get(1).unwrap().range()).unwrap_or("");
    let start_col = full_match.start() + 1;
    let end_col = full_match.end() + 1;

    Diagnostic::new(
        "SC2164",
        Severity::Warning,
        "Use 'cd ... || exit' in case cd fails",
        Span::new(line_num, start_col, line_num, end_col),
    )
    .with_fix(Fix::new(format!("cd {} || exit", directory)))
}

/// `sudo cd` runs cd in a child process that changes no directory for this
/// shell; ShellCheck reports it as SC2232, not SC2164 (#705).
fn preceded_by_sudo(line: &str, at: usize) -> bool {
    let before = line[..at].trim_end();
    match before.strip_suffix("sudo") {
        Some(rest) => rest
            .chars()
            .last()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_'),
        None => false,
    }
}

/// `code` is `line` with filler in place of text that no shell runs (#1489).
fn check_line(line_num: usize, line: &str, code: &str, result: &mut LintResult) {
    if is_skipped_line(line) {
        return;
    }
    let cond = condition_cd_offset(line);
    for cap in PATTERN.captures_iter(code) {
        let full = cap.get(0).unwrap();
        if Some(full.start()) == cond || preceded_by_sudo(line, full.start()) {
            continue;
        }
        let end = full.end();
        if !has_or_handler(&line[end..]) {
            result.add(build_diagnostic(line_num, line, &cap));
        }
    }
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    // Simple detection; negative-lookahead improvement tracked by PMAT-249.
    let masked = mask_text(source);
    for ((idx, line), code) in source.lines().enumerate().zip(masked.lines()) {
        check_line(idx + 1, line, code, &mut result);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2164_sudo_cd_not_flagged() {
        assert_eq!(check("sudo cd /root").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_plain_cd_still_flagged_after_sudo_line() {
        assert_eq!(check("cd /root").diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2164_basic_detection() {
        let script = "cd /tmp";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2164");
    }

    #[test]
    fn test_sc2164_autofix() {
        let script = "cd /tmp";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert!(result.diagnostics[0].fix.is_some());
        assert_eq!(
            result.diagnostics[0].fix.as_ref().unwrap().replacement,
            "cd /tmp || exit"
        );
    }

    #[test]
    fn test_sc2164_with_variable() {
        let script = "cd \"$HOME/projects\"";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2164_relative_path() {
        let script = "cd ../..";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2164_false_positive_with_exit() {
        let script = "cd /tmp || exit";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_false_positive_with_return() {
        let script = "cd /tmp || return";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_false_positive_in_comment() {
        let script = "# cd /tmp";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_in_script() {
        let script = "cd /var/log\ngrep ERROR syslog";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2164_with_tilde() {
        let script = "cd ~/documents";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2164_false_positive_with_and() {
        let script = "cd /tmp && ls";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_condition_contexts_not_flagged() {
        // shellcheck 0.8.0 is silent: cd's status is tested by the construct
        for script in [
            "if cd /tmp; then echo a; fi",
            "while cd /z; do break; done",
            "until cd /z; do sleep 1; done",
            "if ! cd /q; then exit; fi",
            "elif cd /q; then :",
        ] {
            let result = check(script);
            assert_eq!(result.diagnostics.len(), 0, "false positive: {script}");
        }
    }

    #[test]
    fn test_sc2164_plain_cd_still_flagged_after_condition_fix() {
        assert_eq!(check("cd /w; echo c").diagnostics.len(), 1);
        assert_eq!(check("if true; then cd /w; fi").diagnostics.len(), 1);
    }

    // Issue #587: any `||` handler after cd counts (shellcheck parity)
    #[test]
    fn test_sc2164_or_true_not_flagged() {
        assert_eq!(check("cd /tmp || true").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2164_or_brace_group_not_flagged() {
        let script = "cd \"$d\" || { echo no; exit 1; }";
        assert_eq!(check(script).diagnostics.len(), 0);
    }

    // PR #590 review: only the condition cd is exempt, not the whole line
    #[test]
    fn test_sc2164_if_condition_then_body_cd_flagged() {
        let r = check("if cd /a; then cd /b; fi");
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(
            r.diagnostics[0].fix.as_ref().unwrap().replacement,
            "cd /b || exit"
        );
    }

    #[test]
    fn test_sc2164_while_condition_do_body_cd_flagged() {
        let r = check("while cd /a; do cd /b; done");
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(
            r.diagnostics[0].fix.as_ref().unwrap().replacement,
            "cd /b || exit"
        );
    }

    #[test]
    fn test_sc2164_condition_only_still_not_flagged() {
        assert_eq!(check("if cd /a; then echo ok; fi").diagnostics.len(), 0);
    }

    fn count(s: &str) -> usize {
        check(s).diagnostics.len()
    }

    // PR #590 re-review: shellcheck 0.8.0 flags standalone `! cd`
    #[test]
    fn test_sc2164_standalone_negated_cd_flagged() {
        assert_eq!(count("! cd /q"), 1);
        assert_eq!(count("! cd /q; echo oops"), 1);
        assert_eq!(count("! cd /a; cd /b"), 2);
    }

    #[test]
    fn test_sc2164_negated_condition_exempt() {
        for s in [
            "if ! cd /q; then exit; fi",
            "while ! cd /q; do sleep 1; done",
            "until ! cd /q; do sleep 1; done",
            "elif ! cd /q; then :",
        ] {
            assert_eq!(count(s), 0, "{s}");
        }
    }

    // only the LAST command of the condition list is tested
    #[test]
    fn test_sc2164_condition_list_only_last_cd_exempt() {
        assert_eq!(count("if cd /a; echo x; then echo ok; fi"), 1);
        assert_eq!(count("while cd /a; echo x; do break; done"), 1);
        let r = check("if cd /a; cd /b; then echo ok; fi");
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(
            r.diagnostics[0].fix.as_ref().unwrap().replacement,
            "cd /a || exit"
        );
        assert_eq!(count("while cd /a; cd /b; do break; done"), 1);
        assert_eq!(count("if echo x; cd /b; then echo ok; fi"), 0);
    }

    #[test]
    fn test_sc2164_condition_whitespace_forms() {
        for s in [
            "if !  cd /q; then exit; fi",
            "if cd\t/tmp; then echo a; fi",
            "if\tcd /tmp; then echo a; fi",
            "if   cd /tmp; then echo a; fi",
            "  if cd /tmp; then echo a; fi",
            "\tif ! cd /tmp; then echo a; fi",
            "    while  cd /z; do break; done",
        ] {
            assert_eq!(count(s), 0, "false positive: {s:?}");
        }
        assert_eq!(count("  cd /tmp"), 1);
        assert_eq!(count("  if true; then cd /w; fi"), 1);
    }

    #[test]
    fn test_sc2164_cd_start_in_offset_skips_leading_space_and_adds_base() {
        assert_eq!(cd_start_in("cd /tmp", 0), Some(0));
        assert_eq!(cd_start_in("  cd /tmp", 4), Some(6));
        assert_eq!(cd_start_in("cd\t/tmp", 0), Some(0));
    }

    #[test]
    fn test_sc2164_cd_start_in_negated_offset_points_at_cd_word() {
        assert_eq!(cd_start_in("!cd /q", 0), Some(1));
        assert_eq!(cd_start_in("! cd /q", 0), Some(2));
        assert_eq!(cd_start_in("  !  cd /q", 3), Some(8));
    }

    #[test]
    fn test_sc2164_cd_start_in_needs_whitespace_after_cd() {
        assert_eq!(cd_start_in("cd", 0), None);
        assert_eq!(cd_start_in("cd;", 0), None);
        assert_eq!(cd_start_in("cdx /tmp", 0), None);
        assert_eq!(cd_start_in("!cd", 0), None);
    }

    #[test]
    fn test_sc2164_cd_start_in_rejects_other_leading_words() {
        assert_eq!(cd_start_in("echo cd /x", 0), None);
        assert_eq!(cd_start_in("!!cd /x", 0), None);
        assert_eq!(cd_start_in("!", 0), None);
        assert_eq!(cd_start_in("   ", 0), None);
        assert_eq!(cd_start_in("", 0), None);
    }
}
