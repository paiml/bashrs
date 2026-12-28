//! Expression conversion methods for `IrConverter`.
//!
//! Contains: `convert_expr`, `convert_expr_to_value`, `convert_unary_to_value`,
//! `convert_binary_to_value`, `convert_index_to_value`, `analyze_command_effects`.
//!
//! Call-related converters are in `expr_calls.rs`:
//! `convert_fn_call_to_value`, `convert_env_call_to_value`, `convert_method_call_to_value`.

use super::optimizations::is_string_value;
use super::shell_ir;
use super::{Effect, EffectSet, IrConverter, ShellIR, ShellValue};
use crate::models::Result;

/// `-p`, `--parents`, or `p` in a cluster of the options without a value (`-pv`).
fn is_parents_option(arg: &ShellValue) -> bool {
    let ShellValue::String(text) = arg else {
        return false;
    };
    let cluster = text.strip_prefix('-').unwrap_or("");
    text == "--parents" || (cluster.contains('p') && cluster.chars().all(|c| "pv".contains(c)))
}

impl IrConverter {
    fn convert_args(&self, args: &[crate::ast::Expr]) -> Result<Vec<ShellValue>> {
        args.iter().map(|a| self.convert_expr_to_value(a)).collect()
    }

    fn convert_exit_call(&self, args: &[crate::ast::Expr]) -> Result<ShellIR> {
        let code = if let Some(arg) = args.first() {
            match self.convert_expr_to_value(arg)? {
                ShellValue::String(s) => s.parse::<u8>().unwrap_or(1),
                _ => 1,
            }
        } else {
            0
        };
        Ok(ShellIR::Exit {
            code,
            message: None,
        })
    }

    fn convert_command(&self, name: &str, args: &[crate::ast::Expr]) -> Result<ShellIR> {
        Ok(ShellIR::Exec {
            cmd: shell_ir::Command {
                program: self.command_name(name),
                args: self.convert_args(args)?,
            },
            effects: self.analyze_command_effects(name),
        })
    }

    fn convert_expr_fn_call(&self, name: &str, args: &[crate::ast::Expr]) -> Result<ShellIR> {
        match name {
            // The program's own function comes before a builtin with the same name.
            _ if self.kinds.borrow().is_function(name) => self.convert_command(name, args),
            "__format_concat" => {
                let _value = self.convert_expr_to_value(&crate::ast::Expr::FunctionCall {
                    name: name.to_string(),
                    args: args.to_vec(),
                })?;
                Ok(ShellIR::Noop)
            }
            // GH-148: exit(N) / std::process::exit(N) → exit N
            "exit" | "process::exit" | "std::process::exit" => self.convert_exit_call(args),
            // GH-148: mkdir(path) → mkdir -p path (idempotent)
            "mkdir" => {
                let mut cmd_args = self.convert_args(args)?;
                if !cmd_args.iter().any(is_parents_option) {
                    cmd_args.insert(0, ShellValue::String("-p".to_string()));
                }
                Ok(ShellIR::Exec {
                    cmd: shell_ir::Command {
                        program: "mkdir".to_string(),
                        args: cmd_args,
                    },
                    effects: self.analyze_command_effects(name),
                })
            }
            // GH-148: exec("cmd") → eval cmd
            "exec" => Ok(ShellIR::Exec {
                cmd: shell_ir::Command {
                    program: "eval".to_string(),
                    args: self.convert_args(args)?,
                },
                effects: self.analyze_command_effects(name),
            }),
            // GH-148: sleep(N), mv(src, dst), chmod(mode, path) emit POSIX commands directly
            // (stdlib::is_stdlib_function returns true for them, but no rash_* runtime helper exists)
            "sleep" | "mv" | "chmod" => Ok(ShellIR::Exec {
                cmd: shell_ir::Command {
                    program: name.to_string(),
                    args: self.convert_args(args)?,
                },
                effects: self.analyze_command_effects(name),
            }),
            // GH-1294: no command has a Rust path as its name. The value is not used.
            _ if name.contains("::") => match self.convert_fn_call_to_value(name, args)? {
                ShellValue::CommandSubst(cmd) => Ok(ShellIR::Exec {
                    effects: self.analyze_command_effects(&cmd.program),
                    cmd,
                }),
                _ => Ok(ShellIR::Noop),
            },
            // Regular and stdlib function calls
            _ => self.convert_command(name, args),
        }
    }

