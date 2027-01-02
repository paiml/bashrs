//! Top-level statement conversion (`convert_stmt`, `convert_stmts`).
//!
//! Extracted from `convert.rs` to reduce per-file complexity.

use super::optimizations::adjust_range_end;
use super::{EffectSet, IrConverter, ShellIR, ShellValue};
use crate::models::Result;

impl IrConverter {
    pub(crate) fn convert_stmt(&self, stmt: &crate::ast::Stmt) -> Result<ShellIR> {
        use crate::ast::Stmt;

        match stmt {
            Stmt::Let {
                name,
                value,
                declaration,
            } => self.convert_let_stmt(name, value, *declaration),
            Stmt::Expr(expr) => self.convert_expr(expr),
            // The lowering has moved a value with a call in front of the `return`.
            Stmt::Return(_) => Ok(ShellIR::Exit {
                code: 0,
                message: None,
            }),
            Stmt::If {
                condition,
                then_block,
                else_block,
            } => self.convert_if_stmt(condition, then_block, else_block.as_deref()),
            Stmt::For {
                pattern,
                iter,
                body,
                ..
            } => self.convert_for_stmt(pattern, iter, body),
            Stmt::Match { scrutinee, arms } => self.convert_match_stmt(scrutinee, arms),
            Stmt::While {
                condition, body, ..
            } => self.convert_while_stmt(condition, body),
            Stmt::Break => Ok(ShellIR::Break),
            Stmt::Continue => Ok(ShellIR::Continue),
        }
    }

    fn convert_checked_let(
        &self,
        name: &str,
        inner: &crate::ast::Expr,
        declaration: bool,
    ) -> Result<ShellIR> {
        let inner_is_bool = self.is_bool_expr(inner);
        let shell_value = self.convert_expr_to_value(inner)?;
        self.arrays.borrow_mut().remove(name);
        self.record_bool_binding(name, inner_is_bool, declaration);
        if declaration {
            self.declared_vars.borrow_mut().insert(name.to_string());
        }
        Ok(ShellIR::CheckedLet {
            name: name.to_string(),
            value: shell_value,
            effects: EffectSet::single(super::Effect::ProcessExec),
        })
    }

    fn try_convert_let_call(
        &self,
        name: &str,
        fn_name: &str,
        args: &[crate::ast::Expr],
        is_bool: bool,
        declaration: bool,
    ) -> Result<Option<ShellIR>> {
        if fn_name == "__checked_call" && args.len() == 1 {
            return self
                .convert_checked_let(name, &args[0], declaration)
                .map(Some);
        }
        if fn_name == "__if_expr" && args.len() == 3 {
            let ir = self.lower_let_if_expr(name, args)?;
            self.record_bool_binding(name, is_bool, declaration);
            return Ok(Some(ir));
        }
        Ok(None)
    }

    fn convert_let_stmt(
        &self,
        name: &str,
        value: &crate::ast::Expr,
        declaration: bool,
    ) -> Result<ShellIR> {
        let is_bool = self.is_bool_expr(value);

        // Handle __checked_call and __if_expr
        if let crate::ast::Expr::FunctionCall {
            name: fn_name,
            args,
        } = value
        {
            if let Some(ir) =
                self.try_convert_let_call(name, fn_name, args, is_bool, declaration)?
            {
                return Ok(ir);
            }
        }

        // Handle array initialization: let arr = [a, b, c]
        if let crate::ast::Expr::Array(elems) = value {
            let array_is_bool = elems.iter().any(|e| self.is_bool_expr(e));
            let ir = self.convert_let_array(name, elems)?;
            self.record_array_binding(name, array_is_bool, declaration);
            return Ok(ir);
        }

        // Handle let x = match/if/block expressions
        if let crate::ast::Expr::Block(block_stmts) = value {
            let ir = self.convert_let_block(name, block_stmts)?;
            self.record_bool_binding(name, is_bool, declaration);
            return Ok(ir);
        }

        // `let b = a;` on an array copies each element.
        if let crate::ast::Expr::Variable(source) = value {
            let length = self.arrays.borrow().get(source).copied();
            if let Some(length) = length {
                return Ok(self.copy_array(source, name, length));
            }
        }

        let shell_value = self.convert_expr_to_value(value)?;
        self.arrays.borrow_mut().remove(name);
        self.record_bool_binding(name, is_bool, declaration);
        if declaration {
            self.declared_vars.borrow_mut().insert(name.to_string());
        }
        Ok(ShellIR::Let {
            name: name.to_string(),
            value: shell_value,
            effects: EffectSet::pure(),
        })
    }

