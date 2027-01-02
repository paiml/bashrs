//! Lowering passes on the restricted AST, before the conversion to shell IR (#1464, #1503).
//!
//! The shell has no scopes, no values of blocks and one channel for both output and results. Each
//! pass writes one of these differences out, or refuses the form by name.

mod arrays;
pub(super) mod commands;
mod exits;
mod guards;
mod hoist;
mod matches;
pub(super) mod names;
mod rename;
mod scope;
mod value_use;
mod walk;

use crate::ast::RestrictedAst;
use crate::models::Result;

pub(super) fn lower(ast: &RestrictedAst) -> Result<RestrictedAst> {
    for function in &ast.functions {
        arrays::check(function)?;
    }
    let mut ast = ast.clone();
    scope::free_reserved_names(&mut ast);
    let mut next = 0;
    for function in &mut ast.functions {
        matches::rewrite(&mut function.body, &mut next);
        hoist::rewrite(&mut function.body, &mut next)?;
    }
    value_use::drop_unread_values(&mut ast);
    exits::check(&ast)?;
    guards::rewrite(&mut ast, &mut next);
    scope::separate(&mut ast)?;
    Ok(ast)
}