    pub(crate) fn convert_expr(&self, expr: &crate::ast::Expr) -> Result<ShellIR> {
        use crate::ast::Expr;

        match expr {
            Expr::FunctionCall { name, args } if name == "__set_element" => {
                self.convert_set_element(args)
            }
            Expr::FunctionCall { name, args } => self.convert_expr_fn_call(name, args),
            _ => {
                // For other expressions, convert to values and wrap in a noop
                let _value = self.convert_expr_to_value(expr)?;
                Ok(ShellIR::Noop)
            }
        }
    }

    #[allow(clippy::only_used_in_recursion)]
    pub(crate) fn convert_expr_to_value(&self, expr: &crate::ast::Expr) -> Result<ShellValue> {
        use crate::ast::{restricted::Literal, Expr};

        match expr {
            Expr::Literal(literal) => match literal {
                Literal::Bool(b) => Ok(ShellValue::Bool(*b)),
                Literal::U16(n) => Ok(ShellValue::String(n.to_string())),
                Literal::U32(n) => Ok(ShellValue::String(n.to_string())),
                Literal::I32(n) => Ok(ShellValue::String(n.to_string())),
                Literal::Str(s) => Ok(ShellValue::String(s.clone())),
            },
            Expr::Variable(name) if self.arrays.borrow().contains_key(name) => {
                Err(crate::models::Error::IrGeneration(format!(
                    "Unsupported use of the whole array `{name}` as a value: a shell variable holds \
                     one text. Pass each element by itself"
                )))
            }
            Expr::Variable(name) => Ok(ShellValue::Variable(name.clone())),
            Expr::FunctionCall { name, args } => self.convert_fn_call_to_value(name, args),
            Expr::Unary { op, operand } => self.convert_unary_to_value(op, operand),
            Expr::Binary { op, left, right } => self.convert_binary_to_value(op, left, right),
            Expr::MethodCall {
                receiver,
                method,
                args,
            } => self.convert_method_call_to_value(receiver, method, args),
            Expr::PositionalArgs => Ok(ShellValue::Arg { position: None }),
            Expr::Index { object, index } => self.convert_index_to_value(object, index),
            Expr::Array(_) => Err(crate::models::Error::IrGeneration(
                "Unsupported array or tuple as a value: a shell variable holds one text. Pass or \
                 return each element by itself"
                    .to_string(),
            )),
            Expr::Try { .. } => Err(crate::models::Error::IrGeneration(
                "Unsupported `?` try expression in value position".to_string(),
            )),
            Expr::Block(_) => Err(crate::models::Error::IrGeneration(
                "Unsupported block expression `{ ... }` in value position".to_string(),
            )),
            Expr::Range { .. } => Err(crate::models::Error::IrGeneration(
                "Unsupported range expression `..` in value position".to_string(),
            )),
        }
    }

    /// Whether `expr` is known to evaluate to a Rust `bool` (`"true"` / `"false"`).
    pub(super) fn is_bool_expr(&self, expr: &crate::ast::Expr) -> bool {
        use crate::ast::restricted::{BinaryOp, Literal, UnaryOp};
        use crate::ast::Expr;

        match expr {
            Expr::Literal(Literal::Bool(_)) => true,
            Expr::Binary { op, .. } => matches!(
                op,
                BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge
                    | BinaryOp::And
                    | BinaryOp::Or
            ),
            Expr::Unary {
                op: UnaryOp::Not, ..
            } => true,
            Expr::FunctionCall { name, args } => {
                if name == "__if_expr" && args.len() == 3 {
                    self.is_bool_expr(&args[1]) || self.is_bool_expr(&args[2])
                } else {
                    self.bool_functions.borrow().contains(name)
                }
            }
            Expr::Block(stmts) => self.is_bool_stmts(stmts),
            Expr::Index { object, .. } => {
                matches!(&**object, Expr::Variable(name) if self.bool_arrays.borrow().contains(name))
            }
            Expr::Variable(name) => self.bool_vars.borrow().contains(name),
            _ => false,
        }
    }

