//! Compares a Makefile before and after parse/write (out of scope: tab after `\` inside `define` bodies).
use super::lost_lines_cond::{
    is_hoistable_phony, join_across, step_cond_shells, CondFrame, ShellFrame, ShellSet,
};
use super::lost_lines_meaning::meaning_of;
use super::lost_lines_parse::{
    as_make_joins, is_condition, is_directive, is_rule, is_var_directive, is_variable,
    recipe_on_the_line, scan_depth_zero, strip_make_comment,
};
use super::lost_lines_recipe::{is_define_start, joined_lines, step_define, up_to_a_split, Shell};
use provable_contracts_macros::contract;
use std::collections::BTreeSet;
use std::rc::Rc;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostLine {
    pub number: usize,
    pub text: String,
}
/// First line of `source` missing or changed in `written` (ignores comments, blanks, `.PHONY` order, splits).
#[must_use]
#[contract("purification-pipeline-v1", equation = "makefile_lines")]
pub fn first_lost_line(source: &str, written: &str) -> Option<LostLine> {
    let (src, dst) = (Makefile::read(source), Makefile::read(written));
    let (mut there, mut src_it) = (dst.lines.iter(), src.lines.iter());
    let a = src_it.find(|l| there.next().map(|o| &o.2) != Some(&l.2));
    let (sp, dp) = (src.all_phony(), dst.all_phony());
    let b = src
        .phony
        .iter()
        .find(|l| l.names().any(|n| !dp.contains(n)));
    let lost = a.into_iter().chain(b).min_by_key(|l| l.0);
    let extra = dst
        .phony
        .iter()
        .find(|l| l.names().any(|n| !sp.contains(n)));
    let tail = there
        .next()
        .or(extra)
        .map(|e| src.lines.last().or(src.phony.last()).unwrap_or(e));
    lost.or(tail).map(Line::lost)
}
/// Commands whose shell text changed after split removal (precondition: `first_lost_line.is_none()`).
#[must_use]
pub fn changed_texts(source: &str, written: &str) -> Vec<LostLine> {
    let (src, dst) = (Makefile::read(source), Makefile::read(written));
    src.lines
        .into_iter()
        .zip(&dst.lines)
        .filter(|(a, b)| a.3 != b.3)
        .map(|(a, _)| a.lost())
        .collect()
}
pub(super) fn recipes_are_scripts(source: &str) -> bool {
    let s = Shell::of(&joined_lines(source));
    s.one_script || s.other_language
}
#[derive(Default)]
struct Makefile {
    lines: Vec<Line>,
    phony: Vec<Line>,
    decl: BTreeSet<String>,
}
struct Line(usize, String, String, String);
impl Line {
    fn new(n: usize, text: &str, m: String, sh: String) -> Self {
        Self(n, up_to_a_split(text), m, sh)
    }
    fn of_make(n: usize, text: &str, shell: &Shell) -> Option<(Self, bool)> {
        let one = as_make_joins(text);
        let line = one.trim_start();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let inline = recipe_on_the_line(text);
        let (mut m, sh_cmd) = match inline {
            Some((rule, cmd)) => {
                let r = meaning_of(as_make_joins(rule).trim_start());
                let (c, sh) = (cmd.trim_start(), shell.of_a_new_recipe());
                (format!("{r};{}", sh.joined(c, false)), sh.joined(c, true))
            }
            None => (meaning_of(line), String::new()),
        };
        let non_cmd =
            is_condition(line) || is_directive(line) || is_var_directive(line) || is_variable(line);
        if text.starts_with('\t') && !non_cmd {
            m.insert(0, '\t');
        }
        Some((Self::new(n, text, m, sh_cmd), inline.is_some()))
    }
    fn lost(&self) -> LostLine {
        LostLine {
            number: self.0,
            text: self.1.clone(),
        }
    }
    fn names(&self) -> impl Iterator<Item = &str> {
        let r = self.2.strip_prefix(".PHONY:").unwrap_or("");
        r.split_whitespace()
    }
}
#[derive(Default)]
struct ReadState {
    sh: ShellSet,
    after: bool,
    def: usize,
    cs: Vec<CondFrame>,
    ss: Vec<ShellFrame>,
}
impl ReadState {
    fn reset_shell(&mut self) {
        self.sh = vec![Rc::new(self.sh[0].of_a_new_recipe())];
    }
    fn advance(&mut self, cmd: &str) {
        for s in &mut self.sh {
            let j = s.joined(cmd, true);
            Rc::make_mut(s).read_command(&j);
        }
    }
}
impl Makefile {
    fn all_phony(&self) -> BTreeSet<&str> {
        let d = self.decl.iter().map(String::as_str);
        self.phony.iter().flat_map(Line::names).chain(d).collect()
    }
    fn read(source: &str) -> Self {
        let joined = joined_lines(source);
        let (mut mf, mut st) = (Self::default(), ReadState::default());
        st.sh.push(Rc::new(Shell::of(&joined)));
        for (i, (n, t)) in joined.iter().enumerate() {
            mf.step(*n, t, &joined[i + 1..], &mut st);
        }
        mf
    }
    fn step(&mut self, num: usize, text: &str, rest: &[(usize, String)], st: &mut ReadState) {
        if st.def > 0 {
            self.lines
                .push(Line::new(num, text, text.into(), String::new()));
            return step_define(&mut st.def, text);
        }
        if let Some(cmd) = text.strip_prefix('\t').filter(|_| st.after) {
            let (m, sh) = join_across(&st.sh, cmd);
            st.advance(cmd);
            return self.lines.push(Line::new(num, cmd, format!("\t{m}"), sh));
        }
        let Some((line, inline)) = Line::of_make(num, text, &st.sh[0]) else {
            return;
        };
        if !inline && is_define_start(strip_make_comment(&as_make_joins(text)).trim_start()) {
            (st.def, st.after) = (1, false);
            if st.cs.is_empty() {
                st.reset_shell();
            }
            return self.lines.push(line);
        }
        if is_condition(&line.2) {
            step_cond_shells(&line.2, &mut st.after, &mut st.cs, &mut st.sh, &mut st.ss);
        } else {
            st.after = !line.2.starts_with('\t') && (is_rule(&line.2) || inline);
            if st.cs.is_empty() || st.after {
                st.reset_shell();
                Rc::make_mut(&mut st.sh[0]).read_command(&line.3);
            }
        }
        if !line.2.contains('|') && is_hoistable_phony(&line.2, inline, &st.cs, rest) {
            self.phony.push(line);
        } else {
            collect_declared_phony(&line.2, !inline && st.cs.is_empty(), &mut self.decl);
            self.lines.push(line);
        }
    }
}
fn collect_declared_phony(m: &str, top: bool, out: &mut BTreeSet<String>) {
    let rhs = m
        .strip_prefix(".PHONY:")
        .filter(|r| !r.starts_with([':', ' ']));
    let Some(rhs) = rhs.filter(|_| top && is_rule(m)) else {
        return;
    };
    let mut start = 0;
    let mut push = |tok: &str| {
        if !tok.is_empty() && !tok.contains(['$', ':']) {
            out.insert(tok.to_string());
        }
    };
    let stopped = scan_depth_zero(rhs, |at, c| {
        if c == '|' || c.is_whitespace() {
            push(&rhs[start..at]);
            start = at + c.len_utf8();
            return (c == '|').then_some(());
        }
        None
    })
    .is_some();
    if !stopped {
        push(&rhs[start..]);
    }
}
#[cfg(test)]
#[path = "lost_lines_tests.rs"]
mod tests;
