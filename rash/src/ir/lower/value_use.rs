//! A function whose value nobody reads becomes a function without a value (#1464).
//!
//! A shell function returns its value on stdout. In `f(1);` Rust drops the value, the shell prints
//! it. So a function that is only called like this must not write a value at all, and what it prints
//! is then its output, as in Rust. If another call reads the value, the dropped value of this one
//! goes into a variable that nobody reads.

use super::walk;
use crate::ast::restricted::{Function, Type};
use crate::ast::{Expr, RestrictedAst, Stmt};
use std::collections::HashSet;

/// Holds the values that the program drops.
const DROPPED: &str = "_dropped";

pub(super) fn drop_unread_values(ast: &mut RestrictedAst) {
    let entry = ast.entry_point.clone();
    // `return p(x);` is Rust where both functions have no value.
    for function in ast
        .functions
        .iter_mut()
        .filter(|f| !returns_value(f, &entry))
    {
        drop_returns(&mut function.body);
    }
    // A function without a value drops the value of its last call, which can free the next one.
    while let Some(index) = unread_function(ast, &entry) {
        let function = &mut ast.functions[index];
        function.return_type = Type::Void;
        drop_returns(&mut function.body);
    }
    let with_value: HashSet<String> = ast
        .functions
        .iter()
        .filter(|f| returns_value(f, &entry))
        .map(|f| f.name.clone())
        .collect();
    for function in &mut ast.functions {
        let is_value = with_value.contains(&function.name);
        catch_dropped(&mut function.body, is_value, &with_value);
    }
}

fn returns_value(function: &Function, entry: &str) -> bool {
    function.name != entry && !matches!(function.return_type, Type::Void)
}

/// A function that returns a value, is called, and whose value no call reads.
fn unread_function(ast: &RestrictedAst, entry: &str) -> Option<usize> {
    let mut read = HashSet::new();
    let mut called = HashSet::new();
    for function in &ast.functions {
        read_calls(&function.body, returns_value(function, entry), &mut read);
        walk::each_expr_of(&function.body, &mut |expr| {
            if let Expr::FunctionCall { name, .. } = expr {
                called.insert(name.as_str());
            }
        });
    }
    ast.functions.iter().position(|f| {
        let name = f.name.as_str();
        returns_value(f, entry) && called.contains(name) && !read.contains(name)
    })
}

/// Collects the calls whose value is read. `is_value`: the last statement of the block is the value
/// of the function.
fn read_calls<'a>(block: &'a [Stmt], is_value: bool, read: &mut HashSet<&'a str>) {
    for (i, stmt) in block.iter().enumerate() {
        let is_value = is_value && i + 1 == block.len();
        let mut see = |expr: &'a Expr| {
            if let Expr::FunctionCall { name, .. } = expr {
                read.insert(name.as_str());
            }
        };
        match stmt {
            Stmt::Expr(call @ Expr::FunctionCall { .. }) if !is_value => {
                for arg in walk::operands(call) {
                    walk::each_operand(arg, &mut see);
                }
            }
            _ => {
                for expr in walk::exprs(stmt) {
                    walk::each_operand(expr, &mut see);
                }
            }
        }
        let block_is_value = block_receives_value(stmt, is_value);
        for inner in walk::blocks(stmt) {
            read_calls(inner, block_is_value, read);
        }
        for inner in walk::value_blocks(stmt) {
            read_calls(inner, true, read);
        }
    }
}

/// `return v;` becomes `v; return;`.
fn drop_returns(block: &mut Vec<Stmt>) {
    let mut out = Vec::with_capacity(block.len());
    for mut stmt in std::mem::take(block) {
        for inner in walk::blocks_mut(&mut stmt) {
            drop_returns(inner);
        }
        if let Stmt::Return(value @ Some(_)) = &mut stmt {
            if let Some(mut value) = value.take().filter(has_call) {
                let branch = super::hoist::as_if_stmt(&mut value, super::hoist::value_block);
                out.push(branch.unwrap_or(Stmt::Expr(value)));
            }
        }
        out.push(stmt);
    }
    *block = out;
}

fn block_receives_value(stmt: &Stmt, is_value: bool) -> bool {
    is_value && !matches!(stmt, Stmt::For { .. } | Stmt::While { .. })
}

fn has_call(expr: &Expr) -> bool {
    walk::any_expr(expr, &|e| {
        matches!(e, Expr::FunctionCall { name, .. } if !name.starts_with("__"))
            || matches!(e, Expr::MethodCall { .. })
    })
}

/// `f(1);` becomes `_dropped = f(1);` for each `f` in `with_value`.
fn catch_dropped(block: &mut [Stmt], is_value: bool, with_value: &HashSet<String>) {
    let len = block.len();
    for (i, stmt) in block.iter_mut().enumerate() {
        let is_value = is_value && i + 1 == len;
        let block_is_value = block_receives_value(stmt, is_value);
        for inner in walk::blocks_mut(stmt) {
            catch_dropped(inner, block_is_value, with_value);
        }
        for inner in walk::value_blocks_mut(stmt) {
            catch_dropped(inner, true, with_value);
        }
        let Stmt::Expr(value) = stmt else {
            continue;
        };
        let dropped = matches!(value, Expr::FunctionCall { name, .. } if with_value.contains(name));
        if dropped && !is_value {
            *stmt = Stmt::Let {
                name: DROPPED.to_string(),
                value: std::mem::replace(value, Expr::PositionalArgs),
                declaration: false,
            };
        }
    }
}
