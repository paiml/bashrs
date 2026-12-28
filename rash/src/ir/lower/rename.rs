//! Gives a variable another name.

use super::walk;
use crate::ast::restricted::Pattern;
use crate::ast::{Expr, Stmt};

/// An element of the array `a` is the variable `a_0`. The part after `a`, if `name` is `a` or one of
/// its elements.
pub(super) fn suffix_of<'a>(name: &'a str, variable: &str) -> Option<&'a str> {
    let suffix = name.strip_prefix(variable)?;
    let is_element = suffix
        .strip_prefix('_')
        .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()));
    (suffix.is_empty() || is_element).then_some(suffix)
}

/// Renames `old` everywhere in `block`, also where the block binds it.
pub(super) fn in_block(block: &mut [Stmt], old: &str, new: &str) {
    for stmt in block {
        match stmt {
            Stmt::Let {
                name, declaration, ..
            } => rename_target(name, *declaration, old, new),
            Stmt::For {
                pattern: Pattern::Variable(name),
                ..
            } if name == old => *name = new.to_string(),
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    if let Pattern::Variable(name) = &mut arm.pattern {
                        rename_target(name, true, old, new);
                    }
                }
            }
            _ => {}
        }
        for expr in walk::exprs_mut(stmt) {
            in_expr(expr, old, new);
        }
        for inner in walk::blocks_mut(stmt) {
            in_block(inner, old, new);
        }
    }
}

pub(super) fn in_expr(expr: &mut Expr, old: &str, new: &str) {
    match expr {
        Expr::Variable(name) if name == old => *name = new.to_string(),
        Expr::Block(block) => in_block(block, old, new),
        _ => {}
    }
    for operand in walk::operands_mut(expr) {
        in_expr(operand, old, new);
    }
}

/// `a[0] = 1` is an assignment to `a_0`; `let a_0 = 1` is a variable of its own.
fn rename_target(name: &mut String, declaration: bool, old: &str, new: &str) {
    if name == old {
        *name = new.to_string();
    } else if !declaration {
        if let Some(suffix) = suffix_of(name, old) {
            *name = format!("{new}{suffix}");
        }
    }
}
