//! Recipe shell state tracking (`.ONESHELL`, non-sh `SHELL`, line joining). Lightweight header scanner: conditional header branches for `SHELL` and dynamic `$(if...)/$(shell...)` are heuristic.
use super::lost_lines_heredoc::{collect_heredocs, HereDoc};
use super::lost_lines_parse::{
    as_make_joins, is_condition, is_rule, recipe_on_the_line, split_at_operator,
    strip_make_comment, SPLIT,
};
use super::lost_lines_shell::{
    ends_in_non_shell_comment, one_word, scanner_state, state_at_the_end, State,
};
use std::collections::VecDeque;
const QUALIFIERS: [&str; 4] = ["export", "unexport", "override", "private"];
pub(super) fn is_define_start(t: &str) -> bool {
    let mut ws = t.split_whitespace().skip_while(|w| QUALIFIERS.contains(w));
    ws.next() == Some("define")
        && ws
            .next()
            .is_some_and(|n| !n.starts_with(['=', ':', '+', '?', '!', '&']))
}
pub(super) fn step_define(depth: &mut usize, text: &str) {
    for l in text.split(SPLIT) {
        let t = strip_make_comment(l).trim();
        if t == "endef" {
            *depth = depth.saturating_sub(1);
        } else if is_define_start(t) {
            *depth += 1;
        }
    }
}
pub(super) fn up_to_a_split(text: &str) -> String {
    text.split(SPLIT).next().unwrap_or("").trim().to_string()
}
pub(super) fn goes_on(text: &str) -> bool {
    (text.len() - text.trim_end_matches('\\').len()) % 2 == 1
}
pub(super) fn joined_lines(source: &str) -> Vec<(usize, String)> {
    let mut joined = Vec::new();
    let mut lines = source.lines().enumerate().peekable();
    while let Some((index, first)) = lines.next() {
        let mut text = first.to_string();
        while goes_on(&text) && lines.peek().is_some() {
            let n = lines.next().map_or("", |(_, n)| n);
            text.pop();
            text.push_str(&format!("{SPLIT}{}", n.strip_prefix('\t').unwrap_or(n)));
        }
        joined.push((index + 1, text));
    }
    joined
}
pub(super) fn shell_set_in(mut line: &str) -> Option<&str> {
    while let Some((name, op, rest)) = split_at_operator(line) {
        if op.ends_with('=') {
            let mut ws = name
                .split_whitespace()
                .skip_while(|w| QUALIFIERS.contains(w));
            return (op != "+=" && ws.next() == Some("SHELL") && ws.next().is_none())
                .then_some(rest);
        }
        line = rest;
    }
    None
}
pub(super) fn is_a_shell(program: &str) -> bool {
    const SHELLS: [&str; 8] = ["sh", "ash", "bash", "dash", "ksh", "mksh", "yash", "zsh"];
    let program = strip_make_comment(program).trim();
    matches!(program, "$(SHELL)" | "${SHELL}")
        || program.split_whitespace().any(|w| {
            let n = w.rsplit('/').next().unwrap_or("").trim_start_matches("$(");
            let n = n.trim_start_matches("${").trim_end_matches([')', '}']);
            SHELLS.contains(&n.to_ascii_lowercase().as_str())
        })
}
#[derive(Clone, Default)]
pub(super) struct Shell {
    pub(super) one_script: bool,
    pub(super) other_language: bool,
    before: String,
    open: Vec<char>,
    heredocs: VecDeque<HereDoc>,
}
impl Shell {
    pub(super) fn of(lines: &[(usize, String)]) -> Self {
        let (mut sh, mut after, mut def) = (Self::default(), false, 0usize);
        lines
            .iter()
            .for_each(|(_, t)| sh.scan_header_line(t, &mut after, &mut def));
        sh
    }
    fn scan_header_line(&mut self, text: &str, after_rule: &mut bool, def_depth: &mut usize) {
        if *def_depth > 0 {
            return step_define(def_depth, text);
        }
        if *after_rule && text.starts_with('\t') {
            return;
        }
        let inline = recipe_on_the_line(text);
        let joined = as_make_joins(inline.map_or(text, |(r, _)| r));
        let t = strip_make_comment(&joined).trim_start();
        if t.is_empty() || is_condition(t) {
            return;
        }
        if is_define_start(t) {
            (*def_depth, *after_rule) = (1, false);
            return;
        }
        *after_rule = !text.starts_with('\t') && (is_rule(t) || inline.is_some());
        if let Some((targets, _, _)) = is_rule(t).then(|| split_at_operator(t)).flatten() {
            self.one_script |= targets.split_whitespace().any(|n| n == ".ONESHELL");
        }
        self.other_language |= shell_set_in(t).is_some_and(|p| !is_a_shell(p));
    }
    pub(super) fn of_a_new_recipe(&self) -> Self {
        Self {
            one_script: self.one_script,
            other_language: self.other_language,
            ..Self::default()
        }
    }
    pub(super) fn read_command(&mut self, for_the_shell: &str) {
        if !self.one_script || (for_the_shell.is_empty() && self.heredocs.is_empty()) {
            return;
        }
        if self.other_language {
            return self.before.push_str(&format!("{for_the_shell}\n"));
        }
        for physical in for_the_shell.split('\n') {
            let quoted = matches!(self.open.last(), Some('\'' | '"' | '$' | '{' | 'A'));
            if let Some(doc) = self.heredocs.front().filter(|_| !quoted) {
                let c = if doc.strip_tabs {
                    physical.trim_start_matches('\t')
                } else {
                    physical
                };
                if c == doc.delimiter {
                    self.heredocs.pop_front();
                }
                continue;
            }
            let is_first = self.before.is_empty();
            self.before.push_str(&format!("{physical}\n"));
            collect_heredocs(physical, &mut self.open, is_first, &mut self.heredocs);
        }
    }
    pub(super) fn state_after(&self, text: &str) -> State {
        if !self.heredocs.is_empty()
            && !matches!(self.open.last(), Some('\'' | '"' | '$' | '{' | 'A'))
        {
            return State::Quoted('\'');
        }
        let full = format!("{}{text}", self.before);
        if self.other_language {
            return if ends_in_non_shell_comment(&full) {
                State::Comment
            } else {
                State::Quoted('\'')
            };
        }
        state_at_the_end(&full)
    }
    pub(super) fn joined(&self, command: &str, exact: bool) -> String {
        let mut parts = command.split(SPLIT);
        let mut text = parts.next().unwrap_or_default().to_string();
        let mut live = (!self.other_language && command.contains(SPLIT)).then(|| {
            let mut shell = self.clone();
            shell.one_script = true;
            shell
        });
        let mut line_start = 0_usize;
        for rest in parts {
            let state = match live.as_ref() {
                Some(shell) => shell.state_after(&text[line_start..]),
                None => self.state_after(&text),
            };
            let sep_newline = matches!(state, State::Comment)
                || (exact && matches!(state, State::Quoted('\'' | '$')));
            text = match state {
                State::Comment => format!("{text}\n{rest}"),
                State::Quoted('\'' | '$') if exact => format!("{text}\\\n{rest}"),
                State::Quoted(_) if exact => format!("{text}{rest}"),
                _ if rest.is_empty() || one_word(&text, rest) => format!("{text}{rest}"),
                _ => join_command(&text, rest),
            };
            if let Some(shell) = live.as_mut().filter(|_| sep_newline) {
                let prev_end = text.len() - rest.len() - 1;
                shell.read_command(&text[line_start..prev_end]);
                line_start = prev_end + 1;
            }
        }
        text
    }
    pub(super) fn same_state(&self, other: &Self) -> bool {
        if self.one_script != other.one_script || self.other_language != other.other_language {
            return false;
        }
        if self.before == other.before && self.open == other.open && self.heredocs == other.heredocs
        {
            return true;
        }
        if self.other_language {
            return self.non_sh_mask() == other.non_sh_mask();
        }
        self.open == other.open
            && self.heredocs == other.heredocs
            && self.before.is_empty() == other.before.is_empty()
            && scanner_state(&self.before) == scanner_state(&other.before)
    }
    fn non_sh_mask(&self) -> u8 {
        ["#", "'#", "\"#", "'''#", "\"\"\"#"]
            .iter()
            .enumerate()
            .fold(0u8, |m, (i, p)| {
                m | (u8::from(self.state_after(p) == State::Comment) << i)
            })
    }
}
fn join_command(text: &str, rest: &str) -> String {
    let t = text.trim_end_matches([' ', '\t']);
    let r = rest.trim_start_matches([' ', '\t']);
    let esc = usize::from(goes_on(t) && t.len() < text.len());
    let no_sp = t.ends_with('\n') || (t.is_empty() && !r.starts_with(['@', '-', '+']));
    let sp = if no_sp { "" } else { " " };
    format!("{}{sp}{r}", &text[..t.len() + esc])
}
#[cfg(test)]
#[path = "lost_lines_recipe_tests.rs"]
mod tests;
