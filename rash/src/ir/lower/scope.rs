//! Gives each Rust variable a shell variable of its own (#1503).
//!
//! A shell has one set of variables for the whole script. Rust has one for each block and each call.
//! Two passes write the difference out, and touch only names that collide:
//!
//! 1. inside a function, a `let` that hides an outer variable gets a new name;
//! 2. between functions, a callee gets new names for what its callers also use.
//!
//! A call through `$(f)` runs in a process of its own and cannot change its caller. So only calls that
//! stand as a statement count.

use super::names::bound_names;
use super::{rename, walk};
use crate::ast::restricted::{Literal, Pattern};
use crate::ast::{Expr, RestrictedAst, Stmt};
use crate::models::{Error, Result};
use std::collections::{HashMap, HashSet};

/// Names that the shell itself uses.
const SHELL_NAMES: [&str; 15] = [
    "CDPATH", "ENV", "FPATH", "HOME", "IFS", "LANG", "LINENO", "OLDPWD", "OPTARG", "OPTIND",
    "PATH", "PPID", "PS4", "PWD", "TMPDIR",
];

/// Names that the passes and the emitter give to their own variables.
fn is_reserved(name: &str) -> bool {
    SHELL_NAMES.contains(&name)
        || ["_dropped", "_element"].contains(&name)
        || [
            "_match_", "_value_", "_div_", "_idx_", "_lhs_", "_call_", "_sc_",
        ]
        .iter()
        .any(|own| {
            name.strip_prefix(own)
                .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Renames the variables of the program that have a reserved name. It runs first, before a pass makes
/// a variable of its own.
pub(super) fn free_reserved_names(ast: &mut RestrictedAst) {
    let mut fresh = Fresh::new(ast);
    for function in 0..ast.functions.len() {
        for name in sorted(own_names(ast, function)) {
            if is_reserved(&name) {
                rename_in_function(ast, function, &name, &fresh.name(&name));
            }
        }
    }
}

pub(super) fn separate(ast: &mut RestrictedAst) -> Result<()> {
    for function in &ast.functions {
        check_element_names(&function.body)?;
    }
    let mut fresh = Fresh::new(ast);
    for function in &mut ast.functions {
        let mut top = HashMap::new();
        for param in &function.params {
            top.insert(param.name.clone(), param.name.clone());
        }
        let mut blocks = Blocks {
            scopes: vec![top],
            fresh: &mut fresh,
        };
        blocks.block(&mut function.body);
    }
    let calls = statement_calls(ast);
    restore_after_recursion(ast, &calls)?;
    separate_functions(ast, &calls, &mut fresh);
    Ok(())
}

/// The first element of the array `a` is the variable `a_0`, so the function cannot also have an `a_0`.
fn check_element_names(body: &[Stmt]) -> Result<()> {
    let mut arrays = HashSet::new();
    let mut declared = HashSet::new();
    each_stmt(body, &mut |stmt| {
        if let Stmt::Let {
            name,
            value,
            declaration: true,
        } = stmt
        {
            declared.insert(name.as_str());
            if matches!(value, Expr::Array(_)) {
                arrays.insert(name.as_str());
            }
        }
    });
    let mut clashes = declared.iter().filter(|name| {
        arrays
            .iter()
            .any(|array| rename::suffix_of(name, array).is_some_and(|index| !index.is_empty()))
    });
    clashes.next().map_or(Ok(()), |name| {
        Err(Error::IrGeneration(format!(
            "The variable `{name}` has the name of an array element in the shell. Give it another name"
        )))
    })
}

/// Makes names that no part of the program has.
struct Fresh {
    used: HashSet<String>,
}

impl Fresh {
    fn new(ast: &RestrictedAst) -> Self {
        let mut used = HashSet::new();
        for function in &ast.functions {
            used.extend(names_of(&function.body));
            used.extend(function.params.iter().map(|p| p.name.clone()));
        }
        Self { used }
    }

    fn name(&mut self, base: &str) -> String {
        let name = (2..)
            .map(|n| format!("{base}_v{n}"))
            .find(|name| !self.used.contains(name))
            .unwrap_or_else(|| base.to_string());
        self.used.insert(name.clone());
        name
    }
}

fn names_of(block: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    bound_names(block, &mut names);
    names.into_iter().map(str::to_string).collect()
}

/// Pass 1: the scopes of one function, the innermost last. Each maps a Rust name to its shell name.
struct Blocks<'a> {
    scopes: Vec<HashMap<String, String>>,
    fresh: &'a mut Fresh,
}

impl Blocks<'_> {
    fn block(&mut self, block: &mut [Stmt]) {
        for stmt in block {
            self.stmt(stmt);
        }
    }

    fn inner(&mut self, block: &mut [Stmt], bound: Option<&mut String>) {
        self.scopes.push(HashMap::new());
        if let Some(name) = bound {
            self.bind(name);
        }
        self.block(block);
        self.scopes.pop();
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        for expr in walk::exprs_mut(stmt) {
            self.expr(expr);
        }
        match stmt {
            Stmt::Let {
                name, declaration, ..
            } => {
                if *declaration {
                    self.bind(name);
                } else {
                    self.assign(name);
                }
            }
            Stmt::For {
                pattern: Pattern::Variable(name),
                body,
                ..
            } => self.inner(body, Some(name)),
            stmt => {
                for block in walk::blocks_mut(stmt) {
                    self.inner(block, None);
                }
            }
        }
    }

    /// A `let` hides a variable of the same name in an outer scope of this function.
    fn bind(&mut self, name: &mut String) {
        let Some((innermost, outer)) = self.scopes.split_last_mut() else {
            return;
        };
        let hides = outer.iter().any(|scope| scope.contains_key(name.as_str()));
        let known = innermost.get(name.as_str()).cloned();
        let shell_name = match known {
            Some(shell_name) => shell_name,
            None if hides => self.fresh.name(name),
            None => name.clone(),
        };
        innermost.insert(name.clone(), shell_name.clone());
        *name = shell_name;
    }

    fn lookup(&self, name: &str) -> Option<&String> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// `x = 1`, or `x_0 = 1` for the element `x[0]`.
    fn assign(&self, name: &mut String) {
        if let Some(shell_name) = self.lookup(name) {
            *name = shell_name.clone();
        } else if let Some((array, index)) = name.rsplit_once('_') {
            if let Some(shell_name) = self.lookup(array) {
                *name = format!("{shell_name}_{index}");
            }
        }
    }

    fn expr(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Variable(name) => {
                if let Some(shell_name) = self.lookup(name) {
                    *name = shell_name.clone();
                }
            }
            Expr::Block(block) => self.inner(block, None),
            expr => {
                for operand in walk::operands_mut(expr) {
                    self.expr(operand);
                }
            }
        }
    }
}

