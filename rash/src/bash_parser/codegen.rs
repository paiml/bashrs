//! Bash Code Generation
//!
//! Generates purified bash scripts from BashAst.
//! Used by the `bashrs purify` command to emit safe, deterministic bash.

use super::ast::*;
#[cfg(test)]
use super::codegen_test_expr::{
    condition as generate_test_expr, condition as generate_test_condition,
};

/// Generate purified bash from BashAst
///
/// This function transforms a BashAst into purified POSIX sh:
/// - Transforms #!/bin/bash → #!/bin/sh
/// - Ensures deterministic output (no $RANDOM, timestamps)
/// - Ensures idempotent operations (mkdir -p, rm -f)
/// - Quotes all variables for injection safety
///
/// Task 1.1: Shebang Transformation
pub fn generate_purified_bash(ast: &BashAst) -> String {
    let mut output = String::new();

    // Always start with POSIX sh shebang
    output.push_str("#!/bin/sh\n");

    // Generate statements
    for stmt in ast.statements.iter().filter(|s| !is_shebang(s)) {
        output.push_str(&generate_stmt(stmt, 0));
        output.push('\n');
    }

    output
}

/// Generate a single statement (top-level, no indentation)
pub(crate) fn generate_statement(stmt: &BashStmt) -> String {
    generate_stmt(stmt, 0)
}

/// Generate a statement with proper indentation at the given nesting level.
/// Each level adds 4 spaces of indentation.
fn generate_stmt(stmt: &BashStmt, indent: usize) -> String {
    let pad = "    ".repeat(indent);
    match stmt {
        BashStmt::Command {
            name,
            args,
            redirects,
            ..
        } => generate_command_stmt(&pad, name, args, redirects),
        BashStmt::Assignment {
            name,
            value,
            exported,
            ..
        } => generate_assignment_stmt(&pad, name, value, *exported),
        BashStmt::Comment { text, .. } => generate_comment_stmt(&pad, text),
        BashStmt::Function { name, body, .. } => generate_function_stmt(&pad, name, body, indent),
        BashStmt::If {
            condition,
            then_block,
            elif_blocks,
            else_block,
            ..
        } => generate_if_stmt(&pad, condition, then_block, elif_blocks, else_block, indent),
        BashStmt::For {
            variable,
            items,
            body,
            ..
        } => generate_loop_body(
            &format!("{}for {} in {}; do", pad, variable, generate_expr(items)),
            &pad,
            body,
            indent,
        ),
        BashStmt::ForCStyle {
            init,
            condition,
            increment,
            body,
            ..
        } => {
            let inner_pad = "    ".repeat(indent + 1);
            generate_for_c_style(&pad, &inner_pad, init, condition, increment, body, indent)
        }
        BashStmt::While {
            condition, body, ..
        } => generate_loop_body(
            &format!("{}while {}; do", pad, generate_condition(condition)),
            &pad,
            body,
            indent,
        ),
        BashStmt::Until {
            condition, body, ..
        } => generate_loop_body(
            &format!("{}while {}; do", pad, negate_condition(condition)),
            &pad,
            body,
            indent,
        ),
        BashStmt::Return { code, .. } => code.as_ref().map_or_else(
            || format!("{}return", pad),
            |c| format!("{}return {}", pad, generate_expr(c)),
        ),
        BashStmt::Case { word, arms, .. } => generate_case_stmt(&pad, word, arms, indent),
        BashStmt::Pipeline { commands, .. } => generate_pipeline(&pad, commands),
        BashStmt::AndList { left, right, .. } => {
            format!(
                "{}{} && {}",
                pad,
                generate_list_left(left),
                generate_statement(right)
            )
        }
        BashStmt::OrList { left, right, .. } => {
            format!(
                "{}{} || {}",
                pad,
                generate_list_left(left),
                generate_statement(right)
            )
        }
        BashStmt::BraceGroup { body, subshell, .. } => {
            generate_brace_group(&pad, body, *subshell, indent)
        }
        BashStmt::Coproc { name, body, .. } => generate_coproc(&pad, name, body),
        BashStmt::Select {
            variable,
            items,
            body,
            ..
        } => generate_loop_body(
            &format!("{}select {} in {}; do", pad, variable, generate_expr(items)),
            &pad,
            body,
            indent,
        ),
        BashStmt::Negated { command, .. } => {
            format!("{}! {}", pad, generate_statement(command))
        }
    }
}