    fn copy_array(&self, source: &str, name: &str, length: usize) -> ShellIR {
        self.arrays.borrow_mut().insert(name.to_string(), length);
        let is_bool = self.bool_arrays.borrow().contains(source);
        self.record_array_binding(name, is_bool, true);
        let copies = (0..length).map(|i| ShellIR::Let {
            name: format!("{name}_{i}"),
            value: ShellValue::Variable(format!("{source}_{i}")),
            effects: EffectSet::pure(),
        });
        ShellIR::Sequence(copies.collect())
    }

    fn convert_let_array(&self, name: &str, elems: &[crate::ast::Expr]) -> Result<ShellIR> {
        let mut stmts = Vec::new();
        for (i, elem) in elems.iter().enumerate() {
            let elem_val = self.convert_expr_to_value(elem)?;
            stmts.push(ShellIR::Let {
                name: format!("{}_{}", name, i),
                value: elem_val,
                effects: EffectSet::pure(),
            });
        }
        // After the elements: they can read a variable that had this name before.
        self.arrays
            .borrow_mut()
            .insert(name.to_string(), elems.len());
        Ok(ShellIR::Sequence(stmts))
    }

    fn convert_let_block(&self, name: &str, block_stmts: &[crate::ast::Stmt]) -> Result<ShellIR> {
        if block_stmts.len() == 1 {
            if let crate::ast::Stmt::Match { scrutinee, arms } = &block_stmts[0] {
                return self.lower_let_match(name, scrutinee, arms);
            }
            if let crate::ast::Stmt::If {
                condition,
                then_block,
                else_block,
            } = &block_stmts[0]
            {
                return self.lower_let_if(name, condition, then_block, else_block.as_deref());
            }
        }
        if block_stmts.len() > 1 {
            return self.with_bool_scope(|| self.convert_match_arm_for_let(name, block_stmts));
        }
        // Single non-match/non-if block statement — shouldn't normally happen
        let shell_value =
            self.convert_expr_to_value(&crate::ast::Expr::Block(block_stmts.to_vec()))?;
        Ok(ShellIR::Let {
            name: name.to_string(),
            value: shell_value,
            effects: EffectSet::pure(),
        })
    }

    fn convert_if_stmt(
        &self,
        condition: &crate::ast::Expr,
        then_block: &[crate::ast::Stmt],
        else_block: Option<&[crate::ast::Stmt]>,
    ) -> Result<ShellIR> {
        let test_expr = self.convert_bool_condition(condition)?;
        let then_ir = self.with_bool_scope(|| self.convert_stmts(then_block))?;
        let else_ir = if let Some(else_stmts) = else_block {
            Some(Box::new(
                self.with_bool_scope(|| self.convert_stmts(else_stmts))?,
            ))
        } else {
            None
        };
        Ok(ShellIR::If {
            test: test_expr,
            then_branch: Box::new(then_ir),
            else_branch: else_ir,
        })
    }

    fn convert_for_stmt(
        &self,
        pattern: &crate::ast::restricted::Pattern,
        iter: &crate::ast::Expr,
        body: &[crate::ast::Stmt],
    ) -> Result<ShellIR> {
        let var = match pattern {
            crate::ast::restricted::Pattern::Variable(name) => name.clone(),
            _ => {
                return Err(crate::models::Error::Validation(
                    "Only simple variable patterns supported in for loops".to_string(),
                ))
            }
        };

        match iter {
            crate::ast::Expr::Range {
                start,
                end,
                inclusive,
            } => self.convert_for_range(&var, start, end, *inclusive, body),
            other => self.convert_for_iterable(&var, other, body),
        }
    }

