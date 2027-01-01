//! An `if` or `match` inside an expression gets a variable of its own (#1503).
//!
//! `p(if c { 1 } else { 2 })` becomes `let _value_1 = if c { 1 } else { 2 }; p(_value_1)`. The shell
//! has no value of a branch, so the conversion to IR took the first one.

use super::walk;
use crate::ast::restricted::{BinaryOp, Literal};
use crate::ast::{Expr, Stmt};
use crate::models::{Error, Result};

/// Moves the branch values of `block` in front of their statements.
pub(super) fn rewrite(block: &mut Vec<Stmt>, next: &mut usize) -> Result<()> {
    let mut out = Vec::with_capacity(block.len());
    for stmt in std::mem::take(block) {
        Hoister {
            out: &mut out,
            next: &mut *next,
            called: false,
        }
        .stmt(stmt)?;
    }
    *block = out;
    Ok(())
}

struct Hoister<'a> {
    /// The statements so far.
    out: &'a mut Vec<Stmt>,
    /// Numbers the variables.
    next: &'a mut usize,
    /// The current statement has a call to the left of the place that is read now.
    called: bool,
}

impl Hoister<'_> {
    fn stmt(&mut self, mut stmt: Stmt) -> Result<()> {
        match &mut stmt {
            Stmt::Let { value, .. } => self.let_value(value)?,
            Stmt::Expr(Expr::Block(inner)) => {
                let inner = std::mem::take(inner);
                return self.block_stmt(inner);
            }
            Stmt::Return(Some(value)) => {
                if let Some(branch) = as_if_stmt(value, returned) {
                    return self.stmt(branch);
                }
                self.operand(value)?;
            }
            Stmt::While { condition, .. } => refuse_values(condition, "the condition of `while`")?,
            Stmt::Match { scrutinee, .. } => self.operand(scrutinee)?,
            stmt => {
                for expr in walk::exprs_mut(stmt) {
                    self.operand(expr)?;
                }
            }
        }
        for inner in walk::blocks_mut(&mut stmt) {
            rewrite(inner, self.next)?;
        }
        self.elements_first(&mut stmt);
        self.out.push(stmt);
        Ok(())
    }

    /// `a = [a[1], a[0]]` sets one element after the other, so it needs a second array.
    fn elements_first(&mut self, stmt: &mut Stmt) {
        let Stmt::Let { name, value, .. } = stmt else {
            return;
        };
        let reads_itself = |e: &Expr| matches!(e, Expr::Variable(read) if read == name);
        if matches!(value, Expr::Array(_)) && walk::any_expr(value, &reads_itself) {
            *self.next += 1;
            let copy = format!("_value_{}", self.next);
            let elements = std::mem::replace(value, Expr::Variable(copy.clone()));
            self.out.push(Stmt::Let {
                name: copy,
                value: elements,
                declaration: true,
            });
        }
    }

    /// `{ … }` as a statement. The parser also writes `let (a, b) = …` like this, and that one binds
    /// its names in the block around it.
    fn block_stmt(&mut self, mut inner: Vec<Stmt>) -> Result<()> {
        let is_tuple =
            matches!(inner.first(), Some(Stmt::Let { name, .. }) if name == "__tuple_tmp");
        rewrite(&mut inner, self.next)?;
        if is_tuple {
            self.out.extend(inner);
        } else {
            self.out.push(Stmt::If {
                condition: Expr::Literal(Literal::Bool(true)),
                then_block: inner,
                else_block: None,
            });
        }
        Ok(())
    }

    /// The value of a `let` may itself be a branch: the conversion to IR has a form for it.
    fn let_value(&mut self, value: &mut Expr) -> Result<()> {
        if let Some(branch) = as_if_stmt(value, value_block) {
            *value = Expr::Block(vec![branch]);
        }
        match value {
            Expr::Block(inner) => {
                refuse_return(inner)?;
                rewrite(inner, self.next)
            }
            value => self.operand(value),
        }
    }

    /// An expression that is evaluated exactly once, before what stands to its right.
    fn operand(&mut self, expr: &mut Expr) -> Result<()> {
        if is_branch(expr) {
            if self.called && walk::any_expr(expr, &is_call) {
                return Err(Error::Validation(
                    "Unsupported `if` or `match` with a call, to the right of another call in one \
                     expression: the calls would change places. Give it a `let` of its own"
                        .to_string(),
                ));
            }
            *self.next += 1;
            let name = format!("_value_{}", self.next);
            let value = std::mem::replace(expr, Expr::Variable(name.clone()));
            return self.stmt(Stmt::Let {
                name,
                value,
                declaration: true,
            });
        }
        match expr {
            Expr::Binary {
                op: BinaryOp::And | BinaryOp::Or,
                left,
                right,
            } => {
                self.operand(left)?;
                refuse_values(right, "the right side of `&&` or `||`")?;
                self.called |= walk::any_expr(right, &is_call);
            }
            Expr::MethodCall { receiver, args, .. } => {
                self.operand(receiver)?;
                for arg in args {
                    refuse_values(arg, "the argument of a method")?;
                    self.called |= walk::any_expr(arg, &is_call);
                }
            }
            _ => {
                for operand in walk::operands_mut(expr) {
                    self.operand(operand)?;
                }
            }
        }
        self.called |= is_call(expr);
        Ok(())
    }
}

fn is_call(expr: &Expr) -> bool {
    matches!(expr, Expr::FunctionCall { name, .. } if !name.starts_with("__"))
}

fn is_branch(expr: &Expr) -> bool {
    matches!(expr, Expr::Block(_))
        || matches!(expr, Expr::FunctionCall { name, .. } if name == "__if_expr")
}

/// `__if_expr(c, a, b)` as a statement. `block` makes the block of a value.
pub(super) fn as_if_stmt(expr: &mut Expr, block: fn(Expr) -> Vec<Stmt>) -> Option<Stmt> {
    let Expr::FunctionCall { name, args } = expr else {
        return None;
    };
    if name != "__if_expr" {
        return None;
    }
    let mut args = std::mem::take(args).into_iter();
    let condition = args.next()?;
    let then_value = args.next()?;
    let else_value = args.next()?;
    Some(Stmt::If {
        condition,
        then_block: block(then_value),
        else_block: Some(block(else_value)),
    })
}

/// A block that ends with `value`.
pub(super) fn value_block(mut value: Expr) -> Vec<Stmt> {
    if let Some(stmt) = as_if_stmt(&mut value, value_block) {
        return vec![stmt];
    }
    match value {
        Expr::Block(block) => block,
        value => vec![Stmt::Expr(value)],
    }
}

fn returned(value: Expr) -> Vec<Stmt> {
    vec![Stmt::Return(Some(value))]
}

/// A block that is a value only sets a variable, so `return` in it would not leave the function.
fn refuse_return(block: &[Stmt]) -> Result<()> {
    for stmt in block {
        if matches!(stmt, Stmt::Return(_)) {
            return Err(Error::Validation(
                "Unsupported `return` inside the value of a `let`. Test the condition in an `if` \
                 before it"
                    .to_string(),
            ));
        }
        for inner in walk::blocks(stmt) {
            refuse_return(inner)?;
        }
        for inner in walk::value_blocks(stmt) {
            refuse_return(inner)?;
        }
    }
    Ok(())
}

fn refuse_values(expr: &Expr, place: &str) -> Result<()> {
    if walk::any_expr(expr, &is_branch) {
        return Err(Error::Validation(format!(
            "Unsupported `if`, `match` or block as a value in {place}. Give it a `let` of its own"
        )));
    }
    Ok(())
}
