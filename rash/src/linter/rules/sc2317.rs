// SC2317: Command appears to be unreachable (dead code)
use crate::linter::shell_words::{self, ShellWord, SimpleCommand, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};

/// ## Lexer-context history (PMAT-257, GH-312)
///
/// The original implementation matched `exit`/`return` (followed by a
/// number) anywhere in the line's raw text via regex. That reads the word
/// `exit` as an exit statement even when it is text inside a quoted argument
/// (`echo "exit the loop"`), and — because a single hit sets `found_exit` and
/// the very next non-reset line reports and `break`s the whole scan — a false
/// hit like that can also swallow a genuinely unreachable line that follows a
/// *real* `exit`/`return` later in the same file. `exit`/`return` are only a
/// statement when they are in command position; this now goes through
/// [`crate::linter::shell_words`], the same word/role analysis SC2046, SEC002
/// and IDEM002 use, so quoted text is never mistaken for the command.
///
/// Behind a program that starts another one (`sudo exit 1`) it is a program too,
/// and the script goes on (GH-1382).
fn is_bare_exit(cmd: &SimpleCommand) -> bool {
    let starts_a_program =
        |w: &ShellWord| w.role == WordRole::Reserved && STARTERS.contains(&w.literal.as_str());
    matches!(cmd.name.as_deref(), Some("exit") | Some("return"))
        && !cmd.words.iter().any(starts_a_program)
        && cmd.words.iter().any(is_status)
}

/// Programs that start the program named after them
const STARTERS: &[&str] = &[
    "sudo", "doas", "env", "nohup", "nice", "ionice", "setsid", "stdbuf", "timeout", "busybox",
    "xargs",
];

/// A number as the argument. The text of a string reaches the rule as a row of `x`
/// (see `quoting::mask_literals`).
fn is_status(w: &ShellWord) -> bool {
    let is_quoted = w.raw != w.literal;
    w.role == WordRole::Argument
        && !w.literal.is_empty()
        && w.expansions.is_empty()
        && w.substitutions.is_empty()
        && w.literal
            .bytes()
            .all(|b| b.is_ascii_digit() || (is_quoted && b == b'x'))
}

/// A block that is open at some place of a line
#[derive(Clone, Copy, PartialEq)]
enum Block {
    /// `{ ... }` that runs whenever the code before it does
    Group,
    /// `( ... )`, where `exit` only leaves the block
    Subshell,
    /// Any other: it may not run, or only when the function is called
    Other,
}

/// What can stand between two commands, the longer ones first
const OPERATORS: [&str; 18] = [
    ";;&", ";;", ";&", ";", "&&", "&>", "&", "||", "|&", "|", ">&", ">|", ">", "<&", "<", "(", ")",
    "#",
];

/// What is known at some place of a line, read from left to right (GH-1382).
#[derive(Default)]
struct Line {
    open: Vec<Block>,
    /// How many blocks were open at an `exit` that always runs
    exit: Option<usize>,
    /// That `exit` is in the last command or block so far
    is_last: bool,
    /// The next command may not run, or runs in a shell of its own
    is_conditional: bool,
    /// Right after `f()`
    is_header: bool,
}

impl Line {
    /// The operators and parentheses between two commands
    fn operators(&mut self, mut text: &str) {
        while let Some(start) = text.find(['&', '|', ';', '(', ')', '<', '>', '#']) {
            text = &text[start..];
            let operator = OPERATORS.iter().find(|op| text.starts_with(**op));
            let Some(operator) = operator.filter(|op| **op != "#") else {
                return;
            };
            text = &text[operator.len()..];
            self.operator(operator, text);
        }
    }

    fn operator(&mut self, operator: &str, rest: &str) {
        match operator {
            "&&" | "||" => self.is_conditional = true,
            // The command before runs in a shell of its own
            "&" | "|" | "|&" => {
                self.is_conditional = operator != "&";
                self.exit = self.exit.filter(|_| !self.is_last);
            }
            ";" | ";;" | ";&" | ";;&" => {
                self.is_conditional = false;
                self.is_header = false;
                // The end of the arm of a `case`
                self.exit = self.exit.filter(|_| operator == ";");
            }
            "(" if rest.trim_start().starts_with(')') => self.is_header = true,
            "(" => self.open.push(Block::Subshell),
            // Any other `)` ends the pattern of a `case`
            ")" if self.open.last() == Some(&Block::Subshell) => self.close(),
            _ => {}
        }
    }

