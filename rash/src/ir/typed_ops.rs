//! Operators and casts whose shell form depends on the Rust type of the operands (#1503).

use super::kinds::Kind;
use super::{shell_ir, IrConverter, ShellIR, ShellValue};
use crate::ast::restricted::{BinaryOp, Literal};
use crate::ast::Expr;
use crate::models::{Error, Result};

/// Holds the value on its way into an array element.
const ELEMENT: &str = "_element";

impl IrConverter {
    fn kind_of(&self, expr: &Expr) -> Kind {
        self.kinds.borrow().of(expr)
    }

    /// A command of the system, or `exec` and the like, whose result is that it works or fails
    /// (#1387). A function of the program and a builtin such as `capture` give a value instead.
    pub(super) fn is_plain_command(&self, name: &str) -> bool {
        if self.kinds.borrow().is_function(name) {
            return false;
        }
        match name {
            "exec" | "sleep" | "mkdir" | "mv" | "chmod" | "fs_write_file" | "fs_copy"
            | "fs_remove" => true,
            _ => {
                !crate::stdlib::is_stdlib_function(name)
                    && !name.starts_with("__")
                    && !name.contains("::")
            }
        }
    }

    pub(super) fn is_text(&self, expr: &Expr) -> bool {
        self.kind_of(expr) == Kind::Str
    }

    /// `==` on two values of unknown type compares text: the script writes a number in one way only,
    /// so equal numbers are equal texts. `-eq` on a text is an error of the shell.
    pub(super) fn compares_text(&self, left: &Expr, right: &Expr) -> bool {
        self.kind_of(left) != Kind::Num && self.kind_of(right) != Kind::Num
    }

    /// `<` on strings has no POSIX form.
    pub(super) fn check_text_operands(
        &self,
        op: &BinaryOp,
        left: &Expr,
        right: &Expr,
    ) -> Result<()> {
        let is_order = matches!(
            op,
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        );
        let is_ordered = |expr| !matches!(self.kind_of(expr), Kind::Str | Kind::Bool);
        if is_order && !(is_ordered(left) && is_ordered(right)) {
            return Err(Error::IrGeneration(
                "Unsupported `<`, `<=`, `>` or `>=` on a string or a bool: POSIX `test` orders \
                 only numbers"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// `for x in a` with a parameter `a`: the function got one text, not the elements.
    pub(super) fn check_iterable(&self, iter: &Expr) -> Result<()> {
        let Expr::Variable(name) = iter else {
            return Ok(());
        };
        if self.arrays.borrow().contains_key(name) || self.kind_of(iter) == Kind::Unknown {
            return Ok(());
        }
        Err(Error::IrGeneration(format!(
            "Unsupported `for` over `{name}`: it is not an array of this function"
        )))
    }

    /// `__cast(type, value)`. The shell has 64-bit numbers, so a cast to a narrow type cuts bits off.
    pub(super) fn convert_cast(&self, args: &[Expr]) -> Result<ShellValue> {
        let [Expr::Literal(Literal::Str(ty)), operand] = args else {
            return Err(Error::IrGeneration("malformed cast".to_string()));
        };
        let refused = |why: &str| {
            Err(Error::IrGeneration(format!(
                "Unsupported cast `as {ty}`: {why}"
            )))
        };
        if matches!(self.kind_of(operand), Kind::Bool | Kind::Str) {
            return refused("the value is not a number");
        }
        let value = self.convert_expr_to_value(operand)?;
        match ty.as_str() {
            "u8" => Ok(masked(value, 0xff)),
            "u16" => Ok(masked(value, 0xffff)),
            "u32" | "i32" | "u64" | "i64" | "usize" | "isize" => Ok(value),
            _ => refused("the shell has no such type"),
        }
    }

    /// `__set_element(array, index, value)`: `a[i] = v` as `_element=v; case "$i" in 0) a_0="$_element" ;; ... esac`.
    pub(super) fn convert_set_element(&self, args: &[Expr]) -> Result<ShellIR> {
        let [Expr::Variable(array), index, value] = args else {
            return Err(Error::IrGeneration("malformed assignment".to_string()));
        };
        let Some(len) = self.arrays.borrow().get(array).copied() else {
            return Err(Error::IrGeneration(format!(
                "Unsupported assignment to an element of `{array}`: it is not an array of this \
                 function"
            )));
        };
        if self.kind_of(index) != Kind::Num {
            return Err(Error::IrGeneration(format!(
                "Unsupported index of `{array}`: it is not known to be a number"
            )));
        }
        let prefix = crate::emitter::escape::escape_variable_name(array);
        let scrutinee = self.convert_expr_to_value(index)?;
        let value = self.convert_expr_to_value(value)?;
        let mut arms: Vec<shell_ir::CaseArm> = (0..len)
            .map(|i| shell_ir::CaseArm {
                pattern: shell_ir::CasePattern::Literal(i.to_string()),
                guard: None,
                body: Box::new(ShellIR::Let {
                    name: format!("{prefix}_{i}"),
                    value: ShellValue::Variable(ELEMENT.to_string()),
                    effects: super::EffectSet::pure(),
                }),
            })
            .collect();
        arms.push(shell_ir::CaseArm {
            pattern: shell_ir::CasePattern::Wildcard,
            guard: None,
            body: Box::new(ShellIR::Exit {
                code: 101,
                message: None,
            }),
        });
        Ok(ShellIR::Sequence(vec![
            ShellIR::Let {
                name: ELEMENT.to_string(),
                value,
                effects: super::EffectSet::pure(),
            },
            ShellIR::Case { scrutinee, arms },
        ]))
    }
}

fn masked(value: ShellValue, mask: u32) -> ShellValue {
    ShellValue::Arithmetic {
        op: shell_ir::ArithmeticOp::BitAnd,
        left: Box::new(value),
        right: Box::new(ShellValue::String(mask.to_string())),
    }
}
