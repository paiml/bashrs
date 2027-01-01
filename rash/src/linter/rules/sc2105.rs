// SC2105: break/continue outside loop
//
// Detects break or continue statements used outside of loop contexts.
// These statements are only valid within while, for, until, or select loops.
//
// Examples:
// Bad:
//   if [ "$var" = "skip" ]; then
//       continue  # ERROR: not in a loop
//   fi
//
// Good:
//   for file in *.txt; do
//       if [ ! -r "$file" ]; then
//           continue  # OK: inside loop
//       fi
//   done

use crate::linter::shell_words::{self, ShellWord, SimpleCommand, WordRole};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use regex::Regex;

static LOOP_START: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\b(while|for|until|select)\s+").unwrap());

static LOOP_END: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\bdone\b").unwrap());

// Main's whole-word match; `is_not_a_command` drops only certain non-commands.
static BREAK_CONTINUE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"\b(break|continue)\b").unwrap());

/// Is the keyword at `line[start..end]` certainly NOT a command word?
///
/// Deny-list, deliberately narrow; when unsure this returns false and the
/// rule fires. Two shapes only:
/// - glued to a neighbour that makes it part of a larger word: `-`, `.`, `/`
///   or `=` right after it; `-`, `.`, `/` or `$` right before it, or `${`
///   (`no-break`, `--break`, `break.txt`, `$break`, `${break}`);
/// - an argument of another command, or a part of a word (see `is_argument`).
fn is_not_a_command(line: &str, start: usize, end: usize) -> bool {
    let next = line[end..].chars().next();
    if matches!(next, Some('-' | '.' | '/' | '=')) {
        return true;
    }
    match line[..start].chars().next_back() {
        Some('-' | '.' | '/' | '$') => return true,
        Some('{') if line[..start - 1].ends_with('$') => return true,
        _ => {}
    }
    is_argument(line, start, end)
}

/// Is the keyword an argument of another command or the file of a redirection
/// (`[ "$o" = continue ]`, `log break`, `echo x > break`), or only a part of a
/// word (`x=break`, `local x=continue`)? (GH-1382)
///
/// [`shell_words`] gives the words and their roles; it knows quotes, operators,
/// assignments, `$(...)` and wrappers such as `command` and `builtin`. A word
/// with a quote or an expansion exempts nothing: a line can start inside a
/// quoted text, and `$(break)` runs a command.
fn is_argument(line: &str, start: usize, end: usize) -> bool {
    let is_plain = |w: &ShellWord| {
        let mut bytes = w.raw.bytes();
        bytes.all(|b| b.is_ascii_alphanumeric() || b"_=+[]".contains(&b))
    };
    let holds = |w: &&ShellWord| w.col <= start + 1 && end < w.col + w.raw.len() && is_plain(w);
    let is_no_command = |w: &ShellWord| {
        let is_part = w.raw.len() > end - start;
        is_part || matches!(w.role, WordRole::Argument | WordRole::RedirectTarget)
    };
    let commands = shell_words::simple_commands(line);
    let found = commands
        .iter()
        .find_map(|cmd| Some((cmd, cmd.words.iter().find(holds)?)));
    found.is_some_and(|(cmd, word)| is_no_command(word) && !may_be_builtin(cmd))
}

/// `"builtin" break` still leaves the loop, and so do `"command"` and `"eval"`, but this
/// rule cannot read the name: the text of a string reaches it as a row of `x` (see
/// `quoting::mask_literals`).
fn may_be_builtin(cmd: &SimpleCommand) -> bool {
    let is_masked = |w: &ShellWord| {
        let is_a_name = |name: &&str| "x".repeat(name.len()) == w.literal;
        w.role == WordRole::CommandName
            && w.raw != w.literal
            && ["eval", "builtin", "command"].iter().any(is_a_name)
    };
    cmd.words.iter().any(is_masked)
}

/// One occurrence of a loop-structure keyword on a physical line, tagged
/// with its byte position so events on the same line can be replayed in the
/// order the shell would actually encounter them (PMAT-244).
enum LineEvent {
    LoopStart,
    LoopEnd,
    BreakContinue {
        keyword: &'static str,
        start: usize,
        end: usize,
    },
}

/// Collect every loop-start, loop-end and break/continue occurrence on a
/// single physical line, in left-to-right (byte) order.
fn line_events(line: &str) -> Vec<(usize, LineEvent)> {
    let mut events: Vec<(usize, LineEvent)> = Vec::new();

    for m in LOOP_START.find_iter(line) {
        events.push((m.start(), LineEvent::LoopStart));
    }
    // `done='1'` and `echo done` end no loop (#1506).
    let ends = LOOP_END.find_iter(line);
    for m in ends.filter(|m| !is_not_a_command(line, m.start(), m.end())) {
        events.push((m.start(), LineEvent::LoopEnd));
    }
    for caps in BREAK_CONTINUE.captures_iter(line) {
        let m = caps.get(1).expect("group 1 always participates");
        if is_not_a_command(line, m.start(), m.end()) {
            continue;
        }
        let keyword = if m.as_str() == "break" {
            "break"
        } else {
            "continue"
        };
        events.push((
            m.start(),
            LineEvent::BreakContinue {
                keyword,
                start: m.start(),
                end: m.end(),
            },
        ));
    }

    events.sort_by_key(|(pos, _)| *pos);
    events
}

/// Replay one physical line's loop-structure events in order, updating the
/// running loop-depth and reporting any break/continue seen while the depth
/// is zero. Returns the loop-depth carried forward to the next line.
fn process_line(
    line: &str,
    line_num: usize,
    mut loop_depth: usize,
    result: &mut LintResult,
) -> usize {
    for (_, event) in line_events(line) {
        match event {
            LineEvent::LoopStart => loop_depth += 1,
            LineEvent::LoopEnd => loop_depth = loop_depth.saturating_sub(1),
            LineEvent::BreakContinue {
                keyword,
                start,
                end,
            } => {
                if loop_depth == 0 {
                    let diagnostic = Diagnostic::new(
                        "SC2105",
                        Severity::Error,
                        format!("'{}' is only valid in loops", keyword),
                        Span::new(line_num, start + 1, line_num, end + 1),
                    );
                    result.add(diagnostic);
                }
            }
        }
    }
    loop_depth
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let mut loop_depth: usize = 0;

    for (i, line) in source.lines().enumerate() {
        let line_num = i + 1;
        let trimmed = line.trim_start();

        // Skip comments
        if trimmed.starts_with('#') {
            continue;
        }

        loop_depth = process_line(line, line_num, loop_depth, &mut result);
    }

    result
}

#[cfg(test)]
#[path = "sc2105_tests.rs"]
mod sc2105_tests;
