//! Runtime panic guards for division/modulo by zero and out-of-range array indexing (#1509).
//!
//! Where a Rust program panics (exit status 101), a POSIX shell script otherwise prints a shell
//! error inside a subshell and continues with status 0, or reads/writes an out-of-bounds element.
//!
//! This pass runs after `exits::check` and before `scope::separate`:
//! 1. Guards dynamic (or literal-zero) `/` and `%` divisors with `exit 101`.
//! 2. Guards dynamic (or out-of-range literal) array index reads against flow- and scope-sensitive
//!    array lengths with `exit 101` (writes are guarded by the wildcard arm of `convert_set_element`).
//! 3. Hoists calls to fallible value-returning functions into `let _call_N = __checked_call(f(..))`
//!    so `|| exit "$?"` propagates status 101 out of `$(...)` across `sh`, `dash`, and `bash`.

use super::walk;
use crate::ast::restricted::{BinaryOp, Literal, Pattern, Type, UnaryOp};
use crate::ast::{Expr, RestrictedAst, Stmt};
use std::collections::{HashMap, HashSet};

const PANIC_EXIT_CODE: u32 = 101;
const CHECKED_CALL: &str = "__checked_call";
const RESERVED_PREFIXES: [&str; 5] = ["_div_", "_idx_", "_lhs_", "_call_", "_sc_"];

#[derive(Clone)]
struct ArrayInfo {
    len: usize,
    sample: Option<Literal>,
}

fn record_reserved_suffix(name: &str, next: &mut usize) {
    for prefix in RESERVED_PREFIXES {
        if let Some(rest) = name.strip_prefix(prefix) {
            if let Ok(n) = rest.parse::<usize>() {
                *next = (*next).max(n);
            }
        }
    }
}

fn scan_block_names(block: &[Stmt], next: &mut usize) {
    for stmt in block {
        match stmt {
            Stmt::Let { name, .. } => record_reserved_suffix(name, next),
            Stmt::For {
                pattern: Pattern::Variable(name),
                ..
            } => record_reserved_suffix(name, next),
            _ => {}
        }
        for expr in walk::exprs(stmt) {
            walk::each_operand(expr, &mut |e| match e {
                Expr::Variable(name) => record_reserved_suffix(name, next),
                Expr::Block(inner) => scan_block_names(inner, next),
                _ => {}
            });
        }
        for inner in walk::blocks(stmt) {
            scan_block_names(inner, next);
        }
    }
}

fn advance_next_past_existing(ast: &RestrictedAst, next: &mut usize) {
    for function in &ast.functions {
        for param in &function.params {
            record_reserved_suffix(&param.name, next);
        }
        scan_block_names(&function.body, next);
    }
}

pub(super) fn rewrite(ast: &mut RestrictedAst, next: &mut usize) {
    advance_next_past_existing(ast, next);
    for function in &mut ast.functions {
        let mut arrays = HashMap::new();
        guard_block(&mut function.body, &mut arrays, next);
    }

    let fallible = fallible_value_functions(ast);
    if !fallible.is_empty() {
        for function in &mut ast.functions {
            hoist_fallible_block(&mut function.body, &fallible, next);
        }
    }
}

fn panic_exit_stmt() -> Stmt {
    Stmt::Expr(Expr::FunctionCall {
        name: "exit".to_string(),
        args: vec![Expr::Literal(Literal::U32(PANIC_EXIT_CODE))],
    })
}

fn literal_int(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::Literal(Literal::U16(n)) => Some(i64::from(*n)),
        Expr::Literal(Literal::U32(n)) => Some(i64::from(*n)),
        Expr::Literal(Literal::I32(n)) => Some(i64::from(*n)),
        Expr::Unary {
            op: UnaryOp::Neg,
            operand,
        } => literal_int(operand).and_then(i64::checked_neg),
        _ => None,
    }
}

fn is_nonzero_literal(expr: &Expr) -> bool {
    literal_int(expr).is_some_and(|n| n != 0)
}

fn is_user_call(expr: &Expr) -> bool {
    matches!(expr, Expr::FunctionCall { name, .. } if !name.starts_with("__"))
}

