//! `{:>4}` and the other layouts of a format string, as `$(printf '%4s' "$x")` (#1464).

use super::kinds::Kind;
use super::{shell_ir, IrConverter, ShellValue};
use crate::ast::restricted::Literal;
use crate::ast::Expr;
use crate::models::{Error, Result};
use crate::services::placeholder::Layout;

impl IrConverter {
    /// `__format_layout(spec, value)`, which the parser writes for a placeholder with a spec.
    pub(super) fn convert_format_layout(&self, args: &[Expr]) -> Result<ShellValue> {
        let [Expr::Literal(Literal::Str(spec)), value] = args else {
            return Err(Error::IrGeneration("malformed format layout".to_string()));
        };
        let layout = Layout::from_spec(spec)
            .ok_or_else(|| Error::IrGeneration(format!("Unsupported placeholder `{{:{spec}}}`")))?;
        let kind = self.kinds.borrow().of(value);
        let directive = printf_directive(layout, kind).map_err(Error::IrGeneration)?;
        let value = self.convert_expr_to_value(value)?;
        Ok(match directive {
            None => value,
            Some(directive) => ShellValue::CommandSubst(shell_ir::Command {
                program: "printf".to_string(),
                args: vec![ShellValue::String(directive), value],
            }),
        })
    }
}

/// The `printf` directive with the layout of Rust. `Ok(None)`: the text of the value itself.
fn printf_directive(layout: Layout, kind: Kind) -> std::result::Result<Option<String>, String> {
    let shown = format!("{{:{}}}", layout.spec());
    match (layout, kind) {
        (Layout::Plain, _) | (Layout::Debug, Kind::Num | Kind::Bool) => Ok(None),
        (Layout::Debug, _) => Err(format!(
            "Unsupported placeholder `{shown}`: the value is not known to be a number or a bool, \
             and the shell has no debug form of any other value. Use `{{}}`"
        )),
        (Layout::Right(n), _) | (Layout::Auto(n), Kind::Num) => Ok(Some(format!("%{n}s"))),
        (Layout::Left(n), _) | (Layout::Auto(n), Kind::Str | Kind::Bool) => {
            Ok(Some(format!("%-{n}s")))
        }
        (Layout::Auto(n), Kind::Unknown) => Err(format!(
            "Unsupported placeholder `{shown}`: Rust aligns a number to the right and a string to \
             the left, and the type of the value is not known here. Use `{{:>{n}}}` or `{{:<{n}}}`"
        )),
        (Layout::Zero(n), Kind::Num) => Ok(Some(format!("%0{n}d"))),
        (Layout::Zero(_), _) => Err(format!(
            "Unsupported placeholder `{shown}`: the value is not known to be a number"
        )),
    }
}

#[cfg(test)]
#[path = "format_layout_tests.rs"]
mod tests;
