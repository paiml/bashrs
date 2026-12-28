//! `exit` in a function that returns a value (#1503).
//!
//! The caller reads the value through `$(f)`, which is a process of its own: `exit` ends that one,
//! and the script goes on. Only `x="$(f)"` passes a failure on, because of `set -e`.

use super::walk;
use crate::ast::restricted::{Literal, Type};
use crate::ast::{Expr, RestrictedAst, Stmt};
use crate::models::{Error, Result};
use std::collections::{HashMap, HashSet};

pub(super) fn check(ast: &RestrictedAst) -> Result<()> {
    let exits = exiting_functions(ast);
    let with_value: HashSet<&str> = ast
        .functions
        .iter()
        .filter(|f| f.name != ast.entry_point && !matches!(f.return_type, Type::Void))
        .map(|f| f.name.as_str())
        .collect();
    let mut problem = None;
    for function in &ast.functions {
        each_captured_call(&function.body, &mut |name, is_whole_let| {
            let Some(always_fails) = exits.get(name).filter(|_| with_value.contains(name)) else {
                return;
            };
            if !(is_whole_let && *always_fails) {
                problem.get_or_insert(name.to_string());
            }
        });
    }
    problem.map_or(Ok(()), |name| {
        Err(Error::IrGeneration(format!(
            "Function `{name}` returns a value and also calls `exit`. A shell function that returns \
             a value runs in a process of its own, so `exit` would end only that one. Call `exit` in \
             the caller, or use a nonzero literal code and write each call as `let x = {name}(...)`"
        )))
    })
}

/// The functions that can end the program, with whether each of these exits has a nonzero literal
/// code.
fn exiting_functions(ast: &RestrictedAst) -> HashMap<&str, bool> {
    let mut exits: HashMap<&str, bool> = HashMap::new();
    loop {
        let before = exits.clone();
        for function in &ast.functions {
            walk::each_expr_of(&function.body, &mut |expr| {
                let Expr::FunctionCall { name, args } = expr else {
                    return;
                };
                let fails = match name.as_str() {
                    "exit" | "std::process::exit" | "process::exit" => Some(is_failure(args)),
                    name => exits.get(name).copied(),
                };
                if let Some(fails) = fails {
                    let all = exits.entry(function.name.as_str()).or_insert(true);
                    *all &= fails;
                }
            });
        }
        if before == exits {
            return exits;
        }
    }
}

fn is_failure(args: &[Expr]) -> bool {
    matches!(args, [Expr::Literal(Literal::U32(1..=255))])
}

/// Calls `see(name, is_whole_let)` for each call that the script writes as `$(name …)`.
fn each_captured_call<'a>(block: &'a [Stmt], see: &mut dyn FnMut(&'a str, bool)) {
    for stmt in block {
        for expr in walk::exprs(stmt) {
            let whole_let = matches!(stmt, Stmt::Let { .. });
            walk::each_expr(expr, &mut |inner| {
                if let Expr::FunctionCall { name, .. } = inner {
                    see(name, whole_let && std::ptr::eq(inner, expr));
                }
            });
        }
        for inner in walk::blocks(stmt) {
            each_captured_call(inner, see);
        }
    }
}