/// For each function, by index, the functions that it calls as a statement.
fn statement_calls(ast: &RestrictedAst) -> Vec<HashSet<usize>> {
    let index: HashMap<&str, usize> = ast
        .functions
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.as_str(), i))
        .collect();
    let calls = ast.functions.iter().map(|function| {
        let mut called = HashSet::new();
        each_stmt(&function.body, &mut |stmt| {
            if let Stmt::Expr(Expr::FunctionCall { name, .. }) = stmt {
                called.extend(index.get(name.as_str()));
            }
        });
        called
    });
    calls.collect()
}

fn each_stmt<'a>(block: &'a [Stmt], see: &mut dyn FnMut(&'a Stmt)) {
    for stmt in block {
        see(stmt);
        for inner in walk::blocks(stmt) {
            each_stmt(inner, see);
        }
        for inner in walk::value_blocks(stmt) {
            each_stmt(inner, see);
        }
    }
}

/// Every function that runs in the same process while `from` waits for a call.
fn reachable(calls: &[HashSet<usize>], from: usize) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut open: Vec<usize> = calls[from].iter().copied().collect();
    while let Some(function) = open.pop() {
        if seen.insert(function) {
            open.extend(&calls[function]);
        }
    }
    seen
}

/// Pass 2: a callee gives way to its callers.
fn separate_functions(ast: &mut RestrictedAst, calls: &[HashSet<usize>], fresh: &mut Fresh) {
    for caller in 0..calls.len() {
        let mut callees: Vec<usize> = reachable(calls, caller).into_iter().collect();
        callees.sort_unstable();
        for callee in callees {
            if callee == caller {
                continue;
            }
            let taken = own_names(ast, caller);
            for name in sorted(own_names(ast, callee)) {
                if taken.iter().any(|other| overlap(&name, other)) {
                    rename_in_function(ast, callee, &name, &fresh.name(&name));
                }
            }
        }
    }
}

/// The variables and parameters of a function.
fn own_names(ast: &RestrictedAst, function: usize) -> HashSet<String> {
    let function = &ast.functions[function];
    let mut names = names_of(&function.body);
    names.extend(function.params.iter().map(|p| p.name.clone()));
    names
}

