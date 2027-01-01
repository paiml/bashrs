//! Refuses an index into something that is not an array of the same function (#1503).
//!
//! The elements of the array `a` are the variables `a_0`, `a_1`. A function that gets an array as an
//! argument does not have them. This check runs first, so the error has the name from the source.

use super::walk;
use crate::ast::restricted::Function;
use crate::ast::{Expr, Stmt};
use crate::models::{Error, Result};
use std::collections::HashSet;

pub(super) fn check(function: &Function) -> Result<()> {
    let mut arrays = HashSet::new();
    collect(&function.body, &mut arrays);
    let mut problem = None;
    walk::each_expr_of(&function.body, &mut |expr| {
        if let Some(name) = indexed(expr).filter(|name| !arrays.contains(name)) {
            problem.get_or_insert(name);
        }
    });
    problem.map_or(Ok(()), |name| {
        Err(Error::IrGeneration(format!(
            "Unsupported index expression of `{name}` in the function `{}`: it is not an array of \
             this function. The shell cannot pass an array: pass each element by itself",
            function.name
        )))
    })
}

fn indexed(expr: &Expr) -> Option<&str> {
    let object = match expr {
        Expr::Index { object, .. } => object,
        Expr::FunctionCall { name, args } if name == "__set_element" => args.first()?,
        _ => return None,
    };
    match object {
        Expr::Variable(name) => Some(name),
        _ => None,
    }
}

/// The names that get an array, or a copy of one.
fn collect<'a>(block: &'a [Stmt], arrays: &mut HashSet<&'a str>) {
    for stmt in block {
        if let Stmt::Let { name, value, .. } = stmt {
            let is_array = match value {
                Expr::Array(_) => true,
                Expr::Variable(source) => arrays.contains(source.as_str()),
                _ => false,
            };
            if is_array {
                arrays.insert(name);
            }
        }
        for inner in walk::blocks(stmt)
            .into_iter()
            .chain(walk::value_blocks(stmt))
        {
            collect(inner, arrays);
        }
    }
}
