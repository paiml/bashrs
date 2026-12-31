// SC2136: Unexpected 'do' in 'if' statement
// 'do' belongs to loops (for, while, until, select); 'if'/'elif' use 'then'.

use crate::linter::{Diagnostic, LintResult, Severity, Span};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    If,
    Elif,
    Loop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CasePhase {
    ExpectIn,
    InPattern,
    InBody,
}

fn is_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

fn is_cmd_sep(b: u8) -> bool {
    matches!(b, b';' | b'&' | b'|' | b'(')
}

fn is_word_delim(b: u8) -> bool {
    is_whitespace(b) || is_cmd_sep(b) || b == b')'
}

fn is_redir_pair(bytes: &[u8], i: usize) -> bool {
    matches!(bytes.get(i..i + 2), Some(b">|" | b">&" | b"<&" | b"&>"))
}

fn skip_single_quoted(bytes: &[u8], start: usize) -> usize {
    bytes[start + 1..]
        .iter()
        .position(|&b| b == b'\'')
        .map_or(bytes.len(), |offset| start + 2 + offset)
}

fn skip_ansi_c_quoted(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_double_quoted(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'"' => return i + 1,
            b'$' if bytes.get(i + 1) == Some(&b'(') => i = skip_cmd_subst(bytes, i + 2),
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_cmd_subst(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\'' => i = skip_single_quoted(bytes, i),
            b'"' => i = skip_double_quoted(bytes, i),
            b'$' if bytes.get(i + 1) == Some(&b'\'') => i = skip_ansi_c_quoted(bytes, i),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    i
}

fn skip_double_paren(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut depth = 1usize;
    while i < bytes.len() {
        if bytes.get(i..i + 2) == Some(b"))") && depth == 1 {
            return i + 2;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn skip_double_bracket(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if bytes.get(i..i + 2) == Some(b"]]") && is_close_bracket_boundary(bytes, i) {
            return i + 2;
        }
        i = advance_word_byte(bytes, i);
    }
    bytes.len()
}

fn is_close_bracket_boundary(bytes: &[u8], i: usize) -> bool {
    let prev_ok = i == 0 || is_word_delim(bytes[i - 1]);
    let next_ok = bytes.get(i + 2).is_none_or(|&b| is_word_delim(b));
    prev_ok && next_ok
}

fn next_word_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        if is_redir_pair(bytes, i) {
            i += 2;
            continue;
        }
        if is_word_delim(bytes[i]) {
            break;
        }
        i = advance_word_byte(bytes, i);
    }
    i
}

fn advance_word_byte(bytes: &[u8], i: usize) -> usize {
    match bytes[i] {
        b'\'' => skip_single_quoted(bytes, i),
        b'"' => skip_double_quoted(bytes, i),
        b'\\' => (i + 2).min(bytes.len()),
        b'$' => advance_dollar(bytes, i),
        _ => i + 1,
    }
}

fn advance_dollar(bytes: &[u8], i: usize) -> usize {
    if bytes.get(i..i + 3) == Some(b"$((") {
        return skip_double_paren(bytes, i + 3);
    }
    match bytes.get(i + 1) {
        Some(b'\'') => skip_ansi_c_quoted(bytes, i),
        Some(b'(') => skip_cmd_subst(bytes, i + 2),
        _ => i + 1,
    }
}

fn emit_wrong_do(
    clause: Clause,
    start: usize,
    end: usize,
    line_num: usize,
    result: &mut LintResult,
) {
    let message = match clause {
        Clause::If => "'if' statements use 'then', not 'do'. Change 'do' to 'then'",
        Clause::Elif => "'elif' uses 'then', not 'do'. Change 'do' to 'then'",
        Clause::Loop => return,
    };
    result.add(Diagnostic::new(
        "SC2136",
        Severity::Error,
        message.to_string(),
        Span::new(line_num, start + 1, line_num, end + 1),
    ));
}

struct LineScanner<'a> {
    line: &'a str,
    line_num: usize,
    stack: Vec<(Clause, usize)>,
    case_stack: Vec<CasePhase>,
    cmd_pos: bool,
}

impl<'a> LineScanner<'a> {
    fn handle_keyword(&mut self, start: usize, end: usize, result: &mut LintResult) -> usize {
        let word = &self.line[start..end];
        match word {
            "if" => self.stack.push((Clause::If, start)),
            "elif" => self.stack.push((Clause::Elif, start)),
            "while" | "until" => self.stack.push((Clause::Loop, start)),
            "for" | "select" => {
                self.stack.push((Clause::Loop, start));
                self.cmd_pos = false;
            }
            "case" => {
                self.case_stack.push(CasePhase::ExpectIn);
                self.cmd_pos = false;
            }
            "esac" => {
                self.case_stack.pop();
                self.cmd_pos = false;
            }
            "[[" => {
                self.cmd_pos = false;
                return skip_double_bracket(self.line.as_bytes(), end);
            }
            "then" => self.pop_if_clause(),
            "do" => self.handle_do(end, result),
            "{" | "else" | "!" | "time" | "coproc" => {}
            _ => self.cmd_pos = false,
        }
        end
    }

    fn pop_if_clause(&mut self) {
        if matches!(self.stack.last(), Some((Clause::If | Clause::Elif, _))) {
            self.stack.pop();
        }
    }

    fn handle_do(&mut self, end: usize, result: &mut LintResult) {
        if let Some((clause, clause_start)) = self.stack.pop() {
            emit_wrong_do(clause, clause_start, end, self.line_num, result);
        }
    }

    fn step_case_pattern(&mut self, i: usize) -> Option<usize> {
        let bytes = self.line.as_bytes();
        match bytes[i] {
            b if is_whitespace(b) => Some(i + 1),
            b'#' => None,
            b')' => {
                if let Some(top) = self.case_stack.last_mut() {
                    *top = CasePhase::InBody;
                }
                self.cmd_pos = true;
                Some(i + 1)
            }
            b if is_cmd_sep(b) => Some(i + 1),
            _ => {
                let end = next_word_end(bytes, i);
                if &self.line[i..end] == "esac" {
                    self.case_stack.pop();
                    self.cmd_pos = false;
                }
                Some(end)
            }
        }
    }

    fn step_case_terminator(&mut self, i: usize) -> Option<usize> {
        let bytes = self.line.as_bytes();
        let in_body = self.case_stack.last() == Some(&CasePhase::InBody);
        if !in_body || bytes[i] != b';' {
            return None;
        }
        let adv = match bytes.get(i..i + 3) {
            Some(b";;&") => 3,
            _ if matches!(bytes.get(i..i + 2), Some(b";;" | b";&")) => 2,
            _ => return None,
        };
        if let Some(top) = self.case_stack.last_mut() {
            *top = CasePhase::InPattern;
        }
        self.cmd_pos = false;
        Some(i + adv)
    }

    fn step(&mut self, i: usize, result: &mut LintResult) -> Option<usize> {
        if self.case_stack.last() == Some(&CasePhase::InPattern) {
            return self.step_case_pattern(i);
        }
        if let Some(next) = self.step_case_terminator(i) {
            return Some(next);
        }
        self.step_command(i, result)
    }

    fn step_command(&mut self, i: usize, result: &mut LintResult) -> Option<usize> {
        let bytes = self.line.as_bytes();
        if self.cmd_pos && bytes.get(i..i + 2) == Some(b"((") {
            self.cmd_pos = false;
            return Some(skip_double_paren(bytes, i + 2));
        }
        if is_redir_pair(bytes, i) {
            self.cmd_pos = false;
            return Some(i + 2);
        }
        match bytes[i] {
            b if is_whitespace(b) => Some(i + 1),
            b'#' => None,
            b if is_cmd_sep(b) => {
                self.cmd_pos = true;
                Some(i + 1)
            }
            b')' => {
                self.cmd_pos = false;
                Some(i + 1)
            }
            _ => Some(self.step_word(i, result)),
        }
    }

    fn step_word(&mut self, i: usize, result: &mut LintResult) -> usize {
        let end = next_word_end(self.line.as_bytes(), i);
        if self.case_stack.last() == Some(&CasePhase::ExpectIn) && &self.line[i..end] == "in" {
            if let Some(top) = self.case_stack.last_mut() {
                *top = CasePhase::InPattern;
            }
            self.cmd_pos = false;
            return end;
        }
        if self.cmd_pos {
            return self.handle_keyword(i, end, result);
        }
        end
    }
}

fn check_line(line: &str, line_num: usize, result: &mut LintResult) {
    let mut scanner = LineScanner {
        line,
        line_num,
        stack: Vec::new(),
        case_stack: Vec::new(),
        cmd_pos: true,
    };
    let mut i = 0;
    while i < line.len() {
        let Some(next) = scanner.step(i, result) else {
            break;
        };
        i = next;
    }
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    for (idx, line) in source.lines().enumerate() {
        check_line(line, idx + 1, &mut result);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_clean(cases: &[&str]) {
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                0,
                "unexpected SC2136 diagnostic for `{code}`"
            );
        }
    }

    fn assert_flagged(cases: &[&str]) {
        for code in cases {
            let result = check(code);
            assert_eq!(
                result.diagnostics.len(),
                1,
                "expected 1 SC2136 diagnostic for `{code}`"
            );
            assert_eq!(result.diagnostics[0].code, "SC2136");
            assert!(result.diagnostics[0].message.contains("'then'"));
        }
    }

    #[test]
    fn test_sc2136_basic_if_elif_and_loops() {
        assert_flagged(&[
            "if [ -f file ]; do echo \"exists\"; done",
            "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; do\n    echo \"2\"\nfi",
            "if [ -f outer ]; then\n    if [ -f inner ]; do\n        echo \"nested\"\n    fi\nfi",
        ]);
        assert_clean(&[
            "if [ -f file ]; then echo \"exists\"; fi",
            "while [ -f file ]; do echo \"exists\"; done",
            "for i in 1 2 3; do echo $i; done",
            "if [ -f file1 ]; then\n    echo \"1\"\nelif [ -f file2 ]; then\n    echo \"2\"\nfi",
            "# if [ -f file ]; do echo \"test\"",
            "case $var in\n    pattern) do_something ;;\nesac",
        ]);
        let multi = "if [ -f file1 ]; do echo \"1\"; fi\nif [ -f file2 ]; do echo \"2\"; fi\n";
        assert_eq!(check(multi).diagnostics.len(), 2);
    }

    #[test]
    fn test_sc2136_issue_1515_loops_after_if_and_elif_then() {
        assert_clean(&[
            "#!/bin/bash\nn=1\nif [ \"${n}\" -gt 0 ]; then for l in a b; do echo \"${l}\"; done; fi\n",
            "if [ \"$n\" -gt 0 ]; then while read -r l; do echo \"$l\"; done; fi",
            "if true; then until false; do break; done; fi",
            "if true; then select opt in a b; do echo \"$opt\"; break; done; fi",
            "if false; then echo no; elif [ \"$n\" -gt 0 ]; then for l in a b; do echo \"$l\"; done; fi",
        ]);
        assert_flagged(&[
            "if [ \"$x\" = 1 ]; do echo hi; fi",
            "if true; do echo hi; done",
            "if [ \"$x\" -gt 0 ]; do for i in a b; do echo \"$i\"; done; fi",
        ]);
    }

    #[test]
    fn test_sc2136_defect_a_braces_are_reserved_words() {
        assert_clean(&[
            "if [[ ${do} == 1 ]]; then echo ok; fi",
            "echo ${if} ${do}",
            "if grep -q {do} file; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if [ ${#arr[@]} -gt 0 ]; do echo bad; fi",
            "{ if true; do echo bad; fi; }",
        ]);
    }

    #[test]
    fn test_sc2136_defect_b_case_patterns() {
        assert_clean(&[
            "case \"$x\" in if) echo 2;; do) echo 3;; esac",
            "case \"$x\" in (if) echo 2;; (do) echo 3;; esac",
            "if case \"$x\" in a|do) true;; esac; then echo ok; fi",
        ]);
        assert_flagged(&["case \"$x\" in a) if true; do echo bad; fi;; esac"]);
    }

    #[test]
    fn test_sc2136_defect_c_double_bracket_and_arithmetic() {
        assert_clean(&[
            "if [[ $x =~ (do|done) ]]; then echo ok; fi",
            "if [[ $x == @(a|do) ]]; then echo ok; fi",
            "if [[ $x == a || do == $x ]]; then echo ok; fi",
            "if (( do > 0 )); then echo ok; fi",
            "if [ $(( do + 1 )) -gt 0 ]; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if (( x > 0 )); do echo bad; fi",
            "if [[ $x == 1 ]]; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_defect_d_redirection_operators() {
        assert_clean(&[
            "if cmd >| do; then echo ok; fi",
            "if cmd >&do; then echo ok; fi",
            "if cmd <&do; then echo ok; fi",
            "if cmd &>do; then echo ok; fi",
        ]);
        assert_flagged(&["if cmd >| out; do echo bad; fi"]);
    }

    #[test]
    fn test_sc2136_defect_e_nested_cmd_subst_and_ansi_c_quotes() {
        assert_clean(&[
            "if [ \"$(echo \"a; do something\")\" = x ]; then echo ok; fi",
            "if [ \"$x\" = $'it\\'s; do ' ]; then echo ok; fi",
            "if echo \"a; do\"; then echo ok; fi",
            "if grep -q do file; then echo ok; fi",
        ]);
        assert_flagged(&[
            "if [ \"$(echo \"a # b\")\" = x ]; do echo bad; fi",
            "if [ \"$x\" = $'it\\'s' ]; do echo bad; fi",
        ]);
    }

    #[test]
    fn test_sc2136_defect_f_time_and_coproc_prefixes() {
        assert_clean(&[
            "if time for x in a b; do echo \"$x\"; done; then echo ok; fi",
            "if coproc for x in a b; do echo \"$x\"; done; then echo ok; fi",
        ]);
        assert_flagged(&[
            "time if true; do echo bad; fi",
            "coproc if true; do echo bad; fi",
        ]);
    }
}