    fn convert_for_range(
        &self,
        var: &str,
        start: &crate::ast::Expr,
        end: &crate::ast::Expr,
        inclusive: bool,
        body: &[crate::ast::Stmt],
    ) -> Result<ShellIR> {
        let start_val = self.convert_expr_to_value(start)?;
        let end_val = self.convert_expr_to_value(end)?;
        let adjusted_end = adjust_range_end(end_val, inclusive);
        let body_ir = self.with_bool_scope(|| {
            self.bool_vars.borrow_mut().remove(var);
            self.convert_stmts(body)
        })?;
        Ok(ShellIR::For {
            var: var.to_string(),
            start: start_val,
            end: adjusted_end,
            body: Box::new(body_ir),
        })
    }

    fn convert_for_iterable(
        &self,
        var: &str,
        iter: &crate::ast::Expr,
        body: &[crate::ast::Stmt],
    ) -> Result<ShellIR> {
        self.check_iterable(iter)?;
        let iter_is_bool = self.iter_yields_bool(iter);
        let body_ir = self.with_bool_scope(|| {
            if iter_is_bool {
                self.bool_vars.borrow_mut().insert(var.to_string());
            } else {
                self.bool_vars.borrow_mut().remove(var);
            }
            self.convert_stmts(body)
        })?;
        Ok(match iter {
            crate::ast::Expr::Array(elements) => {
                let items: Vec<ShellValue> = elements
                    .iter()
                    .map(|e| self.convert_expr_to_value(e))
                    .collect::<Result<_>>()?;
                ShellIR::ForIn {
                    var: var.to_string(),
                    items,
                    body: Box::new(body_ir),
                }
            }
            crate::ast::Expr::Variable(name) => {
                let array_len = self.arrays.borrow().get(name).copied();
                if let Some(len) = array_len {
                    let items: Vec<ShellValue> = (0..len)
                        .map(|i| ShellValue::Variable(format!("{}_{}", name, i)))
                        .collect();
                    ShellIR::ForIn {
                        var: var.to_string(),
                        items,
                        body: Box::new(body_ir),
                    }
                } else {
                    ShellIR::ForIn {
                        var: var.to_string(),
                        items: vec![ShellValue::Variable(name.clone())],
                        body: Box::new(body_ir),
                    }
                }
            }
            _ => {
                let val = self.convert_expr_to_value(iter)?;
                ShellIR::ForIn {
                    var: var.to_string(),
                    items: vec![val],
                    body: Box::new(body_ir),
                }
            }
        })
    }

    fn convert_match_stmt(
        &self,
        scrutinee: &crate::ast::Expr,
        arms: &[crate::ast::restricted::MatchArm],
    ) -> Result<ShellIR> {
        let scrutinee_value = self.convert_expr_to_value(scrutinee)?;
        if Self::has_range_patterns(arms) {
            return self.convert_range_match(scrutinee_value, arms);
        }
        let mut case_arms = Vec::new();
        for arm in arms {
            let pattern = self.convert_match_pattern(&arm.pattern)?;
            let guard = if let Some(guard_expr) = &arm.guard {
                Some(self.convert_bool_condition(guard_expr)?)
            } else {
                None
            };
            let body = self.with_bool_scope(|| self.convert_stmts(&arm.body))?;
            case_arms.push(super::shell_ir::CaseArm {
                pattern,
                guard,
                body: Box::new(body),
            });
        }
        Ok(ShellIR::Case {
            scrutinee: scrutinee_value,
            arms: case_arms,
        })
    }

    fn convert_while_stmt(
        &self,
        condition: &crate::ast::Expr,
        body: &[crate::ast::Stmt],
    ) -> Result<ShellIR> {
        let condition_value = self.convert_bool_condition(condition)?;
        let body_ir = self.with_bool_scope(|| self.convert_stmts(body))?;
        Ok(ShellIR::While {
            condition: condition_value,
            body: Box::new(body_ir),
        })
    }

    pub(crate) fn convert_stmts(&self, stmts: &[crate::ast::Stmt]) -> Result<ShellIR> {
        let mut ir_stmts = Vec::new();
        for stmt in stmts {
            ir_stmts.push(self.convert_stmt(stmt)?);
        }
        Ok(ShellIR::Sequence(ir_stmts))
    }
}
