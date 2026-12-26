//! Conditional rule-state stack and `.PHONY` hoisting guards (out of scope: dynamic condition evaluation).
use super::lost_lines_parse::{as_make_joins, is_condition, is_rule, strip_make_comment};
use super::lost_lines_recipe::Shell;
use std::rc::Rc;
/// Saved conditional frame: `(entry_after_rule, any_branch_ended_in_rule, saw_bare_else)`.
pub(super) type CondFrame = (bool, bool, bool);
pub(super) type ShellSet = Vec<Rc<Shell>>;
pub(super) type ShellFrame = (ShellSet, ShellSet);
fn cond_kw(m: &str) -> &str {
    m.split(|c: char| c.is_whitespace() || matches!(c, '(' | '#' | '\x0c'))
        .next()
        .unwrap_or("")
}
/// Update `after_rule` and `stack` on a normalized GNU Make conditional directive line.
pub(super) fn update_cond_stack(m: &str, after_rule: &mut bool, stack: &mut Vec<CondFrame>) {
    match cond_kw(m) {
        "ifeq" | "ifneq" | "ifdef" | "ifndef" => stack.push((*after_rule, false, false)),
        "else" => {
            if let Some((entry, any, saw_else)) = stack.last_mut() {
                *any |= *after_rule;
                *after_rule = *entry;
                *saw_else |= m == "else";
            }
        }
        "endif" => {
            if let Some((entry, any, saw_else)) = stack.pop() {
                *after_rule |= any || (!saw_else && entry);
            }
        }
        _ => {}
    }
}
fn step_cond_depth(depth: usize, s: &str) -> usize {
    match cond_kw(s) {
        "ifeq" | "ifneq" | "ifdef" | "ifndef" => depth + 1,
        "endif" => depth.saturating_sub(1),
        _ => depth,
    }
}
fn is_conditional_define(s: &str) -> bool {
    s.split(|c: char| c.is_whitespace() || c == '\x0c')
        .filter(|w| !w.is_empty())
        .find(|w| !matches!(*w, "export" | "override" | "private"))
        == Some("define")
}
/// True if a tab-indented recipe line (or conditional `define`) follows before the next top-level non-conditional line.
pub(super) fn has_following_recipe(rest: &[(usize, String)]) -> bool {
    let mut depth = 0usize;
    for (_, t) in rest {
        if t.starts_with('\t') {
            return true;
        }
        let joined = as_make_joins(t);
        let s = strip_make_comment(&joined).trim_start();
        if is_condition(s) {
            depth = step_cond_depth(depth, s);
        } else if depth == 0 && !s.is_empty() {
            return false;
        } else if depth > 0 && is_conditional_define(s) {
            return true;
        }
    }
    false
}
/// True if a normalized (`meaning_of`) `.PHONY:` rule can be safely hoisted without changing recipe ownership.
pub(super) fn is_hoistable_phony(
    m: &str,
    inline: bool,
    stack: &[CondFrame],
    rest: &[(usize, String)],
) -> bool {
    !inline
        && stack.is_empty()
        && m.strip_prefix(".PHONY:")
            .is_some_and(|r| !r.starts_with([':', ' ']) && !r.contains('$'))
        && is_rule(m)
        && !has_following_recipe(rest)
}
pub(super) fn join_across(shells: &[Rc<Shell>], cmd: &str) -> (String, String) {
    let Some(first) = shells.first() else {
        return (cmd.to_string(), cmd.to_string());
    };
    let m = shells
        .iter()
        .map(|s| s.joined(cmd, false))
        .find(|j| j.contains('\n'))
        .unwrap_or_else(|| first.joined(cmd, false));
    let sh = shells
        .iter()
        .map(|s| s.joined(cmd, true))
        .max_by_key(|j| (j.contains('\n'), *j != m))
        .unwrap_or_default();
    (m, sh)
}
pub(super) fn step_cond_shells(
    m: &str,
    after_rule: &mut bool,
    cond_stack: &mut Vec<CondFrame>,
    shells: &mut ShellSet,
    shell_stack: &mut Vec<ShellFrame>,
) {
    let was = *after_rule;
    let (e, s) = cond_stack
        .last()
        .map_or((false, false), |&(e, _, s)| (e, s));
    update_cond_stack(m, after_rule, cond_stack);
    if shells.first().is_none_or(|sh| !sh.one_script) {
        return;
    }
    match cond_kw(m) {
        "ifeq" | "ifneq" | "ifdef" | "ifndef" => shell_stack.push((shells.clone(), Vec::new())),
        "else" => {
            if let Some((entry, any)) = shell_stack.last_mut() {
                if was {
                    merge_else(any, shells);
                }
                *shells = entry.clone();
            }
        }
        "endif" => {
            if let Some((entry, any)) = shell_stack.pop() {
                if !was {
                    shells.clear();
                }
                let keep = if !s && e { &entry[..] } else { &[] };
                let next = merge_endif(shells, &any, keep);
                *shells = if next.is_empty() {
                    vec![Rc::new(entry[0].of_a_new_recipe())]
                } else {
                    next
                };
            }
        }
        _ => {}
    }
}
fn merge_else(any: &mut ShellSet, shells: &[Rc<Shell>]) {
    let mut next = Vec::new();
    merge_shells(&mut next, shells, 4);
    merge_shells(&mut next, any, 16);
    merge_shells(&mut next, shells, 16);
    *any = next;
}
fn merge_endif(cur: &[Rc<Shell>], any: &[Rc<Shell>], entry: &[Rc<Shell>]) -> ShellSet {
    let mut next = Vec::new();
    merge_shells(&mut next, cur, 6);
    merge_shells(&mut next, any, 12);
    merge_shells(&mut next, entry, 16);
    merge_shells(&mut next, cur, 16);
    merge_shells(&mut next, any, 16);
    next
}
fn merge_shells(dst: &mut ShellSet, src: &[Rc<Shell>], limit: usize) {
    for s in src {
        if dst.len() >= limit {
            break;
        }
        if !dst.iter().any(|d| Rc::ptr_eq(d, s) || d.same_state(s)) {
            dst.push(Rc::clone(s));
        }
    }
}
#[cfg(test)]
#[path = "lost_lines_cond_tests.rs"]
mod tests;
