//! Quote, heredoc, comment, and parameter-expansion stepping for the unified SC2136 scanner.

use super::case_state::BracketState;
use super::{Frame, ParenScanner};
use crate::linter::rules::sc2136::{skip_comment, word_at};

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

fn step_bracket_escape(bracket: &mut BracketState, bytes: &[u8], i: usize) -> usize {
    if bytes.get(i + 1) == Some(&b'\n') {
        return i + 2;
    }
    if bytes.get(i + 1..i + 3) == Some(b"\r\n") {
        return i + 3;
    }
    *bracket = BracketState::Inside;
    (i + 2).min(bytes.len())
}

pub(super) fn step_bracket_fields(
    bracket: &mut BracketState,
    posix: &mut u8,
    bytes: &[u8],
    i: usize,
) -> usize {
    if *posix != 0 {
        let hit = bytes[i] == *posix && bytes.get(i + 1) == Some(&b']');
        if hit {
            *posix = 0;
        }
        return if hit { i + 2 } else { i + 1 };
    }
    match bytes[i] {
        b'\\' => step_bracket_escape(bracket, bytes, i),
        b'[' if matches!(bytes.get(i + 1), Some(b':' | b'.' | b'=')) => {
            *posix = bytes[i + 1];
            *bracket = BracketState::Inside;
            i + 2
        }
        b'^' | b'!' if *bracket == BracketState::First => {
            *bracket = BracketState::AfterCaret;
            i + 1
        }
        b']' => {
            let literal = matches!(*bracket, BracketState::First | BracketState::AfterCaret);
            *bracket = if literal {
                BracketState::Inside
            } else {
                BracketState::Outside
            };
            i + 1
        }
        _ => {
            *bracket = BracketState::Inside;
            i + 1
        }
    }
}

pub(super) fn has_closing_bracket(bytes: &[u8], start: usize) -> bool {
    let mut i = start;
    let mut first = true;
    let mut after_neg = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b' ' | b'\t' | b'\r' | b'\n' | b';' => return false,
            b'^' | b'!' if first => {
                first = false;
                after_neg = true;
                i += 1;
            }
            b']' if !first && !after_neg => return true,
            _ => {
                first = false;
                after_neg = false;
                i += 1;
            }
        }
    }
    false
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
                self.open_backtick(i, true);
                i + 1
            }
            b'\n' => {
                self.line_num += 1;
                i + 1
            }
            _ => i + 1,
        }
    }

    pub(super) fn step_backtick_double_quote(&mut self, i: usize) -> usize {
        if self.bytes.get(i..i + 4) == Some(b"\\\\\\\"") {
            return i + 4;
        }
        match self.bytes[i] {
            b'\\' if self.bytes.get(i + 1) == Some(&b'"') => {
                self.pop_frame(i);
                self.mark_word_token();
                i + 2
            }
            b'\\' => self.step_quoted_escape(i),
            b'`' => {
                self.pop_frame(i);
                i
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
            b'\n' => {
                self.line_num += 1;
                i + 1
            }
            _ => i + 1,
        }
    }

    pub(super) fn step_brace(&mut self, i: usize, in_double: bool) -> usize {
        match self.bytes[i] {
            b'\\' => {
                if self.in_double_backtick()
                    && self.bytes.get(i + 1) == Some(&b'"')
                    && i < self.quote_limit
                {
                    self.note_open_quote(i);
                    self.push_frame(Frame::BacktickDoubleQuote);
                    i + 2
                } else {
                    self.step_quoted_escape(i)
                }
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
        if self.in_double_backtick() && self.bytes.get(i + 1) == Some(&b'"') && i < self.quote_limit
        {
            self.mark_word_token();
            self.note_open_quote(i);
            self.push_frame(Frame::BacktickDoubleQuote);
            return i + 2;
        }
        self.mark_word_token();
        (i + 2).min(self.bytes.len())
    }

    pub(super) fn is_case_keyword_ahead(&self, end: usize) -> bool {
        if !matches!(self.bytes.get(end), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            return false;
        }
        let mut arg = end;
        while matches!(self.bytes.get(arg), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            arg += 1;
        }
        !is_arith_continuation(self.bytes, arg)
    }

    fn starts_with_compound_keyword(&self, mut pos: usize) -> bool {
        while matches!(self.bytes.get(pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            pos += 1;
        }
        let Some((word, end)) = word_at(self.bytes, pos) else {
            return false;
        };
        matches!(
            word,
            b"case" | b"if" | b"for" | b"while" | b"until" | b"select"
        ) && self.is_case_keyword_ahead(end)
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
