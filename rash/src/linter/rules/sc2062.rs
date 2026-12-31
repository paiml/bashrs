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

#[derive(PartialEq, Eq)]
enum RedirKind {
    None,
    Attached,
    Bare,
}

fn is_sep_byte(b: u8) -> bool {
    matches!(b, b'|' | b';' | b'&' | b'(' | b')' | b'`')
}

fn sep_len(bytes: &[u8], i: usize) -> usize {
    if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'(') {
        2
    } else if bytes[i] == b'&' && bytes.get(i + 1) == Some(&b'>') {
        0
    } else if is_sep_byte(bytes[i]) {
        1
    } else {
        0
    }
}

fn is_word_break(bytes: &[u8], i: usize) -> bool {
    matches!(bytes[i], b' ' | b'\t') || sep_len(bytes, i) > 0
}

fn scan_quoted(bytes: &[u8], mut i: usize, quote: u8, escape: bool) -> usize {
    i += 1;
    while i < bytes.len() {
        let b = bytes[i];
        if escape && b == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if b == quote {
            return i + 1;
        } else {
            i += 1;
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
            b'$' if bytes.get(i + 1) == Some(&b'\'') => i = scan_quoted(bytes, i + 1, b'\'', true),
            b'\'' => i = scan_quoted(bytes, i, b'\'', false),
            b'"' => i = scan_quoted(bytes, i, b'"', true),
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

fn redir_op_len(rest: &str) -> usize {
    if rest.starts_with("<<<") {
        3
    } else if matches!(rest.get(..2), Some(">>" | ">&" | "<&" | "<>" | ">|")) {
        2
    } else if matches!(rest.as_bytes().first(), Some(b'>' | b'<')) {
        1
    } else {
        0
    }
}

fn classify_redir(text: &str) -> RedirKind {
    let rest = text
        .strip_prefix('&')
        .unwrap_or_else(|| text.trim_start_matches(|c: char| c.is_ascii_digit()));
    let op_len = redir_op_len(rest);
    if op_len == 0 {
        RedirKind::None
    } else if rest.len() == op_len {
        RedirKind::Bare
    } else {
        RedirKind::Attached
    }
}

fn is_env_assignment(text: &str) -> bool {
    let Some((name, _)) = text.split_once('=') else {
        return false;
    };
    let mut bytes = name.bytes();
    let first_ok = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
    first_ok && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_cmd_prefix(text: &str) -> bool {
    matches!(
        text,
        "if" | "then"
            | "elif"
            | "else"
            | "while"
            | "until"
            | "do"
            | "!"
            | "{"
            | "command"
            | "sudo"
            | "time"
            | "env"
            | "nohup"
            | "exec"
    ) || is_env_assignment(text)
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
        let text = &line[arg.start..arg.end];
        if std::mem::take(&mut self.expect_pattern) {
            self.saw_e_or_f = true;
            return arg.has_unquoted_glob.then_some(true);
        }
        if std::mem::take(&mut self.skip_next) {
            return None;
        }
        if self.skip_redir(text) {
            return None;
        }
        if self.after_dd {
            return Some(!self.saw_e_or_f && arg.has_unquoted_glob);
        }
        self.step_arg(arg, text)
    }

    fn skip_redir(&mut self, text: &str) -> bool {
        match classify_redir(text) {
            RedirKind::None => false,
            RedirKind::Attached => true,
            RedirKind::Bare => {
                self.skip_next = true;
                true
            }
        }
    }

    fn step_arg(&mut self, arg: &Word, text: &str) -> Option<bool> {
        if text.starts_with("--") {
            self.step_long_flag(arg, text)
        } else if text.starts_with('-') && text.len() > 1 {
            self.step_short_flags(arg, &text.as_bytes()[1..])
        } else {
            Some(!self.saw_e_or_f && arg.has_unquoted_glob)
        }
    }

    fn step_long_flag(&mut self, arg: &Word, text: &str) -> Option<bool> {
        match text {
            "--" => self.after_dd = true,
            "--regexp" => self.expect_pattern = true,
            "--file" => {
                self.saw_e_or_f = true;
                self.skip_next = true;
            }
            "--max-count" | "--label" | "--include" | "--exclude" | "--exclude-dir"
            | "--directories" | "--devices" | "--binary-files" | "--exclude-from" => {
                self.skip_next = true;
            }
            _ => return self.step_long_inline(arg, text),
        }
        None
    }

    fn step_long_inline(&mut self, arg: &Word, text: &str) -> Option<bool> {
        if text.starts_with("--regexp=") {
            self.saw_e_or_f = true;
            return arg.has_unquoted_glob.then_some(true);
        }
        if text.starts_with("--file=") {
            self.saw_e_or_f = true;
        }
        None
    }

    fn step_short_flags(&mut self, arg: &Word, flags: &[u8]) -> Option<bool> {
        for (idx, &b) in flags.iter().enumerate() {
            let at_end = idx + 1 == flags.len();
            if let Some(done) = self.step_short_char(arg, b, at_end) {
                return done;
            }
        }
        None
    }

    fn step_short_char(&mut self, arg: &Word, b: u8, at_end: bool) -> Option<Option<bool>> {
        match b {
            b'e' => {
                self.saw_e_or_f = true;
                self.expect_pattern = at_end;
                let res = (!at_end && arg.has_unquoted_glob).then_some(true);
                Some(res)
            }
            b'f' => {
                self.saw_e_or_f = true;
                self.skip_next = at_end;
                Some(None)
            }
            b'm' | b'A' | b'B' | b'C' | b'd' | b'D' => {
                self.skip_next = at_end;
                Some(None)
            }
            _ => None,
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

fn subst_opener(bytes: &[u8], i: usize) -> Option<(usize, u8)> {
    if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'(') {
        Some((i + 2, b')'))
    } else if bytes[i] == b'`' {
        Some((i + 1, b'`'))
    } else {
        None
    }
}

fn find_subst_end(bytes: &[u8], start: usize, close: u8) -> usize {
    let mut i = start;
    let mut depth = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i = (i + 2).min(bytes.len());
            continue;
        }
        depth = depth
            .saturating_add(usize::from(close == b')' && b == b'('))
            .saturating_sub(usize::from(b == close));
        if depth == 0 {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_double_quoted_subst(line: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = start + 1;
    let limit = end.saturating_sub(1);
    while i < limit {
        if bytes[i] == b'\\' {
            i = (i + 2).min(limit);
            continue;
        }
        let Some((inner_start, close)) = subst_opener(bytes, i) else {
            i += 1;
            continue;
        };
        let inner_end = find_subst_end(bytes, inner_start, close).min(limit);
        if let Some((s, e)) = find_unquoted_grep_pattern(&line[inner_start..inner_end]) {
            return Some((inner_start + s, inner_start + e));
        }
        i = (inner_end + 1).min(limit);
    }
    None
}

fn find_subst_in_word(line: &str, word: &Word) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut i = word.start;
    while i < word.end {
        match bytes[i] {
            b'\\' => i = (i + 2).min(word.end),
            b'$' if bytes.get(i + 1) == Some(&b'\'') => i = scan_quoted(bytes, i + 1, b'\'', true),
            b'\'' => i = scan_quoted(bytes, i, b'\'', false),
            b'"' => {
                let qend = scan_quoted(bytes, i, b'"', true);
                if let Some(span) = scan_double_quoted_subst(line, i, qend) {
                    return Some(span);
                }
                i = qend;
            }
            _ => i += 1,
        }
    }
    None
}

fn find_in_quoted_subst(line: &str, words: &[Word]) -> Option<(usize, usize)> {
    words
        .iter()
        .filter(|w| !w.is_sep)
        .find_map(|w| find_subst_in_word(line, w))
}

struct CmdScan {
    at_cmd: bool,
    skip_redir: bool,
}

impl CmdScan {
    fn step(&mut self, line: &str, words: &[Word], idx: usize) -> Option<(usize, usize)> {
        let word = &words[idx];
        if word.is_sep {
            self.at_cmd = true;
            self.skip_redir = false;
            return None;
        }
        if std::mem::take(&mut self.skip_redir) || !self.at_cmd {
            return None;
        }
        self.step_cmd(line, words, idx)
    }

    fn step_cmd(&mut self, line: &str, words: &[Word], idx: usize) -> Option<(usize, usize)> {
        let word = &words[idx];
        let text = &line[word.start..word.end];
        if text == "grep" {
            self.at_cmd = false;
            return check_grep_args(line, &words[idx + 1..], word.start);
        }
        match classify_redir(text) {
            RedirKind::Attached => return None,
            RedirKind::Bare => {
                self.skip_redir = true;
                return None;
            }
            RedirKind::None => {}
        }
        self.at_cmd = is_cmd_prefix(text);
        None
    }
}

fn find_unquoted_grep_pattern(line: &str) -> Option<(usize, usize)> {
    let words = tokenize_line(line);
    let mut scan = CmdScan {
        at_cmd: true,
        skip_redir: false,
    };
    for idx in 0..words.len() {
        if let Some(span) = scan.step(line, &words, idx) {
            return Some(span);
        }
    }
    find_in_quoted_subst(line, &words)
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
#[path = "sc2062_tests.rs"]
mod tests;