    fn command(&mut self, cmd: &SimpleCommand) {
        self.is_last = false;
        let mut may_not_run = std::mem::take(&mut self.is_header) || self.is_conditional;
        let reserved = cmd.words.iter().filter(|w| w.role == WordRole::Reserved);
        for word in reserved {
            match word.literal.as_str() {
                "{" if !may_not_run => self.open.push(Block::Group),
                "{" | "if" | "while" | "until" | "for" | "select" | "case" => {
                    self.open.push(Block::Other);
                }
                "function" | "coproc" => may_not_run = true,
                "else" | "elif" => self.exit = None,
                "}" | "fi" | "done" | "esac" => self.close(),
                _ => {}
            }
        }
        let is_outer = self.exit.is_none_or(|depth| depth > self.open.len());
        if is_bare_exit(cmd) && !self.is_conditional && is_outer {
            self.exit = Some(self.open.len());
            self.is_last = true;
        }
    }

    /// The code after a block can be reached, unless the block is a plain `{ ... }`.
    fn close(&mut self) {
        let block = self.open.pop();
        let is_inside = self.exit.is_some_and(|depth| depth > self.open.len());
        if block == Some(Block::Group) && is_inside {
            self.exit = Some(self.open.len());
            self.is_last = true;
        } else if block.is_none() || is_inside {
            self.exit = None;
        }
    }
}

/// Whether an `exit N` or `return N` on this line always runs, so that nothing goes on
/// to the next line. `goes_on`: the line before ends in `||`, `&&`, `|` or `\`.
fn ends_the_code(line: &str, goes_on: bool) -> bool {
    let mut state = Line {
        is_conditional: goes_on,
        ..Line::default()
    };
    let mut end = 0;
    for cmd in shell_words::simple_commands(line) {
        let (Some(first), Some(last)) = (cmd.words.first(), cmd.words.last()) else {
            continue;
        };
        // The commands in a `$( )` come after all others
        let Some(between) = line.get(end..first.col - 1) else {
            continue;
        };
        state.operators(between);
        state.command(&cmd);
        end = last.col - 1 + last.raw.len();
    }
    state.operators(line.get(end..).unwrap_or_default());
    state.exit.is_some()
}

/// Issue #108: `;;`, `;&` and `;;&` are case-terminator syntax, not code.
fn is_case_terminator(trimmed: &str) -> bool {
    trimmed == ";;" || trimmed == ";&" || trimmed == ";;&"
}

/// Reset points: a block closer (`}`, `fi`, `done`, `esac`), another branch
/// (`else`, `elif`) or a case clause pattern (`--help|-h)`, `*)`, `a)`) each
/// start a fresh reachability context. `$(...)`/`(...)` are excluded so a real
/// subshell isn't mistaken for a clause pattern (Issue #108).
fn resets_reachability(trimmed: &str) -> bool {
    let is_block_closer = ["}", "fi", "done", "esac", "else", "elif"]
        .iter()
        .any(|word| trimmed.starts_with(word));
    let is_case_clause =
        trimmed.ends_with(')') && !trimmed.contains("$(") && !trimmed.starts_with('(');
    is_block_closer || is_case_clause
}

fn unreachable_diagnostic(line_num_1indexed: usize, line: &str, exit_line: usize) -> Diagnostic {
    Diagnostic::new(
        "SC2317",
        Severity::Warning,
        format!(
            "Command appears to be unreachable (code after exit/return on line {})",
            exit_line + 1
        ),
        Span::new(line_num_1indexed, 1, line_num_1indexed, line.len() + 1),
    )
}

