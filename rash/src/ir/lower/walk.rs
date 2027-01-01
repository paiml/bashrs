//! Walks over the restricted AST that the lowering passes share.

use crate::ast::{Expr, Stmt};

/// The blocks that stand directly in `stmt`, without those inside its expressions.
pub(super) fn blocks(stmt: &Stmt) -> Vec<&Vec<Stmt>> {
    match stmt {
        Stmt::If {
            then_block,
            else_block,
            ..
        } => std::iter::once(then_block).chain(else_block).collect(),
        Stmt::Match { arms, .. } => arms.iter().map(|arm| &arm.body).collect(),
        Stmt::For { body, .. } | Stmt::While { body, .. } => vec![body],
        _ => Vec::new(),
    }
}

/// As [`blocks`], to change them.
pub(super) fn blocks_mut(stmt: &mut Stmt) -> Vec<&mut Vec<Stmt>> {
    match stmt {
        Stmt::If {
            then_block,
            else_block,
            ..
        } => std::iter::once(then_block).chain(else_block).collect(),
        Stmt::Match { arms, .. } => arms.iter_mut().map(|arm| &mut arm.body).collect(),
        Stmt::For { body, .. } | Stmt::While { body, .. } => vec![body],
        _ => Vec::new(),
    }
}

/// The expressions that stand directly in `stmt`, without those of its blocks.
pub(super) fn exprs(stmt: &Stmt) -> Vec<&Expr> {
    match stmt {
        Stmt::Let { value, .. } | Stmt::Expr(value) | Stmt::Return(Some(value)) => vec![value],
        Stmt::If { condition, .. } | Stmt::While { condition, .. } => vec![condition],
        Stmt::Match { scrutinee, arms } => {
            let guards = arms.iter().filter_map(|arm| arm.guard.as_ref());
            std::iter::once(scrutinee).chain(guards).collect()
        }
        Stmt::For { iter, .. } => vec![iter],
        Stmt::Return(None) | Stmt::Break | Stmt::Continue => Vec::new(),
    }
}

/// As [`exprs`], to change them.
pub(super) fn exprs_mut(stmt: &mut Stmt) -> Vec<&mut Expr> {
    match stmt {
        Stmt::Let { value, .. } | Stmt::Expr(value) | Stmt::Return(Some(value)) => vec![value],
        Stmt::If { condition, .. } | Stmt::While { condition, .. } => vec![condition],
        Stmt::Match { scrutinee, arms } => {
            let guards = arms.iter_mut().filter_map(|arm| arm.guard.as_mut());
            std::iter::once(scrutinee).chain(guards).collect()
        }
        Stmt::For { iter, .. } => vec![iter],
        Stmt::Return(None) | Stmt::Break | Stmt::Continue => Vec::new(),
    }
}

/// The operands and arguments of `expr`, in the order in which Rust evaluates them.
/// The statements of a block expression are not among them.
pub(super) fn operands(expr: &Expr) -> Vec<&Expr> {
    match expr {
        Expr::FunctionCall { args, .. } | Expr::Array(args) => args.iter().collect(),
        Expr::Binary { left, right, .. } => vec![left, right],
        Expr::Unary { operand, .. } => vec![operand],
        Expr::MethodCall { receiver, args, .. } => {
            std::iter::once(&**receiver).chain(args).collect()
        }
        Expr::Index { object, index } => vec![object, index],
        Expr::Try { expr } => vec![expr],
        Expr::Range { start, end, .. } => vec![start, end],
        Expr::Literal(_) | Expr::Variable(_) | Expr::Block(_) | Expr::PositionalArgs => Vec::new(),
    }
}

/// As [`operands`], to change them.
pub(super) fn operands_mut(expr: &mut Expr) -> Vec<&mut Expr> {
    match expr {
        Expr::FunctionCall { args, .. } | Expr::Array(args) => args.iter_mut().collect(),
        Expr::Binary { left, right, .. } => vec![left, right],
        Expr::Unary { operand, .. } => vec![operand],
        Expr::MethodCall { receiver, args, .. } => {
            std::iter::once(&mut **receiver).chain(args).collect()
        }
        Expr::Index { object, index } => vec![object, index],
        Expr::Try { expr } => vec![expr],
        Expr::Range { start, end, .. } => vec![start, end],
        Expr::Literal(_) | Expr::Variable(_) | Expr::Block(_) | Expr::PositionalArgs => Vec::new(),
    }
}

/// Calls `see` on `expr` and its operands at any depth, but not inside block expressions.
pub(super) fn each_operand<'a>(expr: &'a Expr, see: &mut dyn FnMut(&'a Expr)) {
    see(expr);
    for operand in operands(expr) {
        each_operand(operand, see);
    }
}

/// The block expressions of `stmt`: the last statement of each one is a value.
pub(super) fn value_blocks(stmt: &Stmt) -> Vec<&Vec<Stmt>> {
    let mut found = Vec::new();
    for expr in exprs(stmt) {
        each_operand(expr, &mut |e| {
            if let Expr::Block(block) = e {
                found.push(block);
            }
        });
    }
    found
}

/// As [`value_blocks`], to change them.
pub(super) fn value_blocks_mut(stmt: &mut Stmt) -> Vec<&mut Vec<Stmt>> {
    fn collect<'a>(expr: &'a mut Expr, found: &mut Vec<&'a mut Vec<Stmt>>) {
        if let Expr::Block(block) = expr {
            found.push(block);
        } else {
            for operand in operands_mut(expr) {
                collect(operand, found);
            }
        }
    }
    let mut found = Vec::new();
    for expr in exprs_mut(stmt) {
        collect(expr, &mut found);
    }
    found
}

/// Calls `see` on `expr` and on every expression inside it, block expressions included.
pub(super) fn each_expr<'a>(expr: &'a Expr, see: &mut dyn FnMut(&'a Expr)) {
    see(expr);
    for operand in operands(expr) {
        each_expr(operand, see);
    }
    if let Expr::Block(block) = expr {
        each_expr_of(block, see);
    }
}

/// Calls `see` on every expression of `block`, at any depth.
pub(super) fn each_expr_of<'a>(block: &'a [Stmt], see: &mut dyn FnMut(&'a Expr)) {
    for stmt in block {
        for expr in exprs(stmt) {
            each_expr(expr, see);
        }
        for inner in blocks(stmt) {
            each_expr_of(inner, see);
        }
    }
}

/// Is there an expression in `expr` for which `test` holds?
pub(super) fn any_expr(expr: &Expr, test: &dyn Fn(&Expr) -> bool) -> bool {
    let mut found = false;
    each_expr(expr, &mut |e| found |= test(e));
    found
}
