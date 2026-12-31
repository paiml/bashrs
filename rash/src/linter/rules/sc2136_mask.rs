//! Quote, heredoc, comment, and parameter-expansion stepping for the unified SC2136 scanner.

use super::bracket_state::{TAG_BRACE_DOUBLE, TAG_BRACE_PLAIN, TAG_CMDSUB, TAG_DOUBLE};
use super::{Frame, ParenScanner};
use crate::linter::rules::sc2136::skip_comment;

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

fn unescape_backtick_bs(
    bytes: &[u8],
    pos: usize,
    in_double: bool,
    unescaped: &mut Vec<u8>,
    raw: &mut Vec<usize>,
) -> usize {
    match bytes.get(pos + 1) {
        Some(&b @ (b'\\' | b'`' | b'$')) => {
            unescaped.push(b);
            raw.push(pos);
            pos + 2
        }
        Some(&b'"') if in_double => {
            unescaped.push(b'"');
            raw.push(pos);
            pos + 2
        }
        Some(&b'\n') => pos + 2,
        Some(&b'\r') if bytes.get(pos + 2) == Some(&b'\n') => pos + 3,
        _ => {
            unescaped.push(b'\\');
            raw.push(pos);
            pos + 1
        }
    }
}

pub(super) fn find_and_unescape_backtick(
    bytes: &[u8],
    start: usize,
    in_double: bool,
) -> Option<(Vec<u8>, Vec<usize>, usize)> {
    let mut unescaped = Vec::new();
    let mut raw = Vec::new();
    let mut pos = start + 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos = unescape_backtick_bs(bytes, pos, in_double, &mut unescaped, &mut raw),
            b'`' => {
                raw.push(pos);
                return Some((unescaped, raw, pos));
            }
            b => {
                unescaped.push(b);
                raw.push(pos);
                pos += 1;
            }
        }
    }
    None
}

pub(super) fn find_backtick_close(
    bytes: &[u8],
    start: usize,
    in_double: bool,
) -> Option<(usize, usize)> {
    let mut pos = start + 1;
    let mut nl = 0usize;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => match bytes.get(pos + 1) {
                Some(b'\\' | b'`' | b'$') => pos += 2,
                Some(b'"') if in_double => pos += 2,
                Some(b'\n') => {
                    nl += 1;
                    pos += 2;
                }
                Some(b'\r') if bytes.get(pos + 2) == Some(&b'\n') => {
                    nl += 1;
                    pos += 3;
                }
                _ => pos += 1,
            },
            b'`' => return Some((pos, nl)),
            b'\n' => {
                nl += 1;
                pos += 1;
            }
            _ => pos += 1,
        }
    }
    None
}

impl<'a, 'b> ParenScanner<'a, 'b> {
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
        let end = skip_comment(self.bytes, i);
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

    pub(super) fn scan_backtick(&mut self, start: usize, in_double: bool) -> usize {
        let Some((unescaped, raw, close)) =
            find_and_unescape_backtick(self.bytes, start, in_double)
        else {
            self.mark_word_token();
            return start + 1;
        };
        self.line_num += self.bytes[start..=close]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        if !self.is_sub_scan {
            self.regions.push((start, close + 1, true));
            self.backticks.push((unescaped, raw));
        }
        self.mark_word_token();
        close + 1
    }

    pub(super) fn skip_single_quote(&mut self, start: usize, ansi: bool) -> usize {
        let mut i = start + 1;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\\' if ansi => i = self.step_quoted_escape(i),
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
        if self.is_sub_scan {
            if let Some(end) = self.try_cached_atom(i, TAG_DOUBLE) {
                self.mark_word_token();
                return end;
            }
        }
        self.mark_word_token();
        self.note_open_quote(i);
        self.push_frame(Frame::DoubleQuote);
        i + 1
    }

    pub(super) fn step_double_quote(&mut self, i: usize) -> usize {
        match self.bytes[i] {
            b'\\' => self.step_quoted_escape(i),
            b'"' => {
                self.pop_frame(i);
                self.mark_word_token();
                i + 1
            }
            b'$' if self.bytes.get(i + 1) == Some(&b'(') => {
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, TAG_CMDSUB) {
                        return end;
                    }
                }
                self.push_frame(Frame::CmdSubst(i));
                self.cmd_pos = true;
                self.at_word_start = true;
                self.clear_word_prefixes();
                i + 2
            }
            b'$' if self.bytes.get(i + 1) == Some(&b'{') => {
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, TAG_BRACE_DOUBLE) {
                        return end;
                    }
                }
                self.push_frame(Frame::Brace { in_double: true });
                self.clear_word_prefixes();
                i + 2
            }
            b'`' => self.scan_backtick(i, true),
            b'\n' => {
                self.line_num += 1;
                i + 1
            }
            _ => i + 1,
        }
    }

    pub(super) fn step_brace(&mut self, i: usize, in_double: bool) -> usize {
        match self.bytes[i] {
            b'\\' => self.step_quoted_escape(i),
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
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, TAG_DOUBLE) {
                        return end;
                    }
                }
                self.note_open_quote(i);
                self.push_frame(Frame::DoubleQuote);
                i + 1
            }
            b'\'' if !in_double && i < self.quote_limit => self.skip_single_quote(i, false),
            b'$' => self.step_brace_dollar(i, in_double),
            b'`' => self.scan_backtick(i, in_double),
            _ => i + 1,
        }
    }

    fn step_brace_dollar(&mut self, i: usize, in_double: bool) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if !in_double && i + 1 < self.quote_limit => {
                self.skip_single_quote(i + 1, true)
            }
            Some(b'{') => {
                let tag = if in_double {
                    TAG_BRACE_DOUBLE
                } else {
                    TAG_BRACE_PLAIN
                };
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, tag) {
                        return end;
                    }
                }
                self.push_frame(Frame::Brace { in_double });
                self.clear_word_prefixes();
                i + 2
            }
            Some(b'(') => self.step_dollar(i),
            _ => i + 1,
        }
    }

    pub(super) fn step_dollar(&mut self, i: usize) -> usize {
        match self.bytes.get(i + 1) {
            Some(b'\'') if i + 1 < self.quote_limit => self.skip_single_quote(i + 1, true),
            Some(b'{') => {
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, TAG_BRACE_PLAIN) {
                        self.mark_word_token();
                        return end;
                    }
                }
                self.push_frame(Frame::Brace { in_double: false });
                self.clear_word_prefixes();
                i + 2
            }
            Some(b'(') => {
                if self.is_sub_scan {
                    if let Some(end) = self.try_cached_atom(i, TAG_CMDSUB) {
                        self.mark_word_token();
                        return end;
                    }
                }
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
        self.mark_word_token();
        (i + 2).min(self.bytes.len())
    }

    pub(super) fn is_case_keyword_ahead(&self, end: usize) -> bool {
        let arg = skip_ws_and_cont(self.bytes, end);
        arg > end && !is_arith_continuation(self.bytes, arg)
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
        matches!(top.frame, Frame::Paren(p) if p + 1 == i)
            || matches!(top.frame, Frame::CmdSubst(s) if s + 2 == i)
    }
}