/// The first line that nothing reaches, and the line of the `exit` before it. Both
/// count from 0.
fn first_unreachable(source: &str) -> Option<(usize, usize)> {
    let mut exit_line = None;
    let mut goes_on = false;
    for (number, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let ends = ["\\", "&&", "|"];
        let is_next_part =
            std::mem::replace(&mut goes_on, ends.iter().any(|end| trimmed.ends_with(end)));
        if is_case_terminator(trimmed) || resets_reachability(trimmed) {
            exit_line = None;
        } else if let Some(exit) = exit_line {
            return Some((number, exit));
        } else if ends_the_code(trimmed, is_next_part) {
            exit_line = Some(number);
        }
    }
    None
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    // Only one finding for a file
    if let Some((number, exit)) = first_unreachable(source) {
        let line = source.lines().nth(number).unwrap_or_default();
        result.add(unreachable_diagnostic(number + 1, line, exit));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2317_unreachable_after_exit() {
        let code = r#"
exit 1
echo "unreachable"
"#;
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2317_unreachable_after_return() {
        let code = r#"
return 0
echo "unreachable"
"#;
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2317_in_function_ok() {
        let code = r#"
foo() {
    return 0
}
echo "reachable"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_comment_ok() {
        let code = r#"
exit 1
# echo "commented"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_empty() {
        assert_eq!(check("").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_normal() {
        assert_eq!(check("echo test").diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_if_block_ok() {
        let code = r#"
if [ $x -eq 1 ]; then
    exit 1
fi
echo "reachable"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_empty_line_ok() {
        let code = r#"
exit 1

"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_just_exit_ok() {
        let code = "exit 0";
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2317_multiple_commands() {
        let code = r#"
return 1
cmd1
cmd2
"#;
        // Only warns once
        assert_eq!(check(code).diagnostics.len(), 1);
    }

    // Issue #93: Conditional exit (cmd || exit) should NOT flag subsequent code
    #[test]
    fn test_issue_93_conditional_exit_or_ok() {
        // From issue #93: cd /tmp || exit 1 followed by code
        let code = r#"
cd /tmp || exit 1
echo "reachable"
"#;
        assert_eq!(
            check(code).diagnostics.len(),
            0,
            "SC2317 must NOT flag code after cmd || exit 1"
        );
    }

    #[test]
    fn test_issue_93_conditional_exit_and_ok() {
        // cmd && exit 1 - exit only on success, code after is reachable
        let code = r#"
test -f /nonexistent && exit 1
echo "reachable"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_issue_93_conditional_return_ok() {
        let code = r#"
check_something || return 1
echo "continue"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_issue_93_standalone_exit_still_flags() {
        // Standalone exit 1 (not conditional) SHOULD flag subsequent code
        let code = r#"
exit 1
echo "unreachable"
"#;
        assert_eq!(
            check(code).diagnostics.len(),
            1,
            "Standalone exit should still flag unreachable code"
        );
    }

    // Issue #108: Case statement ;; after exit should NOT be flagged
    #[test]
    fn test_issue_108_case_terminator_after_exit() {
        // The ;; is required syntax, not unreachable code
        let code = r#"
case "$1" in
    --help|-h)
        show_help
        exit 0
        ;;
    --dry-run)
        DRY_RUN=true
        ;;
esac
echo "reachable"
"#;
        assert_eq!(
            check(code).diagnostics.len(),
            0,
            "SC2317 must NOT flag ;; after exit in case statement"
        );
    }

    #[test]
    fn test_issue_108_case_clause_resets_context() {
        // Each case clause is a new reachability context
        let code = r#"
case "$1" in
    a)
        exit 1
        ;;
    b)
        echo "reachable in different clause"
        ;;
esac
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_issue_108_esac_resets_context() {
        // Code after esac should be reachable
        let code = r#"
case "$1" in
    *)
        exit 1
        ;;
esac
echo "reachable after case"
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    #[test]
    fn test_issue_108_fallthrough_terminators() {
        // ;& and ;;& are also valid case terminators
        let code = r#"
case "$1" in
    a)
        exit 1
        ;&
    b)
        echo "fallthrough"
        ;;&
esac
"#;
        assert_eq!(check(code).diagnostics.len(), 0);
    }

    /// The number of findings of the whole linter for `line` and one more command
    fn findings(line: &str) -> usize {
        let code = format!("#!/bin/bash\n{line}\necho after\n");
        let result = crate::linter::rules::lint_shell(&code);
        let found = result.diagnostics.iter().filter(|d| d.code == "SC2317");
        found.count()
    }

    /// GH-1382: `bash` runs the next line after each of these: the `exit` may not run,
    /// belongs to a function or another shell, or is text.
    #[test]
    fn test_1382_sc2317_an_exit_that_may_not_end_the_script_is_not_reported() {
        for line in [
            "f() { return 0; }",
            "f () { echo a; return 0; }",
            "f ( ) { return 0; }",
            "function f { return 0; }",
            "function f() { exit 1; }",
            "f() ( exit 1 )",
            "f() { exit 1; }; f x || true",
            "f() {\n  echo a; return 1; }",
            "f() { echo a\n  return 1; }",
            "coproc c { exit 1; }",
            "coproc { exit 1; }",
            "if x; then exit 1; fi",
            "if x; then { exit 1; }; fi",
            "{ if x; then exit 1; fi; }",
            "if x; then\n  exit 1\nelse\n  echo a\nfi",
            "if x; then\n  exit 1\nelif y; then\n  echo a\nfi",
            "while x; do exit 1; done",
            "until x; do return 1; done",
            "for i in $x; do exit 1; done",
            "select i in $x; do exit 1; done",
            "case $x in a) exit 1;; esac",
            "case $x in (a) exit 1;; esac",
            "case $x in\n  a) exit 1 ;;\n  b) echo a ;;\nesac",
            "case $x in\n  a) exit 1 ;&\n  b) echo a ;;&\nesac",
            "x && exit 1",
            "x || { exit 1; }",
            "x && { echo a; exit 1; }",
            "[ -f a ] || { echo a >&2; exit 2; }",
            "x ||\n  exit 1",
            "x &&\n  { echo a; exit 1; }",
            "x || \\\n  exit 1",
            "echo a \\\n  exit 1",
            "(exit 1)",
            "( { exit 1; } )",
            "{ ( exit 1 ); }",
            "x=$(exit 1)",
            "echo $(exit 1) `exit 1`",
            "exit 1 &",
            "{ exit 1; } &",
            "exit 1 | cat",
            "{ exit 1; } | cat",
            "echo a | exit 1",
            "echo a |\n  exit 1",
            "sudo exit 1",
            "env exit 1",
            "# exit 1",
            "echo a # ; exit 1",
            "trap 'exit 1' INT",
            "cat <<EOF\nexit 1\nEOF",
            "cat <<- 'EOF'\nexit 1\nEOF",
            "awk 'END {\n  exit 1\n}' f",
        ] {
            assert_eq!(findings(line), 0, "{line}");
        }
    }

    /// GH-1382, the other direction: nothing after these runs.
    #[test]
    fn test_1382_sc2317_an_exit_that_always_runs_is_still_reported() {
        for line in [
            "exit 1",
            "return 0",
            "exit \"1\"",
            "exit 1 # why",
            "exit 1; # why",
            "exit 1 >&2",
            "exit 1 &>f",
            "exit 1; >&2 echo a",
            ">&2 exit 1",
            ">|f exit 1",
            "x=1 exit 1",
            "! exit 1",
            "time exit 1",
            "command exit 1",
            "builtin exit 1",
            "echo a; exit 1",
            "echo a; exit 1; echo b",
            "echo a & exit 1",
            "x && y; exit 1",
            "echo a | cat; exit 1",
            "x=$(exit 1); exit 2",
            "{ exit 1; }",
            "{ exit 1; } || true",
            "{ { exit 1; }; }",
            "{ echo a; exit 1; } >&2",
            "if x; then exit 1; fi; exit 2",
            "f() { return 0; }; exit 1",
            "case $x in a) echo a;; esac; exit 1",
            "(exit 1); exit 2",
            "if x; then exit 1",
            "if x; then\n  exit 1\n  echo a\nfi",
            "f() {\n  return 1\n  echo a\n}",
            "while x; do\n  exit 1\n  echo a\ndone",
            "case $x in\n  a) exit 1\n    echo a ;;\nesac",
        ] {
            assert_eq!(findings(line), 1, "{line}");
        }
    }

    // GH-312: the word `exit` inside a quoted argument is text, not a
    // command.
    #[test]
    fn test_PMAT257_gh312_sc2317_exit_inside_a_quoted_word_is_text() {
        let code = r#"
echo "exit 0 to stop the script early"
echo "reachable"
"#;
        assert_eq!(
            check(code).diagnostics.len(),
            0,
            "SC2317 must not flag a quoted mention of exit as a command"
        );
    }

    // GH-312: the companion half of the same defect - a real, unconditional
    // `exit 0` still makes the following code unreachable.
    #[test]
    fn test_PMAT257_gh312_sc2317_real_unreachable_code_after_exit_is_reported() {
        let code = r#"
exit 0
echo "really unreachable"
"#;
        assert_eq!(
            check(code).diagnostics.len(),
            1,
            "SC2317 must still fire on code after a real exit 0"
        );
    }

    #[test]
    fn test_1499_sc2317_or_group_exit_is_reachable() {
        for code in [
            "#!/bin/sh\nset -eu\ntrue || { echo no >&2; exit 1; }\necho after\n",
            "#!/bin/sh\nset -eu\ntrue || {\n  echo no >&2\n  exit 1\n}\necho after\n",
            "#!/bin/sh\nset -eu\nfalse && { echo bad >&2; exit 1; }\necho after\n",
            "f() { true || { echo no >&2; return 1; }; echo after; }\n",
            "#!/bin/sh\nset -eu\ntrue || { echo no >&2; exit 1; echo dead; }\necho after\n",
        ] {
            assert_eq!(check(code).diagnostics.len(), 0, "{code}");
        }
        let unconditional = "#!/bin/sh\nset -eu\n{ echo no >&2; exit 1; }\necho after\n";
        assert_eq!(check(unconditional).diagnostics.len(), 1);
    }
}
