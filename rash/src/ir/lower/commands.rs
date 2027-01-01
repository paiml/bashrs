//! The commands that a program takes from the system (#1387).
//!
//! A call of a name that nobody declares becomes a command of the shell. That is how a program
//! runs `git`. It is also what a typo such as `mkdir_p(dir)` becomes, so the CLI names each of them.

use super::{names, walk};
use crate::ast::{Expr, RestrictedAst};
use std::collections::BTreeSet;

/// The utilities that POSIX 2017 (XCU, chapters 2 and 4) requires, and a few that most systems have.
const COMMON: &[&str] = &[
    ":",
    "alias",
    "apt",
    "awk",
    "basename",
    "bc",
    "bg",
    "brew",
    "cargo",
    "cat",
    "cd",
    "chgrp",
    "chmod",
    "chown",
    "cksum",
    "cmp",
    "comm",
    "command",
    "cp",
    "crontab",
    "curl",
    "cut",
    "date",
    "dd",
    "df",
    "diff",
    "dirname",
    "dnf",
    "docker",
    "du",
    "echo",
    "env",
    "eval",
    "exec",
    "exit",
    "expand",
    "export",
    "expr",
    "false",
    "fg",
    "file",
    "find",
    "fold",
    "getconf",
    "getopts",
    "git",
    "grep",
    "gunzip",
    "gzip",
    "hash",
    "head",
    "iconv",
    "id",
    "install",
    "jobs",
    "join",
    "jq",
    "kill",
    "link",
    "ln",
    "locale",
    "logger",
    "logname",
    "ls",
    "make",
    "mkdir",
    "mkfifo",
    "mktemp",
    "more",
    "mv",
    "nice",
    "nl",
    "nohup",
    "npm",
    "od",
    "openssl",
    "paste",
    "patch",
    "pathchk",
    "pip",
    "pr",
    "printf",
    "ps",
    "pwd",
    "python3",
    "read",
    "readlink",
    "readonly",
    "realpath",
    "renice",
    "rm",
    "rmdir",
    "rsync",
    "rustup",
    "scp",
    "sed",
    "service",
    "set",
    "sh",
    "sha256sum",
    "shift",
    "sleep",
    "sort",
    "split",
    "ssh",
    "stat",
    "strings",
    "stty",
    "su",
    "sudo",
    "systemctl",
    "tail",
    "tar",
    "tee",
    "test",
    "time",
    "timeout",
    "touch",
    "tput",
    "tr",
    "trap",
    "true",
    "tsort",
    "tty",
    "type",
    "ulimit",
    "umask",
    "unalias",
    "uname",
    "unexpand",
    "uniq",
    "unlink",
    "unset",
    "unzip",
    "uuidgen",
    "wait",
    "wc",
    "wget",
    "which",
    "who",
    "whoami",
    "xargs",
    "xz",
    "yes",
    "yum",
    "zip",
];

/// The names that the script runs as commands though the program does not declare them, they are not
/// builtins of bashrs, and they are not commands that most systems have.
pub(crate) fn unusual_commands(ast: &RestrictedAst) -> Vec<String> {
    let mut found = BTreeSet::new();
    let reached = names::reached_functions(ast);
    let bodies = ast
        .functions
        .iter()
        .filter(|f| reached.contains(f.name.as_str()));
    for function in bodies {
        walk::each_expr_of(&function.body, &mut |expr| {
            if let Expr::FunctionCall { name, .. } = expr {
                if is_unusual(name) && !ast.functions.iter().any(|f| f.name == *name) {
                    found.insert(name.clone());
                }
            }
        });
    }
    found.into_iter().collect()
}

fn is_unusual(name: &str) -> bool {
    // `__format_concat`, `rash_println` and the like are the parser's own. A path is not a command.
    let is_internal = name.starts_with("__") || name.starts_with("rash_") || name.contains("::");
    !is_internal && !crate::stdlib::is_stdlib_function(name) && !COMMON.contains(&name)
}
