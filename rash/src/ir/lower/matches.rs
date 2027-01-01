//! A `match` with a guard or a bound name becomes an `if` chain (#1503).
//!
//! `case` tries the next pattern only if the text does not match. An arm whose guard fails must also
//! go on to the next one, so `case` cannot express it.

use super::walk;
use crate::ast::restricted::{BinaryOp, Literal, MatchArm, Pattern};
use crate::ast::{Expr, Stmt};

/// Rewrites each such `match` in `block`. `next` numbers the variables that hold the scrutinees.
pub(super) fn rewrite(block: &mut Vec<Stmt>, next: &mut usize) {
    let mut out = Vec::with_capacity(block.len());
    for mut stmt in std::mem::take(block) {
        for expr in walk::exprs_mut(&mut stmt) {
            rewrite_in_expr(expr, next);
        }
        for inner in walk::blocks_mut(&mut stmt) {
            rewrite(inner, next);
        }
        match stmt {
            Stmt::Match { scrutinee, arms } if arms.iter().any(needs_chain) => {
                *next += 1;
                let subject = format!("_match_{next}");
                out.push(Stmt::Let {
                    name: subject.clone(),
                    value: scrutinee,
                    declaration: true,
                });
                out.extend(chain(arms, &subject));
            }
            stmt => out.push(stmt),
        }
    }
    *block = out;
}

fn rewrite_in_expr(expr: &mut Expr, next: &mut usize) {
    if let Expr::Block(block) = expr {
        rewrite(block, next);
    }
    for operand in walk::operands_mut(expr) {
        rewrite_in_expr(operand, next);
    }
}

fn needs_chain(arm: &MatchArm) -> bool {
    arm.guard.is_some()
        || matches!(&arm.pattern, Pattern::Variable(name) if mentions(&arm.body, name))
}

fn mentions(block: &[Stmt], name: &str) -> bool {
    let mut found = false;
    walk::each_expr_of(block, &mut |expr| {
        found |= matches!(expr, Expr::Variable(used) if used == name);
    });
    found
}

/// The arms as `if … else if … else …` on the variable `subject`.
fn chain(arms: Vec<MatchArm>, subject: &str) -> Vec<Stmt> {
    let mut rest: Option<Vec<Stmt>> = None;
    for mut arm in arms.into_iter().rev() {
        if let Pattern::Variable(name) = &arm.pattern {
            let name = name.clone();
            super::rename::in_block(&mut arm.body, &name, subject);
            if let Some(guard) = &mut arm.guard {
                super::rename::in_expr(guard, &name, subject);
            }
        }
        let test = match (pattern_test(&arm.pattern, subject), arm.guard) {
            (Some(test), Some(guard)) => Some(binary(BinaryOp::And, test, guard)),
            (test, guard) => test.or(guard),
        };
        rest = Some(match test {
            None => arm.body,
            Some(condition) => vec![Stmt::If {
                condition,
                then_block: arm.body,
                else_block: rest,
            }],
        });
    }
    rest.unwrap_or_default()
}

/// The test of a pattern. `None`: it matches every value.
fn pattern_test(pattern: &Pattern, subject: &str) -> Option<Expr> {
    let compare = |op, literal: &Literal| {
        binary(
            op,
            Expr::Variable(subject.to_string()),
            Expr::Literal(literal.clone()),
        )
    };
    match pattern {
        Pattern::Literal(literal) => Some(compare(BinaryOp::Eq, literal)),
        Pattern::Range {
            start,
            end,
            inclusive,
        } => {
            let last = if *inclusive {
                BinaryOp::Le
            } else {
                BinaryOp::Lt
            };
            Some(binary(
                BinaryOp::And,
                compare(BinaryOp::Ge, start),
                compare(last, end),
            ))
        }
        _ => None,
    }
}

fn binary(op: BinaryOp, left: Expr, right: Expr) -> Expr {
    Expr::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
    }
}
