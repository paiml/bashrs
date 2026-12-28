//! Makefile code emitter
//!
//! Converts a RestrictedAst (Rust DSL) into a valid Makefile using conventions:
//! - `let` bindings with string values -> Makefile variables (SIMPLE `:=`)
//! - `target("name", &["deps"], &["recipes"])` function calls -> Make targets
//! - `phony_target("name", ...)` -> `.PHONY` targets
//!
//! The generated Makefile is passed through the existing Makefile generator
//! infrastructure for consistent formatting.

use crate::ast::restricted::{BinaryOp, Function, Literal};
use crate::ast::{Expr, RestrictedAst, Stmt};
use crate::make_parser::ast::{MakeAst, MakeItem, MakeMetadata, Span, VarFlavor};
use crate::make_parser::generators::generate_purified_makefile;
use crate::models::{Error, Result};

/// Convert a RestrictedAst (Rust DSL) to a Makefile string.
///
/// The DSL conventions:
/// ```ignore
/// fn main() {
///     // Variables become Makefile variables
///     let cc = "gcc";
///     let cflags = "-O2 -Wall";
///
///     // target(name, deps, recipes) -> Make target
///     target("build", &["src/main.c"], &["$(CC) -o build src/main.c"]);
///
///     // phony_target(name, deps, recipes) -> .PHONY target
///     phony_target("clean", &[], &["rm -f build"]);
/// }
/// ```
pub fn emit_makefile(ast: &RestrictedAst) -> Result<String> {
    let mut converter = MakefileConverter::new();

    // Detect if the entry uses exec()/println! for raw output
    let entry_fn = ast
        .functions
        .iter()
        .find(|f| f.name == ast.entry_point)
        .ok_or_else(|| Error::IrGeneration("Entry point not found".to_string()))?;

    let has_raw_output = prints_lines(entry_fn);

    if has_raw_output {
        // Raw output mode: collect resolved lines from exec/println
        let raw = converter.emit_raw_lines(entry_fn)?;
        if !raw.trim().is_empty() {
            return Ok(raw);
        }
    }

    // DSL mode: use target()/phony_target()/let bindings → MakeAst
    if !has_raw_output {
        let make_ast = converter.convert(ast)?;
        let dsl_output = generate_purified_makefile(&make_ast);
        if !dsl_output.trim().is_empty() {
            return Ok(dsl_output);
        }
    }

    // Fallback: transpile to bash, wrap in Makefile all: target
    emit_bash_as_makefile(ast)
}

/// Does `main` print the lines of the Makefile, instead of describing them with `target()`?
fn prints_lines(main: &Function) -> bool {
    main.body
        .iter()
        .any(|stmt| matches!(stmt, Stmt::Expr(Expr::FunctionCall { name, .. }) if is_output(name)))
}

fn is_output(name: &str) -> bool {
    matches!(
        name,
        "exec" | "rash_println" | "println" | "rash_print" | "print"
    )
}

/// The parts of `main` that [`emit_makefile`] leaves out, or cannot express in a Makefile (#1423).
///
/// `emit_makefile` itself does not refuse them: 110 of the 1,049 Makefile entries of the corpus
/// have such parts.
#[cfg(any(test, feature = "clap"))]
pub(crate) fn left_out(ast: &RestrictedAst) -> Vec<String> {
    let Some(main) = ast.functions.iter().find(|f| f.name == ast.entry_point) else {
        return vec!["a program without `main`".to_string()];
    };
    if main.body.is_empty() {
        return vec!["an empty `main`".to_string()];
    }
    let raw = prints_lines(main);
    let parts = main.body.iter();
    parts.filter_map(|stmt| left_out_part(stmt, raw)).collect()
}

#[cfg(any(test, feature = "clap"))]
fn left_out_part(stmt: &Stmt, raw: bool) -> Option<String> {
    let part = match stmt {
        Stmt::Let { name, value, .. } => {
            let is_text = matches!(value, Expr::Literal(Literal::Str(_)));
            return (raw && !is_text)
                .then(|| format!("the value of `{name}`, which is not a text"));
        }
        Stmt::Expr(Expr::FunctionCall { name, args }) => return left_out_call(name, args, raw),
        Stmt::Expr(_) => "an expression",
        Stmt::Return(_) => "`return`",
        Stmt::If { .. } => "`if`",
        Stmt::Match { .. } => "`match`",
        Stmt::For { .. } => "`for`",
        Stmt::While { .. } => "`while`",
        _ => "a statement",
    };
    Some(part.to_string())
}

#[cfg(any(test, feature = "clap"))]
fn left_out_call(name: &str, args: &[Expr], raw: bool) -> Option<String> {
    let shown = name.trim_start_matches("rash_");
    if is_output(name) {
        if args.len() > 1 {
            return Some(format!("the second argument of `{shown}`"));
        }
        let is_known = args.first().is_some_and(is_plain_text);
        return (!is_known).then(|| format!("the argument of `{shown}`"));
    }
    if !raw && matches!(name, "target" | "phony_target") {
        return (args.len() > 3).then(|| format!("the fourth argument of `{shown}`"));
    }
    Some(format!("the call of `{shown}`"))
}

/// Can `resolve_concat_expr` give the text of the expression?
#[cfg(any(test, feature = "clap"))]
fn is_plain_text(expr: &Expr) -> bool {
    match expr {
        Expr::Variable(_) => true,
        Expr::Literal(literal) => matches!(
            literal,
            Literal::Str(_)
                | Literal::I32(_)
                | Literal::U16(_)
                | Literal::U32(_)
                | Literal::Bool(_)
        ),
        Expr::FunctionCall { name, args } => {
            name == "__format_concat" && args.iter().all(is_plain_text)
        }
        _ => false,
    }
}

/// Fallback: transpile Rust to bash shell code and wrap in a Makefile `all:` target.
fn emit_bash_as_makefile(ast: &RestrictedAst) -> Result<String> {
    let ir = crate::ir::from_source_ast(ast)?;
    let shell = crate::emitter::emit(&ir)?;
    wrap_shell_in_makefile(&shell)
}

/// Wrap shell script lines into a Makefile `all:` target recipe.
/// Each line is prefixed with a tab and shell continuation where needed.
fn wrap_shell_in_makefile(shell: &str) -> Result<String> {
    let mut out = String::from(".PHONY: all\nall:\n");
    for line in shell.lines() {
        let trimmed = line.trim();
        // Skip shebang and shell config lines
        if trimmed.starts_with("#!") || trimmed.starts_with("set -") {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        out.push('\t');
        out.push_str(trimmed);
        out.push('\n');
    }
    Ok(out)
}

struct MakefileConverter {
    line: usize,
    /// Track variable bindings for println! format string resolution
    vars: std::collections::HashMap<String, String>,
}

include!("makefile_makefileconvert.rs");
