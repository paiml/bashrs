//! Refuses names that the script would not know (#1503).
//!
//! The parser skips `const`, `enum` and `struct`, so `N` or `Color::Red` would become a variable
//! that is never set, and `Some(x)` a command that does not exist.

use super::walk;
use crate::ast::restricted::Pattern;
use crate::ast::{Expr, Function, RestrictedAst, Stmt};
use crate::models::{Error, Result};
use std::collections::HashSet;

/// Checks a program that comes from source text. An AST that a caller builds may use free names.
pub(crate) fn check(ast: &RestrictedAst) -> Result<()> {
    let functions: HashSet<&str> = ast.functions.iter().map(|f| f.name.as_str()).collect();
    let reached = reached_functions(ast);
    for function in &ast.functions {
        if let Some(why) = refused_name(function) {
            return Err(Error::Validation(format!(
                "Unsupported function name `{}`: {why}",
                function.name
            )));
        }
        if !reached.contains(function.name.as_str()) {
            continue;
        }
        let mut known: HashSet<&str> = function.params.iter().map(|p| p.name.as_str()).collect();
        bound_names(&function.body, &mut known);
        let mut error = None;
        walk::each_expr_of(&function.body, &mut |expr| {
            if error.is_none() {
                error = unknown_name(expr, &known, &functions);
            }
        });
        if let Some(what) = error {
            return Err(Error::Validation(format!(
                "In the function `{}`: {what}",
                function.name
            )));
        }
    }
    Ok(())
}

/// Why the script cannot have a function with this name (#1505).
fn refused_name(function: &Function) -> Option<&'static str> {
    match function.name.as_str() {
        "case" | "coproc" | "do" | "done" | "elif" | "esac" | "fi" | "function" | "local"
        | "select" | "source" | "then" | "time" | "until" => {
            Some("it is a word of the shell, and not every shell can define it")
        }
        // An empty function only declares a command for the Rust compiler.
        "echo" | "printf" | "rm" | "seq" | "test" if !function.body.is_empty() => {
            Some("the script itself uses this command")
        }
        _ => None,
    }
}

/// The functions that a run can come to. A method of an `impl` block, for one, is never called.
pub(super) fn reached_functions(ast: &RestrictedAst) -> HashSet<&str> {
    let mut reached = HashSet::new();
    let mut open = vec![ast.entry_point.as_str()];
    while let Some(name) = open.pop() {
        if !reached.insert(name) {
            continue;
        }
        for function in ast.functions.iter().filter(|f| f.name == name) {
            walk::each_expr_of(&function.body, &mut |expr| {
                if let Expr::FunctionCall { name, .. } = expr {
                    open.push(name);
                }
            });
        }
    }
    reached
}

fn unknown_name(expr: &Expr, known: &HashSet<&str>, functions: &HashSet<&str>) -> Option<String> {
    match expr {
        Expr::Variable(name) if !known.contains(name.as_str()) => Some(format!(
            "unknown variable `{name}`. A `const`, an enum value and the name of a function have no \
             form in the shell. Use `let`"
        )),
        Expr::FunctionCall { name, .. }
            if name.starts_with(char::is_uppercase)
                && !name.contains("::")
                && !functions.contains(name.as_str()) =>
        {
            Some(format!(
                "unsupported constructor `{name}(...)`. The shell has no `Option`, `Result` or \
                 struct"
            ))
        }
        _ => None,
    }
}

/// Every name that `block` binds, at any depth.
pub(super) fn bound_names<'a>(block: &'a [Stmt], names: &mut HashSet<&'a str>) {
    for stmt in block {
        match stmt {
            Stmt::Let { name, .. } => {
                names.insert(name);
            }
            Stmt::For {
                pattern: Pattern::Variable(name),
                ..
            } => {
                names.insert(name);
            }
            Stmt::Match { arms, .. } => names.extend(arms.iter().filter_map(|arm| {
                if let Pattern::Variable(name) = &arm.pattern {
                    Some(name.as_str())
                } else {
                    None
                }
            })),
            _ => {}
        }
        for expr in walk::exprs(stmt) {
            walk::each_expr(expr, &mut |e| {
                if let Expr::Block(inner) = e {
                    bound_names(inner, names);
                }
            });
        }
        for inner in walk::blocks(stmt) {
            bound_names(inner, names);
        }
    }
}