/// The test held by a `[ ]` or `[[ ]]` command, which is its only argument.
pub(crate) fn bracket_test<'a>(name: &str, args: &'a [BashExpr]) -> Option<&'a TestExpr> {
    match args {
        [BashExpr::Test(test)] if name == "[" || name == "[[" => Some(test),
        _ => None,
    }
}

/// Generate the left side of `&&` or `||`. The shell never stops there under
/// `set -e`, so a compound test only needs braces.
fn generate_list_left(stmt: &BashStmt) -> String {
    match stmt {
        BashStmt::Command {
            name,
            args,
            redirects,
            ..
        } if redirects.is_empty() => match bracket_test(name, args) {
            Some(test) => super::codegen_test_expr::grouped(test),
            None => generate_statement(stmt),
        },
        _ => generate_statement(stmt),
    }
}

/// Generate a command statement (including declare/typeset POSIX conversion)
fn generate_command_stmt(
    pad: &str,
    name: &str,
    args: &[BashExpr],
    redirects: &[Redirect],
) -> String {
    if name == "declare" || name == "typeset" {
        return format!("{}{}", pad, generate_declare_posix(args, redirects));
    }
    let mut cmd = match bracket_test(name, args) {
        Some(test) => format!("{}{}", pad, super::codegen_test_expr::statement(test)),
        None => format!("{}{}", pad, name),
    };
    if bracket_test(name, args).is_none() {
        for arg in args {
            cmd.push(' ');
            cmd.push_str(&generate_expr(arg));
        }
    }
    for redirect in redirects {
        cmd.push(' ');
        cmd.push_str(&generate_redirect(redirect));
    }
    cmd
}

/// Generate an assignment statement
fn generate_assignment_stmt(pad: &str, name: &str, value: &BashExpr, exported: bool) -> String {
    let mut assign = pad.to_string();
    if exported {
        assign.push_str("export ");
    }
    assign.push_str(name);
    assign.push('=');
    assign.push_str(&generate_expr(value));
    assign
}

/// Is this comment text the rest of a `#!/bin/…` line?
fn is_shebang_text(text: &str) -> bool {
    text.starts_with("!/bin/") || text.starts_with(" !/bin/")
}

/// Is this statement a `#!/bin/…` line? The output has its own, so it gets no line at all.
fn is_shebang(stmt: &BashStmt) -> bool {
    matches!(stmt, BashStmt::Comment { text, .. } if is_shebang_text(text))
}

/// Generate a comment statement (skipping shebangs)
///
/// The text of a parsed comment keeps the space after `#`, so a space is added only when there
/// is none. Otherwise every pass would move the comment one column to the right.
fn generate_comment_stmt(pad: &str, text: &str) -> String {
    if is_shebang_text(text) {
        return String::new();
    }
    let gap = if text.starts_with([' ', '\t']) {
        ""
    } else {
        " "
    };
    format!("{pad}#{gap}{text}")
}

/// Generate a function definition

include!("codegen_generate.rs");

#[cfg(test)]
mod comment_stmt_tests {
    use super::generate_comment_stmt;

    #[test]
    fn comment_is_written_with_its_indent_and_a_hash() {
        assert_eq!(generate_comment_stmt("    ", "hello"), "    # hello");
    }

    #[test]
    fn shebang_comments_are_skipped_with_or_without_leading_space() {
        assert_eq!(generate_comment_stmt("", "!/bin/bash"), "");
        assert_eq!(generate_comment_stmt("", " !/bin/sh"), "");
    }

    #[test]
    fn test_1261_comment_keeps_the_space_it_has() {
        assert_eq!(generate_comment_stmt("", " hello"), "# hello");
        assert_eq!(generate_comment_stmt("", "\thello"), "#\thello");
    }

    #[test]
    fn test_1261_second_pass_changes_nothing() {
        let pass = |source: &str| {
            let ast = crate::bash_parser::BashParser::new(source)
                .and_then(|mut parser| parser.parse())
                .expect("the script parses");
            super::generate_purified_bash(&ast)
        };
        let once = pass("#!/bin/bash\n# note\n#tight\necho \"hi\"\n");
        assert_eq!(once, "#!/bin/sh\n# note\n# tight\necho hi\n");
        assert_eq!(pass(&once), once);
    }

    #[test]
    fn bang_comment_outside_the_bin_prefix_is_kept() {
        assert_eq!(
            generate_comment_stmt("", "!/usr/bin/env"),
            "# !/usr/bin/env"
        );
    }
}
