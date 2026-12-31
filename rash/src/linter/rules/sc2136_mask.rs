//! Quote, heredoc, comment, and parameter-expansion stepping for the unified SC2136 scanner.

use super::{Frame, ParenScanner};
use crate::linter::rules::sc2136::{skip_comment, word_at};

pub(super) fn skip_ws_and_cont(bytes: &[u8], mut pos: usize) -> usize {
    loop {
        while matches!(bytes.get(pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            pos += 1;
        }
        if bytes.get(pos..pos + 2) == Some(b"\\\n") {
            pos += 2;
        } else if bytes.get(pos..pos + 3) == Some(b"\\\r\n") {
            pos += 3;
        } else {
            return pos;
        }
    }
}

pub(super) fn is_arith_continuation(bytes: &[u8], pos: usize) -> bool {
    matches!(
        bytes.get(pos),
        Some(
            b'=' | b'+'
                | b'-'
                | b'*'
                | b'/'
                | b'%'
                | b'<'
                | b'>'
                | b'&'
                | b'|'
                | b'^'
                | b'?'
                | b':'
                | b','
                | b')'
                | b';'
        )
    ) || bytes.get(pos..pos + 2) == Some(b"!=")
}

impl<'a> ParenScanner<'a> {
    fn note_open_quote(&mut self, pos: usize) {
        if self.first_open_quote.is_none() {
            self.first_open_quote = Some(pos);
        }
    }
    pub(super) fn skip_heredoc_line(&mut self, mut i: usize) -> usize {
        while i < self.bytes.len() && self.bytes[i] != b'\n' {
            i += 1;
        }
        if i < self.bytes.len() {
            self.line_num += 1;
            i + 1
        } else {
            i
        }
    }

    pub(super) fn step_comment(&mut self, i: usize) -> usize {
        let end = skip_comment(self.bytes, i, self.backtick_depth > 0);
        self.line_num += self.bytes[i..end].iter().filter(|&&b| b == b'\n').count();
        end
    }

    pub(super) fn step_quoted_escape(&mut self, i: usize) -> usize {
        if self.bytes.get(i + 1) == Some(&b'\n') {
            self.line_num += 1;
            return i + 2;
        }
        if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
            self.line_num += 1;
            return i + 3;
        }
        (i + 2).min(self.bytes.len())
    }

    fn skip_line_conts_counted(&mut self, mut j: usize) -> usize {
        loop {
            if self.bytes.get(j..j + 2) == Some(b"\\\n") {
                self.line_num += 1;
                j += 2;
            } else if self.bytes.get(j..j + 3) == Some(b"\\\r\n") {
                self.line_num += 1;
                j += 3;
            } else {
                return j;
            }
        }
    }

    fn step_ansi_backtick_bs(&mut self, i: usize) -> usize {
        if self.bytes.get(i..i + 2) != Some(b"\\\\") {
            return self.step_quoted_escape(i);
        }
        let j = self.skip_line_conts_counted(i + 2);
        if self.bytes.get(j..j + 2) == Some(b"\\\\") {
            return j + 2;
        }
        if self.bytes.get(j) == Some(&b'`') {
            return j;
        }
        if self.bytes.get(j) == Some(&b'\n') {
            self.line_num += 1;
            return j + 1;
        }
        if self.bytes.get(j..j + 2) == Some(b"\r\n") {
            self.line_num += 1;
            return j + 2;
        }
        (j + 1).min(self.bytes.len())
    }

    pub(super) fn skip_single_quote(&mut self, start: usize, ansi: bool) -> usize {
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if ansi && self.in_double_backtick() => i = self.step_ansi_backtick_bs(i),
                b'\\' if ansi => i = self.step_quoted_escape(i),
                b'`' if self.in_double_backtick() => {
                    self.mark_word_token();
                    return i;
                }
                b'\'' => {
                    self.mark_word_token();
                    return i + 1;
                }
                b'\n' => {
                    self.line_num += 1;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        self.note_open_quote(start);
        self.mark_word_token();
        i
    }

    pub(super) fn open_quote(&mut self, i: usize, quote: u8) -> usize {
        if i >= self.quote_limit {
            self.mark_word_token();
            return i + 1;
        }
        if quote == b'\'' {
            return self.skip_single_quote(i, false);
        }
        self.mark_word_token();
        self.note_open_quote(i);
        self.push_frame(Frame::DoubleQuote);
        i + 1
    }

    pub(super) fn step_double_quote(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => {
                if self.in_double_backtick() {
                    if let Some((next, _)) = self.step_backtick_bs(i, true) {
                        return next;
                    }
                }
                self.step_quoted_escape(i)
            }
            b'"' => {
                self.pop_frame(i);
                self.mark_word_token();
                i + 1
            }
            b'$' if self.bytes.get(i + 1) == Some(&b'(') => {
                self.push_frame(Frame::CmdSubst(i));
                self.cmd_pos = true;
                self.at_word_start = true;
                self.clear_word_prefixes();
                i + 2
            }
            b'$' if self.bytes.get(i + 1) == Some(&b'{') => {
                self.push_frame(Frame::Brace { in_double: true });
                self.clear_word_prefixes();
                i + 2
            }
            b'`' => {
                if self.in_double_backtick() {
                    self.pop_frame(i);
                    i
                } else {
                    self.open_backtick(i, true);
                    i + 1
                }
            }
            b'\n' => {
                self.line_num += 1;
                i + 1
            }
            _ => i + 1,
        }
    }

    fn step_backtick_double_bs(&mut self, i: usize) -> (usize, bool) {
        let j = self.skip_line_conts_counted(i + 2);
        match self.bytes.get(j..j + 2) {
            Some(b"\\\\" | b"\\\"" | b"\\$" | b"\\`") => return (j + 2, false),
            Some(b"\r\n") => {
                self.line_num += 1;
                return (j + 2, true);
            }
            _ => {}
        }
        match self.bytes.get(j) {
            Some(&b'`') => (j, false),
            Some(&b'\n') => {
                self.line_num += 1;
                (j + 1, true)
            }
            Some(_) => (j + 1, false),
            None => (j, false),
        }
    }

    pub(super) fn step_backtick_bs(
        &mut self,
        i: usize,
        close_on_quote: bool,
    ) -> Option<(usize, bool)> {
        if self.bytes.get(i..i + 2) == Some(b"\\\\") {
            return Some(self.step_backtick_double_bs(i));
        }
        if self.bytes.get(i..i + 2) != Some(b"\\\"") {
            return None;
        }
        if close_on_quote {
            self.pop_frame(i);
            self.mark_word_token();
            return Some((i + 2, false));
        }
        if i < self.quote_limit {
            self.mark_word_token();
            self.note_open_quote(i);
            self.push_frame(Frame::DoubleQuote);
            return Some((i + 2, false));
        }
        None
    }

    pub(super) fn step_brace(&mut self, i: usize, in_double: bool) -> usize {
        match self.bytes[i] {
            b'\\' => {
                if self.in_double_backtick() {
                    if let Some((next, _)) = self.step_backtick_bs(i, false) {
                        return next;
                    }
                }
                self.step_quoted_escape(i)
            }
            b'\n' => {
                self.line_num += 1;
                i + 1
            }
            b'}' => {
                self.pop_frame(i);
                self.mark_word_token();
                i + 1
            }
            b'"' if i < self.quote_limit => {
                self.note_open_quote(i);
                self.push_frame(Frame::DoubleQuote);
                i + 1
            }
            b'\'' if !in_double && i < self.quote_limit => self.skip_single_quote(i, false),
            b'$' => self.step_brace_dollar(i, in_double),
            b'`' => {
                self.toggle_backtick(i, in_double);
                i + 1
            }
            _ => i + 1,
        }
    }

    fn step_brace_dollar(&mut self, i: usize, in_double: bool) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if !in_double && i + 1 < self.quote_limit => {
                self.skip_single_quote(i + 1, true)
            }
            Some(b'{') => {
                self.push_frame(Frame::Brace { in_double });
                self.clear_word_prefixes();
                i + 2
            }
            Some(b'(') => self.step_dollar(i),
            _ => i + 1,
        }
    }

    pub(super) fn open_backtick(&mut self, i: usize, in_double: bool) {
        self.push_frame(Frame::Backtick {
            start: i,
            in_double,
        });
        self.cmd_pos = true;
        self.at_word_start = true;
        self.clear_word_prefixes();
    }

    pub(super) fn toggle_backtick(&mut self, i: usize, in_double: bool) {
        if let Some(Frame::Backtick { start, .. }) = self.top_frame() {
            self.pop_frame(i);
            self.regions.push((start, i + 1, false));
            self.mark_word_token();
        } else {
            self.open_backtick(i, in_double);
        }
    }

    pub(super) fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if i + 1 < self.quote_limit => self.skip_single_quote(i + 1, true),
            Some(b'{') => {
                self.push_frame(Frame::Brace { in_double: false });
                self.clear_word_prefixes();
                i + 2
            }
            Some(b'(') => {
                self.push_frame(Frame::CmdSubst(i));
                self.cmd_pos = true;
                self.at_word_start = true;
                self.clear_word_prefixes();
                i + 2
            }
            _ => {
                self.mark_word_token();
                i + 1
            }
        }
    }

    pub(super) fn step_backslash(&mut self, i: usize) -> usize {
        if self.bytes.get(i + 1) == Some(&b'\n') {
            self.line_num += 1;
            return i + 2;
        }
        if self.bytes.get(i + 1..i + 3) == Some(b"\r\n") {
            self.line_num += 1;
            return i + 3;
        }
        if self.in_double_backtick() {
            if let Some((next, is_line_cont)) = self.step_backtick_bs(i, false) {
                if !is_line_cont {
                    self.mark_word_token();
                }
                return next;
            }
        }
        self.mark_word_token();
        (i + 2).min(self.bytes.len())
    }

    pub(super) fn is_case_keyword_ahead(&self, end: usize) -> bool {
        let arg = skip_ws_and_cont(self.bytes, end);
        arg > end && !is_arith_continuation(self.bytes, arg)
    }

    fn starts_with_compound_keyword(&self, pos: usize) -> bool {
        let pos = skip_ws_and_cont(self.bytes, pos);
        let Some((word, end)) = word_at(self.bytes, pos) else {
            return false;
        };
        if word == b"[[" {
            return skip_ws_and_cont(self.bytes, end) > end;
        }
        matches!(
            word,
            b"case" | b"if" | b"for" | b"while" | b"until" | b"select"
        ) && self.is_case_keyword_ahead(end)
    }

    pub(super) fn step_redir(&mut self, i: usize) -> usize {
        if self.bytes.get(i + 1) == Some(&b'(') && (!self.in_arith() || self.at_word_start) {
            let opened_in_arith = self.in_arith();
            self.mark_word_token();
            self.push_frame(Frame::ProcSubst {
                start: i,
                in_arith: opened_in_arith,
            });
            self.cmd_pos = true;
            self.at_word_start = true;
            return i + 2;
        }
        self.cmd_pos = false;
        self.at_word_start = true;
        self.clear_word_prefixes();
        let adv = if self.bytes.get(i..i + 3) == Some(b"<<<") {
            3
        } else if matches!(
            self.bytes.get(i..i + 2),
            Some(b">>" | b"<<" | b">|" | b">&" | b"<&" | b"<>")
        ) {
            2
        } else {
            1
        };
        i + adv
    }

    /// Follows Bash's arithmetic-first parsing for unspaced `((` / `$((`
    /// (spaced `$( (` is handled as a subshell, not arithmetic).
    pub(super) fn paren_opens_arith(&self, i: usize) -> bool {
        if self.in_double_bracket() {
            return false;
        }
        let Some(top) = self.frames.last() else {
            return false;
        };
        if top.in_arith {
            return true;
        }
        let opens_double = matches!(top.frame, Frame::Paren(p) if p + 1 == i)
            || matches!(top.frame, Frame::CmdSubst(s) if s + 2 == i);
        opens_double && !self.starts_with_compound_keyword(i + 1)
    }
}
