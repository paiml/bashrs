//! Intermediate Representation (IR) module
//!
//! ## Safety Note
//! IR operations use fallible indexing with proper error handling.
//! Production code MUST NOT use unwrap() (Cloudflare-class defect prevention).
//!
//! ## Module structure
//! - `convert`: Core AST-to-IR entry point, the scope of what is known about a variable
//! - `convert_stmt`: Top-level statement conversion (`convert_stmt`, `convert_stmts`)
//! - `convert_fn`: Function-context statement conversion (`convert_stmt_in_function`)
//! - `expr`: Expression-to-ShellValue conversion (operators, literals, index)
//! - `expr_calls`: Function/method call expression converters
//! - `pattern`: Match/pattern and range handling
//! - `optimizations`: Constant folding, dead code elimination, IR transforms

pub mod dockerfile_ir;
pub mod effects;
pub mod shell_ir;

mod convert;
mod convert_fn;
mod convert_stmt;
mod expr;
mod expr_calls;
mod format_layout;
mod kinds;
mod lower;
mod optimizations;
mod pattern;
mod typed_ops;
mod value_output;

pub(crate) use lower::commands::unusual_commands;

/// Does the program have a function like `fn helm(args: &str) {}`, which stands for a command?
#[cfg(test)]
pub(crate) fn declares_commands(ast: &RestrictedAst) -> bool {
    kinds::Kinds::of_functions(ast).declares_commands()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "ir_expr_tests.rs"]
mod ir_expr_tests;

#[cfg(test)]
mod control_flow_tests;

#[cfg(test)]
mod convert_expr_tests;

#[cfg(test)]
mod convert_expr_tests2;

#[cfg(test)]
mod convert_expr_tests3;

#[cfg(test)]
#[path = "convert_coverage_tests.rs"]
mod convert_coverage_tests;

#[cfg(test)]
#[path = "binary_ops_coverage_tests.rs"]
mod binary_ops_coverage_tests;

#[cfg(test)]
#[path = "ir_pattern_tests.rs"]
mod ir_pattern_tests;

#[cfg(test)]
#[path = "pmat255_gh293_tests.rs"]
mod pmat255_gh293_tests;

#[cfg(test)]
#[path = "pmat257_gh305_gh306_tests.rs"]
mod pmat257_gh305_gh306_tests;

#[cfg(test)]
#[path = "pmat258_gh316_tests.rs"]
mod pmat258_gh316_tests;
#[cfg(test)]
#[path = "pmat265_env_var_tests.rs"]
mod pmat265_env_var_tests;

pub use effects::{Effect, EffectSet};
pub(crate) use optimizations::contains_comparison;
pub use shell_ir::{Command, ShellExpression, ShellIR, ShellValue};

use crate::ast::RestrictedAst;
use crate::models::{Config, Result};

/// Convert AST to Shell IR
pub fn from_ast(ast: &RestrictedAst) -> Result<ShellIR> {
    let converter = IrConverter::new();
    converter.convert(ast)
}

/// Convert the AST of a source text to Shell IR. Unlike [`from_ast`], it refuses a name that the
/// program does not declare.
pub(crate) fn from_source_ast(ast: &RestrictedAst) -> Result<ShellIR> {
    lower::names::check(ast)?;
    from_ast(ast)
}

/// Optimize Shell IR based on configuration
pub fn optimize(ir: ShellIR, config: &Config) -> Result<ShellIR> {
    if !config.optimize {
        return Ok(ir);
    }

    let mut optimized = ir;

    // Apply constant folding
    optimized = optimizations::constant_fold(optimized);

    // Apply dead code elimination
    optimized = optimizations::eliminate_dead_code(optimized);

    Ok(optimized)
}

struct IrConverter {
    /// Track array variables: name → element count
    /// Used to expand `for x in arr` into `for x in "$arr_0" "$arr_1" ...`
    arrays: std::cell::RefCell<std::collections::HashMap<String, usize>>,
    /// The variables that the current function has declared so far.
    declared_vars: std::cell::RefCell<std::collections::HashSet<String>>,
    /// User-defined functions whose Rust return type is `bool`.
    bool_functions: std::cell::RefCell<std::collections::HashSet<String>>,
    /// Local variables / parameters known to hold a `bool` (`"true"`/`"false"`) value.
    bool_vars: std::cell::RefCell<std::collections::HashSet<String>>,
    /// Local array variables known to hold `bool` elements.
    bool_arrays: std::cell::RefCell<std::collections::HashSet<String>>,
    /// What the variables of the current function hold.
    kinds: std::cell::RefCell<kinds::Kinds>,
}

#[cfg(test)]
#[path = "tests_s2.rs"]
mod tests_s2;
#[cfg(test)]
#[path = "tests_s3.rs"]
mod tests_s3;
// FIXME(PMAT-238): #[cfg(test)]
#[cfg(test)]
#[path = "tests_s4.rs"]
mod tests_s4;
// FIXME(PMAT-238): #[cfg(test)]
#[cfg(test)]
#[path = "gh1293_gh1294_tests.rs"]
mod gh1293_gh1294_tests;
#[cfg(test)]
#[path = "tests_s5.rs"]
mod tests_s5;
#[cfg(test)]
#[path = "tests_s6.rs"]
mod tests_s6;
