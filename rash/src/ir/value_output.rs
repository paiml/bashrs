//! A function that returns a value and also prints has no faithful translation (#1387, #1464).
//!
//! A shell function returns its value on stdout, so its caller reads `x="$(f)"`. What `f` prints
//! lands in the same text, and `x` is then not the value. Such a function is refused.

use crate::ast::restricted::{Function, Type};
use crate::ast::{Expr, RestrictedAst, Stmt};
use crate::models::{Error, Result};
use std::collections::HashSet;

const STDOUT_CALLS: [&str; 6] = [
    "rash_println",
    "rash_print",
    "println",
    "print",
    "echo",
    "printf",
];

/// Refuse every function (the entry point aside) that returns a value and prints to stdout.
pub(super) fn refuse_printing_value_functions(ast: &RestrictedAst) -> Result<()> {
    let printers = printing_functions(ast);
    let refused = ast.functions.iter().find(|f| {
        f.name != ast.entry_point && returns_value(f) && printers.contains(f.name.as_str())
    });
    match refused {
        None => Ok(()),
        Some(f) => Err(Error::IrGeneration(format!(
            "Function `{}` returns a value and also prints to stdout. A shell function returns its \
             value on stdout, so its caller cannot tell the two apart: print from the caller, or \
             use eprintln!",
            f.name
        ))),
    }
}

/// The functions that print to stdout by themselves or through a function that they call.
fn printing_functions(ast: &RestrictedAst) -> HashSet<&str> {
    // A call whose value is dropped prints that value.
    let mut printing_calls: HashSet<&str> = ast
        .functions
        .iter()
        .filter(|f| returns_value(f))
        .map(|f| f.name.as_str())
        .collect();
    let mut printers = HashSet::new();
    loop {
        let found: Vec<&str> = ast
            .functions
            .iter()
            .filter(|f| !printers.contains(f.name.as_str()))
            .filter(|f| block_prints(&f.body, returns_value(f), &printing_calls))
            .map(|f| f.name.as_str())
            .collect();
        if found.is_empty() {
            return printers;
        }
        printers.extend(found.iter().copied());
        printing_calls.extend(found);
    }
}

fn returns_value(function: &Function) -> bool {
    !matches!(function.return_type, Type::Void)
}

/// `is_value`: the last statement of the block is the value of the function, not output.
fn block_prints(block: &[Stmt], is_value: bool, printing_calls: &HashSet<&str>) -> bool {
    block.iter().enumerate().any(|(i, stmt)| {
        let is_value = is_value && i + 1 == block.len();
        stmt_prints(stmt, is_value, printing_calls)
    })
}

fn stmt_prints(stmt: &Stmt, is_value: bool, printing_calls: &HashSet<&str>) -> bool {
    match stmt {
        Stmt::Expr(Expr::FunctionCall { name, .. }) => {
            let name = name.as_str();
            // `echo("x")` as the value of a function: the value is the text that `echo` writes.
            let is_text = is_value && matches!(name, "echo" | "printf");
            (!is_text && STDOUT_CALLS.contains(&name))
                || (!is_value && printing_calls.contains(name))
        }
        Stmt::If {
            then_block,
            else_block,
            ..
        } => {
            block_prints(then_block, is_value, printing_calls)
                || else_block
                    .as_deref()
                    .is_some_and(|block| block_prints(block, is_value, printing_calls))
        }
        Stmt::Match { arms, .. } => arms
            .iter()
            .any(|arm| block_prints(&arm.body, is_value, printing_calls)),
        Stmt::For { body, .. } | Stmt::While { body, .. } => {
            block_prints(body, false, printing_calls)
        }
        _ => false,
    }
}
