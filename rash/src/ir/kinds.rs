//! What each variable holds: a number, a bool or a string (#1464, #1503).
//!
//! The shell has one type. `{:4}` and `a == b` need the Rust type, and the restricted AST has it
//! only for parameters and literals. This is a join over all assignments of a name in one function,
//! so the order of the statements does not matter. A name with two kinds is [`Kind::Unknown`].

use crate::ast::restricted::{BinaryOp, Function, Literal, Pattern, Type, UnaryOp};
use crate::ast::{Expr, RestrictedAst, Stmt};
use std::collections::{HashMap, HashSet};

/// The builtins that answer with their exit status, as a command does.
pub(super) const PREDICATES: &[&str] = &[
    "string_contains",
    "string_starts_with",
    "string_ends_with",
    "fs_exists",
    "fs_is_file",
    "fs_is_dir",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Num,
    Bool,
    Str,
    Unknown,
}

/// The kinds of the names of one function, and of the values that the functions return.
#[derive(Debug, Default)]
pub(super) struct Kinds {
    functions: HashMap<String, Kind>,
    /// The functions that only tell the Rust compiler about a command: they have an empty body,
    /// or the name of a builtin and one constant (`fn env(_: &str) -> String { String::new() }`).
    declared_commands: HashSet<String>,
    variables: HashMap<String, Kind>,
    /// The kind of the elements of an array.
    elements: HashMap<String, Kind>,
}

impl Kinds {
    pub(super) fn of_functions(ast: &RestrictedAst) -> Self {
        let functions = ast
            .functions
            .iter()
            .map(|f| (f.name.clone(), of_type(&f.return_type)));
        let stubs = ast.functions.iter().filter(|f| only_declares(f));
        Self {
            functions: functions.collect(),
            declared_commands: stubs.map(|f| f.name.clone()).collect(),
            ..Self::default()
        }
    }

    /// Does the program itself say what the function does?
    pub(super) fn is_function(&self, name: &str) -> bool {
        self.functions.contains_key(name) && !self.declared_commands.contains(name)
    }

    /// Reads the body of `function`. The names of the function before it are forgotten.
    pub(super) fn enter(&mut self, function: &Function) {
        self.variables.clear();
        self.elements.clear();
        for param in &function.params {
            let kind = match param.param_type {
                Type::Str => Kind::Str,
                ref ty => of_type(ty),
            };
            self.join(&param.name, kind);
        }
        // Each pass can only add a name or lower one to `Unknown`, so the loop ends.
        loop {
            let before = (self.variables.clone(), self.elements.clone());
            self.read_block(&function.body);
            if before == (self.variables.clone(), self.elements.clone()) {
                return;
            }
        }
    }

    fn join(&mut self, name: &str, kind: Kind) {
        join_into(&mut self.variables, name, kind);
    }

    fn read_block(&mut self, block: &[Stmt]) {
        for stmt in block {
            self.read_stmt(stmt);
        }
    }