fn expr_needs_guard(expr: &Expr, arrays: &HashMap<String, ArrayInfo>) -> bool {
    let mut needed = false;
    walk::each_expr(expr, &mut |e| match e {
        Expr::Binary {
            op: BinaryOp::Div | BinaryOp::Rem,
            right,
            ..
        } if !is_nonzero_literal(right) => {
            needed = true;
        }
        Expr::Index { object, index } => {
            if let Expr::Variable(arr_name) = object.as_ref() {
                if let Some(info) = arrays.get(arr_name) {
                    let provably_in_bounds =
                        literal_int(index).is_some_and(|k| k >= 0 && (k as usize) < info.len);
                    if !provably_in_bounds {
                        needed = true;
                    }
                }
            }
        }
        _ => {}
    });
    needed
}

fn expr_has_fallible_call(expr: &Expr, fallible: &HashSet<String>) -> bool {
    walk::any_expr(
        expr,
        &|e| matches!(e, Expr::FunctionCall { name, .. } if fallible.contains(name)),
    )
}

fn hoist_sibling_calls(earlier: &mut [&mut Expr], prefix: &mut Vec<Stmt>, next: &mut usize) {
    for operand in earlier {
        if walk::any_expr(operand, &is_user_call) {
            *next += 1;
            let lhs_var = format!("_lhs_{}", *next);
            let lhs_expr = std::mem::replace(*operand, Expr::Variable(lhs_var.clone()));
            prefix.push(Stmt::Let {
                name: lhs_var,
                value: lhs_expr,
                declaration: true,
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Pass 1: division/modulo and array-read bounds guards
// ---------------------------------------------------------------------------

fn guard_while_stmt(
    condition: &mut Expr,
    body: &mut Vec<Stmt>,
    arrays: &HashMap<String, ArrayInfo>,
    next: &mut usize,
) {
    let mut child_arrays = arrays.clone();
    if !expr_needs_guard(condition, &child_arrays) {
        guard_blocks_in_expr(condition, &child_arrays, next);
        guard_block(body, &mut child_arrays, next);
        return;
    }
    let mut cond_prefix = Vec::new();
    guard_expr(condition, &child_arrays, &mut cond_prefix, next);
    if cond_prefix.is_empty() {
        guard_block(body, &mut child_arrays, next);
        return;
    }
    let orig_cond = std::mem::replace(condition, Expr::Literal(Literal::Bool(true)));
    let mut new_body = Vec::with_capacity(cond_prefix.len() + 1 + body.len());
    new_body.extend(cond_prefix);
    new_body.push(Stmt::If {
        condition: Expr::Unary {
            op: UnaryOp::Not,
            operand: Box::new(orig_cond),
        },
        then_block: vec![Stmt::Break],
        else_block: None,
    });
    let mut orig_body = std::mem::take(body);
    guard_block(&mut orig_body, &mut child_arrays, next);
    new_body.extend(orig_body);
    *body = new_body;
}

fn update_array_info(stmt: &Stmt, arrays: &mut HashMap<String, ArrayInfo>) {
    let Stmt::Let { name, value, .. } = stmt else {
        return;
    };
    match value {
        Expr::Array(elems) => {
            let sample = match elems.first() {
                Some(Expr::Literal(lit)) => Some(lit.clone()),
                _ => None,
            };
            arrays.insert(
                name.clone(),
                ArrayInfo {
                    len: elems.len(),
                    sample,
                },
            );
        }
        Expr::Variable(source) => {
            if let Some(info) = arrays.get(source).cloned() {
                arrays.insert(name.clone(), info);
            } else {
                arrays.remove(name);
            }
        }
        _ => {
            arrays.remove(name);
        }
    }
}

fn guard_block(block: &mut Vec<Stmt>, arrays: &mut HashMap<String, ArrayInfo>, next: &mut usize) {
    let mut out = Vec::with_capacity(block.len());
    for mut stmt in std::mem::take(block) {
        if let Stmt::While {
            condition, body, ..
        } = &mut stmt
        {
            guard_while_stmt(condition, body, arrays, next);
            out.push(stmt);
            continue;
        }
        let mut prefix = Vec::new();
        match &mut stmt {
            Stmt::Let { value, .. } | Stmt::Return(Some(value)) | Stmt::Expr(value) => {
                guard_expr(value, arrays, &mut prefix, next);
            }
            Stmt::If { condition, .. } => {
                guard_expr(condition, arrays, &mut prefix, next);
            }
            Stmt::Match { scrutinee, arms } => {
                guard_expr(scrutinee, arrays, &mut prefix, next);
                for guard in arms.iter_mut().filter_map(|arm| arm.guard.as_mut()) {
                    guard_blocks_in_expr(guard, arrays, next);
                }
            }
            Stmt::For { iter, .. } => {
                guard_expr(iter, arrays, &mut prefix, next);
            }
            Stmt::While { .. } | Stmt::Return(None) | Stmt::Break | Stmt::Continue => {}
        }
        for inner in walk::blocks_mut(&mut stmt) {
            let mut child = arrays.clone();
            guard_block(inner, &mut child, next);
        }
        // Update flow-sensitive array lengths AFTER guarding the RHS and inner blocks.
        update_array_info(&stmt, arrays);
        out.extend(prefix);
        out.push(stmt);
    }
    *block = out;
}

fn guard_operands_in_order(
    operands: &mut [&mut Expr],
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    for i in 0..operands.len() {
        let mut op_prefix = Vec::new();
        guard_expr(operands[i], arrays, &mut op_prefix, next);
        if !op_prefix.is_empty() && i > 0 {
            hoist_sibling_calls(&mut operands[..i], prefix, next);
        }
        prefix.extend(op_prefix);
    }
}

fn guard_short_circuit(
    is_and: bool,
    left: &mut Expr,
    right: &mut Expr,
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) -> Option<Expr> {
    guard_expr(left, arrays, prefix, next);
    if !expr_needs_guard(right, arrays) {
        guard_blocks_in_expr(right, arrays, next);
        return None;
    }
    *next += 1;
    let sc_var = format!("_sc_{}", *next);
    let lhs_expr = std::mem::replace(left, Expr::PositionalArgs);
    let rhs_expr = std::mem::replace(right, Expr::PositionalArgs);
    prefix.push(Stmt::Let {
        name: sc_var.clone(),
        value: lhs_expr,
        declaration: true,
    });
    let mut branch_body = vec![Stmt::Let {
        name: sc_var.clone(),
        value: rhs_expr,
        declaration: false,
    }];
    let mut child_arrays = arrays.clone();
    guard_block(&mut branch_body, &mut child_arrays, next);
    let branch_cond = if is_and {
        Expr::Variable(sc_var.clone())
    } else {
        Expr::Unary {
            op: UnaryOp::Not,
            operand: Box::new(Expr::Variable(sc_var.clone())),
        }
    };
    prefix.push(Stmt::If {
        condition: branch_cond,
        then_block: branch_body,
        else_block: None,
    });
    Some(Expr::Variable(sc_var))
}

fn guard_method_call(
    receiver: &mut Expr,
    method: &str,
    args: &mut [Expr],
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    if method == "unwrap_or_else" {
        guard_expr(receiver, arrays, prefix, next);
        for arg in args {
            guard_lazy_arm(arg, arrays, next);
        }
    } else {
        let mut all: Vec<&mut Expr> = std::iter::once(receiver).chain(args.iter_mut()).collect();
        guard_operands_in_order(&mut all, arrays, prefix, next);
    }
}

fn guard_div_rem(
    left: &mut Expr,
    right: &mut Expr,
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    guard_expr(left, arrays, prefix, next);
    if is_nonzero_literal(right) {
        return;
    }
    if walk::any_expr(left, &is_user_call) {
        *next += 1;
        let lhs_var = format!("_lhs_{}", *next);
        let lhs_expr = std::mem::replace(left, Expr::Variable(lhs_var.clone()));
        prefix.push(Stmt::Let {
            name: lhs_var,
            value: lhs_expr,
            declaration: true,
        });
    }
    if literal_int(right) == Some(0) {
        prefix.push(panic_exit_stmt());
        // Replace dead-code divisor so the shell never evaluates `/ 0`.
        *right = Expr::Literal(Literal::U32(1));
        return;
    }
    guard_expr(right, arrays, prefix, next);
    let div_var = match right {
        Expr::Variable(v) => v.clone(),
        _ => {
            *next += 1;
            let tmp = format!("_div_{}", *next);
            let rhs_expr = std::mem::replace(right, Expr::Variable(tmp.clone()));
            prefix.push(Stmt::Let {
                name: tmp.clone(),
                value: rhs_expr,
                declaration: true,
            });
            tmp
        }
    };
    prefix.push(Stmt::If {
        condition: Expr::Binary {
            op: BinaryOp::Eq,
            left: Box::new(Expr::Variable(div_var)),
            right: Box::new(Expr::Literal(Literal::I32(0))),
        },
        then_block: vec![panic_exit_stmt()],
        else_block: None,
    });
}

fn emit_index_bounds_check(index: &mut Expr, len: usize, prefix: &mut Vec<Stmt>, next: &mut usize) {
    let idx_var = match index {
        Expr::Variable(v) => v.clone(),
        _ => {
            *next += 1;
            let tmp = format!("_idx_{}", *next);
            let idx_expr = std::mem::replace(index, Expr::Variable(tmp.clone()));
            prefix.push(Stmt::Let {
                name: tmp.clone(),
                value: idx_expr,
                declaration: true,
            });
            tmp
        }
    };
    let len_lit = u32::try_from(len).unwrap_or(u32::MAX);
    prefix.push(Stmt::If {
        condition: Expr::Binary {
            op: BinaryOp::Or,
            left: Box::new(Expr::Binary {
                op: BinaryOp::Lt,
                left: Box::new(Expr::Variable(idx_var.clone())),
                right: Box::new(Expr::Literal(Literal::I32(0))),
            }),
            right: Box::new(Expr::Binary {
                op: BinaryOp::Ge,
                left: Box::new(Expr::Variable(idx_var)),
                right: Box::new(Expr::Literal(Literal::U32(len_lit))),
            }),
        },
        then_block: vec![panic_exit_stmt()],
        else_block: None,
    });
}

fn guard_index(
    object: &mut Expr,
    index: &mut Expr,
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) -> Option<Expr> {
    {
        let mut pair = [object as &mut Expr, index as &mut Expr];
        guard_operands_in_order(&mut pair, arrays, prefix, next);
    }
    let Expr::Variable(arr_name) = object else {
        return None;
    };
    let info = arrays.get(arr_name)?;
    let fallback = || Expr::Literal(info.sample.clone().unwrap_or(Literal::U32(0)));
    if let Some(k) = literal_int(index) {
        if k >= 0 && (k as usize) < info.len {
            return None;
        }
        prefix.push(panic_exit_stmt());
        // Replace dead-code index expression so the shell never references an unbound
        // element variable (including for empty arrays), preserving element literal type.
        return Some(fallback());
    }
    if info.len == 0 {
        if walk::any_expr(index, &is_user_call) {
            *next += 1;
            let tmp = format!("_idx_{}", *next);
            let idx_expr = std::mem::replace(index, Expr::PositionalArgs);
            prefix.push(Stmt::Let {
                name: tmp,
                value: idx_expr,
                declaration: true,
            });
        }
        prefix.push(panic_exit_stmt());
        return Some(fallback());
    }
    emit_index_bounds_check(index, info.len, prefix, next);
    None
}

fn guard_expr(
    expr: &mut Expr,
    arrays: &HashMap<String, ArrayInfo>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    match expr {
        Expr::Binary {
            op: op @ (BinaryOp::And | BinaryOp::Or),
            left,
            right,
        } => {
            let is_and = matches!(op, BinaryOp::And);
            if let Some(replacement) =
                guard_short_circuit(is_and, left.as_mut(), right.as_mut(), arrays, prefix, next)
            {
                *expr = replacement;
            }
        }
        Expr::FunctionCall { name, args } if name == "__if_expr" => {
            if let Some(cond) = args.first_mut() {
                guard_expr(cond, arrays, prefix, next);
            }
            // Never hoist guards out of branch arms; guard each arm lazily in its own block.
            for arm in args.iter_mut().skip(1) {
                guard_lazy_arm(arm, arrays, next);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
        } => {
            guard_method_call(receiver.as_mut(), method, args, arrays, prefix, next);
        }
        Expr::Binary {
            op: BinaryOp::Div | BinaryOp::Rem,
            left,
            right,
        } => {
            guard_div_rem(left.as_mut(), right.as_mut(), arrays, prefix, next);
        }
        Expr::Index { object, index } => {
            if let Some(replacement) =
                guard_index(object.as_mut(), index.as_mut(), arrays, prefix, next)
            {
                *expr = replacement;
            }
        }
        Expr::Block(inner) => {
            let mut child = arrays.clone();
            guard_block(inner, &mut child, next);
        }
        _ => {
            let mut operands = walk::operands_mut(expr);
            guard_operands_in_order(&mut operands, arrays, prefix, next);
        }
    }
}

// ---------------------------------------------------------------------------
// Pass 2: interprocedural fallible-call hoisting and status propagation
// ---------------------------------------------------------------------------

fn function_can_panic_locally(body: &[Stmt]) -> bool {
    let mut local_panic = false;
    walk::each_expr_of(body, &mut |expr| match expr {
        Expr::FunctionCall { name, args } => {
            if name == "__set_element"
                || (name == "exit" && matches!(args.as_slice(), [Expr::Literal(Literal::U32(101))]))
            {
                local_panic = true;
            }
        }
        Expr::Binary {
            op: BinaryOp::Div | BinaryOp::Rem,
            right,
            ..
        } if !is_nonzero_literal(right) => {
            local_panic = true;
        }
        Expr::Index { index, .. } if literal_int(index).is_none() => {
            local_panic = true;
        }
        _ => {}
    });
    local_panic
}

fn function_calls_any(body: &[Stmt], targets: &HashSet<String>) -> bool {
    let mut found = false;
    walk::each_expr_of(body, &mut |expr| {
        if let Expr::FunctionCall { name, .. } = expr {
            if targets.contains(name) {
                found = true;
            }
        }
    });
    found
}

fn fallible_value_functions(ast: &RestrictedAst) -> HashSet<String> {
    let mut can_panic: HashSet<String> = ast
        .functions
        .iter()
        .filter(|f| function_can_panic_locally(&f.body))
        .map(|f| f.name.clone())
        .collect();

    loop {
        let before = can_panic.len();
        for function in &ast.functions {
            if !can_panic.contains(&function.name) && function_calls_any(&function.body, &can_panic)
            {
                can_panic.insert(function.name.clone());
            }
        }
        if can_panic.len() == before {
            break;
        }
    }

    ast.functions
        .iter()
        .filter(|f| {
            f.name != ast.entry_point
                && !matches!(f.return_type, Type::Void)
                && can_panic.contains(&f.name)
        })
        .map(|f| f.name.clone())
        .collect()
}

fn hoist_while_stmt(
    condition: &mut Expr,
    body: &mut Vec<Stmt>,
    fallible: &HashSet<String>,
    next: &mut usize,
) {
    if !expr_has_fallible_call(condition, fallible) {
        hoist_blocks_in_expr(condition, fallible, next);
        hoist_fallible_block(body, fallible, next);
        return;
    }
    let mut cond_prefix = Vec::new();
    hoist_fallible_expr(condition, fallible, &mut cond_prefix, next);
    if cond_prefix.is_empty() {
        hoist_fallible_block(body, fallible, next);
        return;
    }
    let orig_cond = std::mem::replace(condition, Expr::Literal(Literal::Bool(true)));
    let mut new_body = Vec::with_capacity(cond_prefix.len() + 1 + body.len());
    new_body.extend(cond_prefix);
    new_body.push(Stmt::If {
        condition: Expr::Unary {
            op: UnaryOp::Not,
            operand: Box::new(orig_cond),
        },
        then_block: vec![Stmt::Break],
        else_block: None,
    });
    let mut orig_body = std::mem::take(body);
    hoist_fallible_block(&mut orig_body, fallible, next);
    new_body.extend(orig_body);
    *body = new_body;
}

fn hoist_let_value(
    value: &mut Expr,
    fallible: &HashSet<String>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    if let Expr::FunctionCall { name, args } = value {
        if fallible.contains(name) {
            let mut arg_refs: Vec<&mut Expr> = args.iter_mut().collect();
            hoist_operands_in_order(&mut arg_refs, fallible, prefix, next);
            let call = std::mem::replace(value, Expr::PositionalArgs);
            *value = Expr::FunctionCall {
                name: CHECKED_CALL.to_string(),
                args: vec![call],
            };
            return;
        }
    }
    hoist_fallible_expr(value, fallible, prefix, next);
}

fn hoist_fallible_block(block: &mut Vec<Stmt>, fallible: &HashSet<String>, next: &mut usize) {
    let mut out = Vec::with_capacity(block.len());
    for mut stmt in std::mem::take(block) {
        if let Stmt::While {
            condition, body, ..
        } = &mut stmt
        {
            hoist_while_stmt(condition, body, fallible, next);
            out.push(stmt);
            continue;
        }
        let mut prefix = Vec::new();
        match &mut stmt {
            Stmt::Let { value, .. } => {
                hoist_let_value(value, fallible, &mut prefix, next);
            }
            Stmt::Return(Some(value)) | Stmt::Expr(value) => {
                hoist_fallible_expr(value, fallible, &mut prefix, next);
            }
            Stmt::If { condition, .. } => {
                hoist_fallible_expr(condition, fallible, &mut prefix, next);
            }
            Stmt::Match { scrutinee, arms } => {
                hoist_fallible_expr(scrutinee, fallible, &mut prefix, next);
                for guard in arms.iter_mut().filter_map(|arm| arm.guard.as_mut()) {
                    hoist_blocks_in_expr(guard, fallible, next);
                }
            }
            Stmt::For { iter, .. } => {
                hoist_fallible_expr(iter, fallible, &mut prefix, next);
            }
            Stmt::While { .. } | Stmt::Return(None) | Stmt::Break | Stmt::Continue => {}
        }
        for inner in walk::blocks_mut(&mut stmt) {
            hoist_fallible_block(inner, fallible, next);
        }
        out.extend(prefix);
        out.push(stmt);
    }
    *block = out;
}

fn hoist_operands_in_order(
    operands: &mut [&mut Expr],
    fallible: &HashSet<String>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    for i in 0..operands.len() {
        let mut op_prefix = Vec::new();
        hoist_fallible_expr(operands[i], fallible, &mut op_prefix, next);
        if !op_prefix.is_empty() && i > 0 {
            hoist_sibling_calls(&mut operands[..i], prefix, next);
        }
        prefix.extend(op_prefix);
    }
}

fn hoist_short_circuit(
    is_and: bool,
    left: &mut Expr,
    right: &mut Expr,
    fallible: &HashSet<String>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) -> Option<Expr> {
    hoist_fallible_expr(left, fallible, prefix, next);
    if !expr_has_fallible_call(right, fallible) {
        hoist_blocks_in_expr(right, fallible, next);
        return None;
    }
    *next += 1;
    let sc_var = format!("_sc_{}", *next);
    let lhs_expr = std::mem::replace(left, Expr::PositionalArgs);
    let rhs_expr = std::mem::replace(right, Expr::PositionalArgs);
    prefix.push(Stmt::Let {
        name: sc_var.clone(),
        value: lhs_expr,
        declaration: true,
    });
    let mut branch_body = vec![Stmt::Let {
        name: sc_var.clone(),
        value: rhs_expr,
        declaration: false,
    }];
    hoist_fallible_block(&mut branch_body, fallible, next);
    let branch_cond = if is_and {
        Expr::Variable(sc_var.clone())
    } else {
        Expr::Unary {
            op: UnaryOp::Not,
            operand: Box::new(Expr::Variable(sc_var.clone())),
        }
    };
    prefix.push(Stmt::If {
        condition: branch_cond,
        then_block: branch_body,
        else_block: None,
    });
    Some(Expr::Variable(sc_var))
}

fn hoist_fallible_expr(
    expr: &mut Expr,
    fallible: &HashSet<String>,
    prefix: &mut Vec<Stmt>,
    next: &mut usize,
) {
    match expr {
        Expr::Binary {
            op: op @ (BinaryOp::And | BinaryOp::Or),
            left,
            right,
        } => {
            let is_and = matches!(op, BinaryOp::And);
            if let Some(replacement) = hoist_short_circuit(
                is_and,
                left.as_mut(),
                right.as_mut(),
                fallible,
                prefix,
                next,
            ) {
                *expr = replacement;
            }
        }
        Expr::FunctionCall { name, args } if name == "__if_expr" => {
            if let Some(cond) = args.first_mut() {
                hoist_fallible_expr(cond, fallible, prefix, next);
            }
            for arm in args.iter_mut().skip(1) {
                hoist_lazy_arm(arm, fallible, next);
            }
        }
        Expr::MethodCall {
            receiver,
            method,
            args,
        } => {
            if method == "unwrap_or_else" {
                hoist_fallible_expr(receiver, fallible, prefix, next);
                for arg in args {
                    hoist_lazy_arm(arg, fallible, next);
                }
            } else {
                let mut all: Vec<&mut Expr> = std::iter::once(receiver.as_mut())
                    .chain(args.iter_mut())
                    .collect();
                hoist_operands_in_order(&mut all, fallible, prefix, next);
            }
        }
        Expr::FunctionCall { name, args } if fallible.contains(name) => {
            let mut arg_refs: Vec<&mut Expr> = args.iter_mut().collect();
            hoist_operands_in_order(&mut arg_refs, fallible, prefix, next);
            *next += 1;
            let call_var = format!("_call_{}", *next);
            let call = std::mem::replace(expr, Expr::Variable(call_var.clone()));
            prefix.push(Stmt::Let {
                name: call_var,
                value: Expr::FunctionCall {
                    name: CHECKED_CALL.to_string(),
                    args: vec![call],
                },
                declaration: true,
            });
        }
        Expr::Block(inner) => {
            hoist_fallible_block(inner, fallible, next);
        }
        _ => {
            let mut operands = walk::operands_mut(expr);
            hoist_operands_in_order(&mut operands, fallible, prefix, next);
        }
    }
}

fn guard_lazy_arm(arm: &mut Expr, arrays: &HashMap<String, ArrayInfo>, next: &mut usize) {
    if let Expr::Block(inner) = arm {
        let mut child = arrays.clone();
        guard_block(inner, &mut child, next);
    } else if expr_needs_guard(arm, arrays) {
        let inner = std::mem::replace(arm, Expr::PositionalArgs);
        let mut stmts = vec![Stmt::Expr(inner)];
        let mut child = arrays.clone();
        guard_block(&mut stmts, &mut child, next);
        *arm = Expr::Block(stmts);
    } else {
        guard_blocks_in_expr(arm, arrays, next);
    }
}

fn guard_blocks_in_expr(expr: &mut Expr, arrays: &HashMap<String, ArrayInfo>, next: &mut usize) {
    if let Expr::Block(inner) = expr {
        let mut child = arrays.clone();
        guard_block(inner, &mut child, next);
    } else {
        for operand in walk::operands_mut(expr) {
            guard_blocks_in_expr(operand, arrays, next);
        }
    }
}

fn hoist_lazy_arm(arm: &mut Expr, fallible: &HashSet<String>, next: &mut usize) {
    if let Expr::Block(inner) = arm {
        hoist_fallible_block(inner, fallible, next);
    } else if expr_has_fallible_call(arm, fallible) {
        let inner = std::mem::replace(arm, Expr::PositionalArgs);
        let mut stmts = vec![Stmt::Expr(inner)];
        hoist_fallible_block(&mut stmts, fallible, next);
        *arm = Expr::Block(stmts);
    } else {
        hoist_blocks_in_expr(arm, fallible, next);
    }
}

fn hoist_blocks_in_expr(expr: &mut Expr, fallible: &HashSet<String>, next: &mut usize) {
    if let Expr::Block(inner) = expr {
        hoist_fallible_block(inner, fallible, next);
    } else {
        for operand in walk::operands_mut(expr) {
            hoist_blocks_in_expr(operand, fallible, next);
        }
    }
}

#[cfg(test)]
#[path = "guards_tests.rs"]
mod tests;
