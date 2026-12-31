// SC2062: Quote the grep pattern so the shell won't interpret it

use crate::linter::{Diagnostic, LintResult, Severity, Span};

struct Word {
    start: usize,
    end: usize,
    has_unquoted_glob: bool,
    is_sep: bool,
}

impl Word {
    fn sep(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            has_unquoted_glob: false,
            is_sep: true,
        }
    }
}

enum FlagKind {
    Positional,
    EndOpts,
    PatternNext,
    PatternInline,
    FileNext,
    FileInline,
    ValueNext,
    Bool,
}

fn is_sep_byte(b: u8) -> bool {
    matches!(b, b'|' | b';' | b'&' | b'(' | b')' | b'`')
}

fn sep_len(bytes: &[u8], i: usize) -> usize {
    if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'(') {
        2
    } else if is_sep_byte(bytes[i]) {
        1
    } else {
        0
    }
}

fn is_word_break(bytes: &[u8], i: usize) -> bool {
    matches!(bytes[i], b' ' | b'\t') || sep_len(bytes, i) > 0
}

fn scan_quoted(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if quote == b'"' => i = (i + 2).min(bytes.len()),
            b if b == quote => return i + 1,
            _ => i += 1,
        }
    }
    i
}

fn scan_word(bytes: &[u8], start: usize) -> (Word, usize) {
    let mut i = start;
    let mut has_unquoted_glob = false;
    while i < bytes.len() && !is_word_break(bytes, i) {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            q @ (b'\'' | b'"') => i = scan_quoted(bytes, i, q),
            b'*' | b'?' | b'[' => {
                has_unquoted_glob = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    let word = Word {
        start,
        end: i,
        has_unquoted_glob,
        is_sep: false,
    };
    (word, i)
}

fn next_word(bytes: &[u8], mut i: usize) -> Option<(Word, usize)> {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let b = *bytes.get(i)?;
    if b == b'#' {
        return None;
    }
    let slen = sep_len(bytes, i);
    if slen > 0 {
        return Some((Word::sep(i, i + slen), i + slen));
    }
    Some(scan_word(bytes, i))
}

fn tokenize_line(line: &str) -> Vec<Word> {
    let bytes = line.as_bytes();
    let mut words = Vec::new();
    let mut i = 0;
    while let Some((word, next)) = next_word(bytes, i) {
        words.push(word);
        i = next;
    }
    words
}

fn classify_prefix_flag(text: &str) -> FlagKind {
    if text.starts_with("-e") || text.starts_with("--regexp=") {
        FlagKind::PatternInline
    } else if text.starts_with("-f") || text.starts_with("--file=") {
        FlagKind::FileInline
    } else if text.starts_with('-') && text.len() > 1 {
        FlagKind::Bool
    } else {
        FlagKind::Positional
    }
}

fn classify_flag(text: &str) -> FlagKind {
    match text {
        "--" => FlagKind::EndOpts,
        "-e" | "--regexp" => FlagKind::PatternNext,
        "-f" | "--file" => FlagKind::FileNext,
        "-m" | "--max-count" | "-A" | "-B" | "-C" | "--label" | "--include" | "--exclude"
        | "--exclude-dir" => FlagKind::ValueNext,
        _ => classify_prefix_flag(text),
    }
}

#[derive(Default)]
struct GrepScan {
    after_dd: bool,
    expect_pattern: bool,
    skip_next: bool,
    saw_e_or_f: bool,
}

impl GrepScan {
    fn step(&mut self, line: &str, arg: &Word) -> Option<bool> {
        if self.after_dd {
            return Some(arg.has_unquoted_glob);
        }
        if std::mem::take(&mut self.expect_pattern) {
            self.saw_e_or_f = true;
            return arg.has_unquoted_glob.then_some(true);
        }
        if std::mem::take(&mut self.skip_next) {
            return None;
        }
        self.step_flag(arg, &line[arg.start..arg.end])
    }

    fn step_flag(&mut self, arg: &Word, text: &str) -> Option<bool> {
        match classify_flag(text) {
            FlagKind::EndOpts => {
                self.after_dd = true;
                None
            }
            FlagKind::PatternNext => {
                self.expect_pattern = true;
                None
            }
            FlagKind::PatternInline => {
                self.saw_e_or_f = true;
                arg.has_unquoted_glob.then_some(true)
            }
            FlagKind::FileNext => {
                self.saw_e_or_f = true;
                self.skip_next = true;
                None
            }
            FlagKind::FileInline => {
                self.saw_e_or_f = true;
                None
            }
            FlagKind::ValueNext => {
                self.skip_next = true;
                None
            }
            FlagKind::Bool => None,
            FlagKind::Positional => Some(!self.saw_e_or_f && arg.has_unquoted_glob),
        }
    }
}

fn check_grep_args(line: &str, args: &[Word], grep_start: usize) -> Option<(usize, usize)> {
    let mut state = GrepScan::default();
    for arg in args.iter().take_while(|a| !a.is_sep) {
        if let Some(flagged) = state.step(line, arg) {
            return flagged.then_some((grep_start, arg.end));
        }
    }
    None
}

fn find_unquoted_grep_pattern(line: &str) -> Option<(usize, usize)> {
    let words = tokenize_line(line);
    let mut at_cmd_pos = true;
    for (idx, word) in words.iter().enumerate() {
        let was_cmd = at_cmd_pos;
        at_cmd_pos = word.is_sep;
        let is_grep = was_cmd && !word.is_sep && &line[word.start..word.end] == "grep";
        if let Some(span) = is_grep
            .then(|| check_grep_args(line, &words[idx + 1..], word.start))
            .flatten()
        {
            return Some(span);
        }
    }
    None
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (idx, line) in source.lines().enumerate() {
        if let Some((start, end)) = find_unquoted_grep_pattern(line) {
            let line_num = idx + 1;
            result.add(Diagnostic::new(
                "SC2062",
                Severity::Warning,
                "Quote the grep pattern so the shell won't interpret it".to_string(),
                Span::new(line_num, start + 1, line_num, end + 1),
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2062_unquoted_glob() {
        let code = r#"grep *.txt file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2062_bracket_expression() {
        let code = r#"grep [0-9]+ data"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2062_question_mark() {
        let code = r#"grep file?.txt data"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2062_quoted_single_ok() {
        let code = r#"grep '*.txt' file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2062_quoted_double_ok() {
        let code = r#"grep "*.txt" file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2062_no_special_chars_ok() {
        let code = r#"grep pattern file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2062_comment_ok() {
        let code = r#"# grep *.txt file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2062_with_flags() {
        let code = r#"grep -r *.log ."#;
        let result = check(code);
        // Regex now handles optional flags before pattern
        assert_eq!(result.diagnostics.len(), 1); // Has glob, should warn
    }

    #[test]
    fn test_sc2062_pipe() {
        let code = r#"cat file | grep [ERROR]"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2062_variable_ok() {
        let code = r#"grep "$pattern" file"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    // ===== Issue #125: SSH remote command strings =====
    // Patterns inside SSH command strings are evaluated remotely, not locally

    #[test]
    fn test_issue_125_ssh_remote_grep_not_flagged() {
        // SSH command - grep is inside the quoted remote command string
        let code = r#"ssh user@host "grep -E '^(Mem|Swap)' /proc/meminfo""#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "SC2062 must NOT flag grep inside SSH remote command string (Issue #125)"
        );
    }

    #[test]
    fn test_issue_125_ssh_with_pipe_not_flagged() {
        // SSH command with pipe - still inside the quoted remote command
        let code = r#"ssh user@host "df -h | grep -E '^/dev/(nvme|mmcblk)'""#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "SC2062 must NOT flag grep with pipe inside SSH remote command (Issue #125)"
        );
    }

    #[test]
    fn test_issue_125_ssh_simple_pattern() {
        // Simple SSH grep command
        let code = r#"ssh server "grep [0-9]+ file""#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "SC2062 must NOT flag grep pattern inside SSH command"
        );
    }

    #[test]
    fn test_issue_125_local_grep_still_flagged() {
        // Local unquoted grep (not inside SSH) should still be flagged
        let code = r#"grep -E ^[0-9]+ file"#;
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            1,
            "Local grep with unquoted glob-like patterns SHOULD still be flagged"
        );
    }

    #[test]
    fn test_issue_1512_double_quoted_escaped_brackets_ok() {
        let code = "#!/bin/sh\nset -eu\ngrep -E \"Validating|\\[x\\]|saved at\" log.txt\n";
        let result = check(code);
        assert_eq!(
            result.diagnostics.len(),
            0,
            "Double-quoted grep pattern with escaped brackets must not trigger SC2062"
        );
    }

    #[test]
    fn test_issue_1512_quoted_patterns_with_flags_ok() {
        for code in [
            r#"grep -E '^[0-9]+' file"#,
            r#"grep -E "[x]*?" file"#,
            r#"grep -E '\[x\]|foo*bar?' file"#,
            r#"grep -i "foo\"[x]bar*" file"#,
            r#"grep -e "foo*" -e '[a-z]?' file"#,
            r#"grep "pattern" *.log"#,
            r#"grep -f patterns.txt *.log"#,
        ] {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "Quoted pattern should not trigger SC2062: {code}"
            );
        }
    }

    #[test]
    fn test_issue_1512_unquoted_patterns_still_flagged() {
        for code in [
            r#"grep [a-z] file"#,
            r#"grep -E foo* file"#,
            r#"grep -E foo[x]bar file"#,
            r#"grep -e "ok*" -e bad* file"#,
            r#"grep -- [a-z]* file"#,
            r#"grep -E "a"[x] file"#,
            r#"x=$(grep -i foo* 'a file')"#,
        ] {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                1,
                "Unquoted pattern should trigger SC2062: {code}"
            );
        }
    }
}