fn sorted(names: HashSet<String>) -> Vec<String> {
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_unstable();
    names
}

/// Do two names share a shell variable? `a_0` is also an element of the array `a`.
fn overlap(one: &str, other: &str) -> bool {
    rename::suffix_of(one, other).is_some() || rename::suffix_of(other, one).is_some()
}

fn rename_in_function(ast: &mut RestrictedAst, function: usize, old: &str, new: &str) {
    let function = &mut ast.functions[function];
    for param in &mut function.params {
        if param.name == old {
            param.name = new.to_string();
        }
    }
    rename::in_block(&mut function.body, old, new);
}

/// A call that can come back to the same function overwrites its variables. The arguments `$1`, `$2`
/// of this call are still there after it, so the parameters are read again. Other variables are lost.
fn restore_after_recursion(ast: &mut RestrictedAst, calls: &[HashSet<usize>]) -> Result<()> {
    let names: Vec<String> = ast.functions.iter().map(|f| f.name.clone()).collect();
    for index in 0..calls.len() {
        if !reachable(calls, index).contains(&index) {
            continue;
        }
        let returning: HashSet<&str> = calls[index]
            .iter()
            .filter(|callee| reachable(calls, **callee).contains(&index))
            .map(|callee| names[*callee].as_str())
            .collect();
        let function = &mut ast.functions[index];
        let mut assigned = HashSet::new();
        bound_names(&function.body, &mut assigned);
        let assigned: HashSet<String> = assigned.into_iter().map(str::to_string).collect();
        let params: Vec<String> = function.params.iter().map(|p| p.name.clone()).collect();
        let restore = Restore {
            function: &names[index],
            returning,
            params: &params,
            assigned: &assigned,
        };
        restore.block(&mut function.body, &HashSet::new())?;
    }
    Ok(())
}

struct Restore<'a> {
    function: &'a str,
    /// The functions that can call this one again.
    returning: HashSet<&'a str>,
    params: &'a [String],
    /// What the body binds or assigns.
    assigned: &'a HashSet<String>,
}

impl Restore<'_> {
    /// `after`: the variables that are read once the block is done.
    fn block(&self, block: &mut Vec<Stmt>, after: &HashSet<String>) -> Result<()> {
        let mut out = Vec::with_capacity(block.len());
        for (i, stmt) in block.iter().enumerate() {
            let mut read = after.clone();
            read.extend(reads(&block[i + 1..]));
            let mut stmt = stmt.clone();
            if matches!(stmt, Stmt::For { .. } | Stmt::While { .. }) {
                // The next round reads what the body and the condition read.
                read.extend(reads(std::slice::from_ref(&stmt)));
                if let Stmt::For {
                    pattern: Pattern::Variable(name),
                    ..
                } = &stmt
                {
                    // The loop itself sets its variable again for each round, and nothing after it
                    // can read it: a variable of the same name outside has another name by now.
                    read.remove(name);
                }
            }
            for inner in walk::blocks_mut(&mut stmt) {
                self.block(inner, &read)?;
            }
            for inner in walk::value_blocks_mut(&mut stmt) {
                self.block(inner, &read)?;
            }
            let returns = matches!(&stmt, Stmt::Expr(Expr::FunctionCall { name, .. })
                if self.returning.contains(name.as_str()));
            out.push(stmt);
            if returns {
                out.extend(self.restore(&read)?);
            }
        }
        *block = out;
        Ok(())
    }

    fn restore(&self, read: &HashSet<String>) -> Result<Vec<Stmt>> {
        let mut stmts = Vec::new();
        for name in sorted(read.clone()) {
            let position = self.params.iter().position(|param| *param == name);
            match position.filter(|_| !self.assigned.contains(&name)) {
                Some(position) => stmts.push(Stmt::Let {
                    name,
                    value: Expr::FunctionCall {
                        name: "arg".to_string(),
                        args: vec![Expr::Literal(Literal::U32(position as u32 + 1))],
                    },
                    declaration: false,
                }),
                None => {
                    return Err(Error::IrGeneration(format!(
                        "Function `{}` calls itself and reads `{name}` after the call. All calls \
                         share the variables of a shell function, so the value is lost. Return the \
                         result instead of printing it, or make the call the last step",
                        self.function
                    )))
                }
            }
        }
        Ok(stmts)
    }
}

/// The variables that `block` reads, also as elements of an array.
fn reads(block: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    walk::each_expr_of(block, &mut |expr| {
        if let Expr::Variable(name) = expr {
            names.insert(name.clone());
        }
    });
    names
}
