// SC2062: Quote the grep pattern so the shell won't interpret it

use crate::linter::shell_words::{parts, PartKind, Script, ScriptCommand, ShellWord, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

fn expansion_ranges(w: &ShellWord) -> Vec<(usize, usize)> {
    w.expansions
        .iter()
        .chain(&w.substitutions)
        .map(|e| {
            let start = e.col.saturating_sub(w.col).min(w.raw.len());
            let end = e.end_col.saturating_sub(w.col).min(w.raw.len());
            (start, end)
        })
        .collect()
}

fn skip_end(skip: &[(usize, usize)], i: usize) -> Option<usize> {
    skip.iter()
        .filter(|&&(s, e)| s <= i && i < e)
        .map(|&(_, e)| e)
        .max()
}

fn step_raw_backslash(bytes: &[u8], i: usize, quote: u8) -> (usize, Option<u8>) {
    let next = (i + 2).min(bytes.len());
    let escaped = bytes.get(i + 1).copied();
    if matches!(quote, 0 | b'"') && escaped == Some(b'\n') {
        return (next, None);
    }
    if quote == b'"' && !matches!(escaped, Some(b'$' | b'`' | b'"' | b'\\')) {
        return (i + 1, Some(b'\\'));
    }
    (next, Some(escaped.unwrap_or(b'\\')))
}

fn step_raw_lit(bytes: &[u8], i: usize, quote: &mut u8) -> (usize, Option<u8>) {
    match (*quote, bytes[i]) {
        (0, b'$') if bytes.get(i + 1) == Some(&b'\'') => {
            *quote = b'$';
            (i + 2, None)
        }
        (0, b @ (b'\'' | b'"')) => {
            *quote = b;
            (i + 1, None)
        }
        (b'\'', b'\'') | (b'"', b'"') | (b'$', b'\'') => {
            *quote = 0;
            (i + 1, None)
        }
        (q, b'\\') if q != b'\'' => step_raw_backslash(bytes, i, q),
        (_, b) => (i + 1, Some(b)),
    }
}

fn unquote_prefix(bytes: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let (mut lit, mut ends) = (Vec::new(), Vec::new());
    let (mut i, mut quote) = (0usize, 0u8);
    while i < bytes.len() {
        let (next, emitted) = step_raw_lit(bytes, i, &mut quote);
        if let Some(b) = emitted {
            lit.push(b);
            ends.push(next);
        }
        i = next;
    }
    (lit, ends)
}

fn raw_offset_after_literal(raw: &str, mut need: usize) -> usize {
    let bytes = raw.as_bytes();
    let (mut i, mut quote) = (0usize, 0u8);
    while i < bytes.len() && need > 0 {
        let (next, emitted) = step_raw_lit(bytes, i, &mut quote);
        i = next;
        need -= usize::from(emitted.is_some());
    }
    i
}

fn part_has_unquoted_glob(bytes: &[u8], from: usize, to: usize, skip: &[(usize, usize)]) -> bool {
    let mut i = from;
    while i < to {
        if let Some(next) = skip_end(skip, i) {
            i = next;
        } else if bytes[i] == b'\\' {
            i = (i + 2).min(to);
        } else if matches!(bytes[i], b'*' | b'?' | b'[') {
            return true;
        } else {
            i += 1;
        }
    }
    false
}

fn has_unquoted_glob(w: &ShellWord, from_byte: usize) -> bool {
    let skip = expansion_ranges(w);
    let bytes = w.raw.as_bytes();
    parts(w)
        .into_iter()
        .filter(|p| p.kind == PartKind::Other && p.to > from_byte)
        .any(|p| part_has_unquoted_glob(bytes, p.from.max(from_byte), p.to, &skip))
}

#[derive(Default)]
struct GrepScan {
    after_dd: bool,
    expect_pattern: bool,
    skip_next: bool,
    saw_e_or_f: bool,
}

impl GrepScan {
    fn step(&mut self, arg: &ShellWord) -> Option<bool> {
        if std::mem::take(&mut self.expect_pattern) {
            self.saw_e_or_f = true;
            return has_unquoted_glob(arg, 0).then_some(true);
        }
        if std::mem::take(&mut self.skip_next) {
            return None;
        }
        if self.after_dd {
            return Some(!self.saw_e_or_f && has_unquoted_glob(arg, 0));
        }
        self.step_arg(arg)
    }

    fn step_arg(&mut self, arg: &ShellWord) -> Option<bool> {
        if !arg.expansions.is_empty() || !arg.substitutions.is_empty() {
            return self.step_dynamic_arg(arg);
        }
        let text = arg.literal.as_str();
        if text.starts_with("--") {
            self.step_long_flag(arg, text)
        } else if text.starts_with('-') && text.len() > 1 {
            self.step_short_flags(arg, &text.as_bytes()[1..])
        } else {
            (!self.saw_e_or_f).then(|| has_unquoted_glob(arg, 0))
        }
    }

    fn step_dynamic_arg(&mut self, arg: &ShellWord) -> Option<bool> {
        let first_exp = expansion_ranges(arg)
            .into_iter()
            .map(|(s, _)| s)
            .min()
            .unwrap_or(arg.raw.len());
        let (lit, ends) = unquote_prefix(&arg.raw.as_bytes()[..first_exp]);
        if !lit.starts_with(b"-") {
            return (!self.saw_e_or_f).then(|| has_unquoted_glob(arg, 0));
        }
        self.step_dynamic_flag(arg, &lit, &ends)
    }

    fn step_dynamic_flag(&mut self, arg: &ShellWord, lit: &[u8], ends: &[usize]) -> Option<bool> {
        if lit.starts_with(b"--file=") {
            self.saw_e_or_f = true;
            return None;
        }
        if lit.starts_with(b"--regexp=") {
            self.saw_e_or_f = true;
            let from = ends[b"--regexp=".len() - 1];
            return has_unquoted_glob(arg, from).then_some(true);
        }
        if !lit.starts_with(b"--") {
            return self.step_dynamic_short(arg, &lit[1..], &ends[1..]);
        }
        None
    }

    fn step_dynamic_short(
        &mut self,
        arg: &ShellWord,
        flags: &[u8],
        ends: &[usize],
    ) -> Option<bool> {
        for (idx, &b) in flags.iter().enumerate() {
            match b {
                b'e' => {
                    self.saw_e_or_f = true;
                    return has_unquoted_glob(arg, ends[idx]).then_some(true);
                }
                b'f' => {
                    self.saw_e_or_f = true;
                    return None;
                }
                b'm' | b'A' | b'B' | b'C' | b'd' | b'D' => return None,
                _ => {}
            }
        }
        None
    }

    fn step_long_flag(&mut self, arg: &ShellWord, text: &str) -> Option<bool> {
        match text {
            "--" => self.after_dd = true,
            "--regexp" => self.expect_pattern = true,
            "--file" => {
                self.saw_e_or_f = true;
                self.skip_next = true;
            }
            "--max-count" | "--label" | "--include" | "--exclude" | "--exclude-dir"
            | "--directories" | "--devices" | "--binary-files" | "--exclude-from"
            | "--after-context" | "--before-context" | "--context" | "--group-separator" => {
                self.skip_next = true;
            }
            _ => return self.step_long_inline(arg, text),
        }
        None
    }

    fn step_long_inline(&mut self, arg: &ShellWord, text: &str) -> Option<bool> {
        if text.starts_with("--regexp=") {
            self.saw_e_or_f = true;
            let from = arg.raw.find('=').map_or(0, |p| p + 1);
            return has_unquoted_glob(arg, from).then_some(true);
        }
        if text.starts_with("--file=") {
            self.saw_e_or_f = true;
        }
        None
    }

    fn step_short_flags(&mut self, arg: &ShellWord, flags: &[u8]) -> Option<bool> {
        for (idx, &b) in flags.iter().enumerate() {
            let at_end = idx + 1 == flags.len();
            if let Some(done) = self.step_short_char(arg, idx, b, at_end) {
                return done;
            }
        }
        None
    }

    fn step_short_char(
        &mut self,
        arg: &ShellWord,
        idx: usize,
        b: u8,
        at_end: bool,
    ) -> Option<Option<bool>> {
        match b {
            b'e' => {
                self.saw_e_or_f = true;
                self.expect_pattern = at_end;
                let from = raw_offset_after_literal(&arg.raw, idx + 2);
                let flagged = !at_end && has_unquoted_glob(arg, from);
                Some(flagged.then_some(true))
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

fn check_grep_args<'a>(args: impl Iterator<Item = &'a ShellWord>) -> Option<&'a ShellWord> {
    let mut state = GrepScan::default();
    for arg in args {
        if let Some(flagged) = state.step(arg) {
            return flagged.then_some(arg);
        }
    }
    None
}

fn command_span(script: &Script<'_>, cmd: &ScriptCommand, arg: &ShellWord) -> Span {
    let start_off = cmd
        .words()
        .iter()
        .find(|w| w.role == WordRole::CommandName)
        .map_or(cmd.start(), |w| w.col.saturating_sub(1));
    let end_off = arg.col.saturating_sub(1) + arg.raw.len();
    let (start_line, start_col) = script.position(start_off);
    let (end_line, end_col) = script.position(end_off);
    Span::new(start_line, start_col, end_line, end_col)
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    for cmd in script.code().filter(|c| c.is_named("grep")) {
        let args = cmd.words().iter().filter(|w| w.role == WordRole::Argument);
        if let Some(arg) = check_grep_args(args) {
            result.add(Diagnostic::new(
                "SC2062",
                Severity::Warning,
                "Quote the grep pattern so the shell won't interpret it".to_string(),
                command_span(&script, cmd, arg),
            ));
        }
    }
    result
}

#[cfg(test)]
#[path = "sc2062_tests.rs"]
mod tests;