    /// Whether a statement block evaluates to a `bool` via its tail expression/branch.
    fn is_bool_stmts(&self, stmts: &[crate::ast::Stmt]) -> bool {
        let Some((last, init)) = stmts.split_last() else {
            return false;
        };
        let saved_vars = self.bool_vars.borrow().clone();
        let saved_arrays = self.bool_arrays.borrow().clone();
        for stmt in init {
            self.simulate_let_bool_state(stmt);
        }
        let result = match last {
            crate::ast::Stmt::Expr(e) | crate::ast::Stmt::Return(Some(e)) => self.is_bool_expr(e),
            crate::ast::Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                self.is_bool_stmts(then_block)
                    || else_block.as_deref().is_some_and(|b| self.is_bool_stmts(b))
            }
            crate::ast::Stmt::Match { arms, .. } => {
                arms.iter().any(|arm| self.is_bool_stmts(&arm.body))
            }
            _ => false,
        };
        *self.bool_vars.borrow_mut() = saved_vars;
        *self.bool_arrays.borrow_mut() = saved_arrays;
        result
    }

    fn simulate_let_bool_state(&self, stmt: &crate::ast::Stmt) {
        let crate::ast::Stmt::Let {
            name,
            value,
            declaration,
        } = stmt
        else {
            return;
        };
        if let crate::ast::Expr::Array(elems) = value {
            let arr_is_bool = elems.iter().any(|e| self.is_bool_expr(e));
            self.record_array_binding(name, arr_is_bool, *declaration);
        } else {
            let is_bool = self.is_bool_expr(value);
            self.record_bool_binding(name, is_bool, *declaration);
        }
    }

    /// Convert an expression used in a boolean test or logical operator position.
    /// Wraps known-bool variables and `-> bool` function calls as `[ "$x" = true ]`
    /// so `"false"` is not treated as truthy by `test -n` or invalid inside `$((...))`.
    pub(super) fn convert_bool_condition(&self, expr: &crate::ast::Expr) -> Result<ShellValue> {
        if let crate::ast::Expr::FunctionCall { name, args } = expr {
            if self.is_plain_command(name) {
                if let ShellIR::Exec { cmd, .. } = self.convert_expr_fn_call(name, args)? {
                    return Ok(ShellValue::CommandStatus(cmd));
                }
            }
        }
        let val = self.convert_expr_to_value(expr)?;
        if matches!(
            val,
            ShellValue::Variable(_)
                | ShellValue::CommandSubst(_)
                | ShellValue::DynamicArrayAccess { .. }
        ) && self.is_bool_expr(expr)
        {
            Ok(ShellValue::Comparison {
                op: shell_ir::ComparisonOp::StrEq,
                left: Box::new(val),
                right: Box::new(ShellValue::Bool(true)),
            })
        } else {
            Ok(val)
        }
    }

    fn convert_unary_to_value(
        &self,
        op: &crate::ast::restricted::UnaryOp,
        operand: &crate::ast::Expr,
    ) -> Result<ShellValue> {
        use crate::ast::restricted::UnaryOp;

        match op {
            UnaryOp::Not if self.kinds.borrow().of(operand) == super::kinds::Kind::Num => {
                Err(crate::models::Error::IrGeneration(
                    "Unsupported `!` on a number: its value depends on the width of the Rust type"
                        .to_string(),
                ))
            }
            UnaryOp::Not => Ok(ShellValue::LogicalNot {
                operand: Box::new(self.convert_bool_condition(operand)?),
            }),
            UnaryOp::Neg => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Sub,
                left: Box::new(ShellValue::String("0".to_string())),
                right: Box::new(self.convert_expr_to_value(operand)?),
            }),
        }
    }

    fn convert_binary_to_value(
        &self,
        op: &crate::ast::restricted::BinaryOp,
        left: &crate::ast::Expr,
        right: &crate::ast::Expr,
    ) -> Result<ShellValue> {
        use crate::ast::restricted::BinaryOp;
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let left_val = self.convert_bool_condition(left)?;
            let right_val = self.convert_bool_condition(right)?;
            return Ok(if matches!(op, BinaryOp::And) {
                ShellValue::LogicalAnd {
                    left: Box::new(left_val),
                    right: Box::new(right_val),
                }
            } else {
                ShellValue::LogicalOr {
                    left: Box::new(left_val),
                    right: Box::new(right_val),
                }
            });
        }
        self.check_text_operands(op, left, right)?;
        let left_val = self.convert_expr_to_value(left)?;
        let right_val = self.convert_expr_to_value(right)?;

        match op {
            BinaryOp::Eq => {
                let is_string = is_string_value(&left_val)
                    || is_string_value(&right_val)
                    || self.compares_text(left, right);
                Ok(ShellValue::Comparison {
                    op: if is_string {
                        shell_ir::ComparisonOp::StrEq
                    } else {
                        shell_ir::ComparisonOp::NumEq
                    },
                    left: Box::new(left_val),
                    right: Box::new(right_val),
                })
            }
            BinaryOp::Ne => {
                let is_string = is_string_value(&left_val)
                    || is_string_value(&right_val)
                    || self.compares_text(left, right);
                Ok(ShellValue::Comparison {
                    op: if is_string {
                        shell_ir::ComparisonOp::StrNe
                    } else {
                        shell_ir::ComparisonOp::NumNe
                    },
                    left: Box::new(left_val),
                    right: Box::new(right_val),
                })
            }
            BinaryOp::Gt => Ok(ShellValue::Comparison {
                op: shell_ir::ComparisonOp::Gt,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Ge => Ok(ShellValue::Comparison {
                op: shell_ir::ComparisonOp::Ge,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Lt => Ok(ShellValue::Comparison {
                op: shell_ir::ComparisonOp::Lt,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Le => Ok(ShellValue::Comparison {
                op: shell_ir::ComparisonOp::Le,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Add if self.is_text(left) || self.is_text(right) => {
                Ok(ShellValue::Concat(vec![left_val, right_val]))
            }
            BinaryOp::Add => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Add,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Sub => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Sub,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Mul => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Mul,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Div => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Div,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Rem => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Mod,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::And | BinaryOp::Or => {
                unreachable!("BinaryOp::And/Or handled above")
            }
            BinaryOp::BitAnd => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::BitAnd,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::BitOr => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::BitOr,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::BitXor => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::BitXor,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Shl => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Shl,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
            BinaryOp::Shr => Ok(ShellValue::Arithmetic {
                op: shell_ir::ArithmeticOp::Shr,
                left: Box::new(left_val),
                right: Box::new(right_val),
            }),
        }
    }

    fn convert_index_to_value(
        &self,
        object: &crate::ast::Expr,
        index: &crate::ast::Expr,
    ) -> Result<ShellValue> {
        use crate::ast::Expr;

        if let Expr::Variable(name) = object {
            if !self.arrays.borrow().contains_key(name) {
                return Err(crate::models::Error::IrGeneration(format!(
                    "Unsupported index expression of `{name}`: it is not an array of this function"
                )));
            }
            let idx_val = self.convert_expr_to_value(index)?;
            match idx_val {
                ShellValue::String(s) => Ok(ShellValue::Variable(format!("{}_{}", name, s))),
                ShellValue::Variable(_) | ShellValue::Arithmetic { .. } => {
                    Ok(ShellValue::DynamicArrayAccess {
                        array: name.clone(),
                        index: Box::new(idx_val),
                    })
                }
                _ => Err(crate::models::Error::IrGeneration(format!(
                    "Unsupported index expression of `{name}`: give the index a `let` of its own"
                ))),
            }
        } else if matches!(object, Expr::Index { .. }) {
            Err(crate::models::Error::IrGeneration(
                "Unsupported nested index expression (e.g. `a[i][j]`) in value position"
                    .to_string(),
            ))
        } else {
            Err(crate::models::Error::IrGeneration(format!(
                "Unsupported index target expression in value position: {object:?}"
            )))
        }
    }

    pub(crate) fn analyze_command_effects(&self, command: &str) -> EffectSet {
        // Simple effect analysis based on command name
        let mut effects = EffectSet::pure();

        match command {
            "curl" | "wget" => {
                effects.add(Effect::NetworkAccess);
            }
            "echo" | "printf" => {
                effects.add(Effect::FileWrite);
            }
            _ => {}
        }

        effects
    }
}