    fn read_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Let { name, value, .. } => self.read_let(name, value),
            Stmt::Expr(Expr::Block(block)) => self.read_block(block),
            Stmt::Expr(Expr::FunctionCall { name, args }) if name == "__set_element" => {
                if let [Expr::Variable(array), _, value] = args.as_slice() {
                    if let Some(kind) = self.known(value) {
                        join_into(&mut self.elements, array, kind);
                    }
                }
            }
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                self.read_block(then_block);
                self.read_block(else_block.as_deref().unwrap_or_default());
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    if let Pattern::Variable(name) = &arm.pattern {
                        self.join(name, Kind::Unknown);
                    }
                    self.read_block(&arm.body);
                }
            }
            Stmt::For {
                pattern,
                iter,
                body,
                ..
            } => {
                if let (Pattern::Variable(name), Some(kind)) = (pattern, self.element_of(iter)) {
                    self.join(name, kind);
                }
                self.read_block(body);
            }
            Stmt::While { body, .. } => self.read_block(body),
            Stmt::Expr(_) | Stmt::Return(_) | Stmt::Break | Stmt::Continue => {}
        }
    }

    fn read_let(&mut self, name: &str, value: &Expr) {
        if let Expr::Block(block) = value {
            self.read_block(block);
        }
        // `let b = a;` on an array.
        if let Expr::Variable(source) = value {
            if let Some(kind) = self.elements.get(source).copied() {
                join_into(&mut self.elements, name, kind);
                return;
            }
        }
        if let Expr::Array(_) = value {
            if let Some(kind) = self.element_of(value) {
                join_into(&mut self.elements, name, kind);
            }
        } else if let Some(kind) = self.known(value) {
            self.join(name, kind);
        }
    }

    /// The kind of what a `for` over `iter` yields. `None`: not known in this pass.
    fn element_of(&self, iter: &Expr) -> Option<Kind> {
        match iter {
            Expr::Range { .. } => Some(Kind::Num),
            Expr::Array(elements) => elements.iter().filter_map(|e| self.known(e)).reduce(join),
            Expr::Variable(name) => self.elements.get(name).copied(),
            _ => Some(Kind::Unknown),
        }
    }

    /// The kind of `expr`.
    pub(super) fn of(&self, expr: &Expr) -> Kind {
        self.known(expr).unwrap_or(Kind::Unknown)
    }

    /// `None`: a name in `expr` has no kind yet.
    fn known(&self, expr: &Expr) -> Option<Kind> {
        Some(match expr {
            Expr::Literal(Literal::Bool(_)) => Kind::Bool,
            Expr::Literal(Literal::Str(_)) => Kind::Str,
            Expr::Literal(_) => Kind::Num,
            Expr::Variable(name) => return self.variables.get(name).copied(),
            Expr::Index { object, .. } => match &**object {
                Expr::Variable(name) => return self.elements.get(name).copied(),
                _ => Kind::Unknown,
            },
            Expr::Unary { op, .. } => match op {
                UnaryOp::Not => Kind::Bool,
                UnaryOp::Neg => Kind::Num,
            },
            Expr::Binary { op, left, right } => return self.of_binary(op, left, right),
            Expr::FunctionCall { name, args } => return self.of_call(name, args),
            Expr::Block(block) => return self.of_block(block),
            Expr::MethodCall { method, .. } => match method.as_str() {
                "len" => Kind::Num,
                "to_string" => Kind::Str,
                _ => Kind::Unknown,
            },
            _ => Kind::Unknown,
        })
    }

    /// The value of a block is its last expression, or that of the last `if` or `match`.
    fn of_block(&self, block: &[Stmt]) -> Option<Kind> {
        let of_all = |blocks: &mut dyn Iterator<Item = &Vec<Stmt>>| {
            blocks.filter_map(|b| self.of_block(b)).reduce(join)
        };
        match block.last()? {
            Stmt::Expr(value) => self.known(value),
            Stmt::If {
                then_block,
                else_block,
                ..
            } => of_all(&mut std::iter::once(then_block).chain(else_block)),
            Stmt::Match { arms, .. } => of_all(&mut arms.iter().map(|arm| &arm.body)),
            _ => None,
        }
    }

    fn of_binary(&self, op: &BinaryOp, left: &Expr, right: &Expr) -> Option<Kind> {
        match op {
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge
            | BinaryOp::And
            | BinaryOp::Or => Some(Kind::Bool),
            // Rust gives both operands of these the same type, so one known side is enough.
            _ => match (self.known(left), self.known(right)) {
                (Some(Kind::Unknown) | None, other) | (other, Some(Kind::Unknown) | None) => other,
                (Some(left), Some(right)) => Some(join(left, right)),
            },
        }
    }

    fn of_call(&self, name: &str, args: &[Expr]) -> Option<Kind> {
        match name {
            _ if self.is_function(name) => self.functions.get(name).copied(),
            "__if_expr" => {
                let branches = args.iter().skip(1);
                branches
                    .filter_map(|branch| self.known(branch))
                    .reduce(join)
            }
            "__format_concat" | "__format_layout" | "String::from" | "String::new" | "env"
            | "env_var_or" | "capture" | "string_trim" | "string_replace" | "string_to_upper"
            | "string_to_lower" | "array_join" | "fs_read_file" => Some(Kind::Str),
            "arg_count" | "exit_code" | "array_len" | "string_len" | "__cast" => Some(Kind::Num),
            name if PREDICATES.contains(&name) => Some(Kind::Bool),
            // The words of the command line. The lowering also reads a parameter again with it.
            "arg" => None,
            _ => Some(self.functions.get(name).copied().unwrap_or(Kind::Unknown)),
        }
    }
}

fn join(a: Kind, b: Kind) -> Kind {
    if a == b {
        a
    } else {
        Kind::Unknown
    }
}

fn join_into(kinds: &mut HashMap<String, Kind>, name: &str, kind: Kind) {
    let known = kinds.get(name).copied().unwrap_or(kind);
    kinds.insert(name.to_string(), join(known, kind));
}

/// The parser gives [`Type::Str`] to a return type that it does not know, so that one says nothing.
fn of_type(ty: &Type) -> Kind {
    match ty {
        Type::Bool => Kind::Bool,
        Type::U16 | Type::U32 => Kind::Num,
        _ => Kind::Unknown,
    }
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;

fn only_declares(function: &Function) -> bool {
    let constant = |e: &Expr| match e {
        Expr::Literal(_) => true,
        Expr::FunctionCall { name, args } => name == "String::new" && args.is_empty(),
        _ => false,
    };
    match function.body.as_slice() {
        [] => true,
        [Stmt::Expr(value) | Stmt::Return(Some(value))] => {
            crate::stdlib::is_stdlib_function(&function.name) && constant(value)
        }
        _ => false,
    }
}
