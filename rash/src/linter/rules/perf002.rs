//! PERF002: Command substitution inside loop body
//!
//! **Rule**: Detect `$(...)` inside for/while loop bodies
//!
//! **Why this matters**:
//! Command substitution in a loop forks a subshell on every iteration,
//! causing significant performance degradation for large iteration counts.
//! Moving the substitution outside the loop can dramatically improve performance.
//!
//! **Auto-fix**: None (manual refactoring required)
//!
//! ## Examples
//!
//! Bad (forks subshell each iteration):
//! ```bash
//! for i in $(seq 1 100); do
//!     owner=$(stat -c '%U' "$i")
//!     echo "$owner"
//! done
//! ```
//!
//! Good (compute once outside loop):
//! ```bash
//! owners=$(stat -c '%U' *)
//! for i in $(seq 1 100); do
//!     echo "$i"
//! done
//! ```

use crate::linter::quoting::mask_inert;
use crate::linter::shell_words::{Reach, Script, ScriptCommand, WordRole};
use crate::linter::arrays::is_name;
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::collections::HashSet;

/// A loop: the blocks around the commands of its body, and what changes in it.
struct Loop {
    body: Vec<u32>,
    /// The substitution that the loop itself is in.
    parent: Option<usize>,
    changed: Changed,
}

impl Loop {
    fn starting_at(script: &Script<'_>, at: usize) -> Option<Self> {
        let commands = script.commands().get(at..)?;
        let header = commands.first().filter(|c| is_loop_header(c))?;
        // `do` closes the block of the header and opens that of the body.
        let depth = header.blocks.len();
        let (own, around) = header.blocks.split_last()?;
        let is_body = |c: &&ScriptCommand| {
            c.blocks.starts_with(around) && c.blocks.get(depth - 1).is_some_and(|b| b != own)
        };
        let first = commands.iter().find(is_body)?;
        let body = first.blocks.get(..depth)?.to_vec();
        let last = commands.iter().rposition(|c| c.blocks.starts_with(&body))?;
        Some(Self {
            changed: Changed::by(script, commands.get(..=last)?),
            parent: header.parent,
            body,
        })
    }

    /// Only outermost substitutions count: `$(f "$n" "$(date)")` cannot move as a whole.
    fn runs(&self, c: &ScriptCommand) -> bool {
        c.parent == self.parent && c.blocks.starts_with(&self.body)
    }
}

fn is_loop_header(c: &ScriptCommand) -> bool {
    let is_loop = |raw: &str| matches!(raw, "for" | "while" | "until" | "select");
    let mut words = c.words().iter();
    c.reach == Reach::Code && words.any(|w| w.role == WordRole::Reserved && is_loop(&w.raw))
}

/// The names that change from one pass of a loop to the next (#1460).
struct Changed {
    names: HashSet<String>,
    /// `shift` or `set` runs in the loop: `$1`, `$#` and `$@` change.
    parameters: bool,
}

/// Parameters with a new value each time they are read, or after each command.
const NEVER_CONSTANT: &[&str] = &[
    "RANDOM", "SRANDOM", "SECONDS", "LINENO", "EPOCHSECONDS", "EPOCHREALTIME", "?", "!",
];

impl Changed {
    /// What `commands` change, from the header of a loop to its last command.
    fn by(script: &Script<'_>, commands: &[ScriptCommand]) -> Self {
        let mut out = Self {
            names: HashSet::new(),
            parameters: false,
        };
        commands.iter().for_each(|c| out.add(c));
        let line_of = |c: Option<&ScriptCommand>| c.map_or(1, |c| script.position(c.start()).0);
        let lines = line_of(commands.first())..=line_of(commands.last());
        // `((n++))` and `$((n = 1))` write; `$((n + 1))` only reads.
        let arithmetic = lines.filter_map(|n| script.line(n).split_once("(("));
        let writes = |text: &str| ["=", "++", "--"].iter().any(|op| text.contains(op));
        for (_, text) in arithmetic.filter(|(_, text)| writes(text)) {
            out.names.extend(names(text).map(str::to_string));
        }
        out
    }

    fn add(&mut self, c: &ScriptCommand) {
        const WRITERS: &[&str] = &[
            "for", "select", "read", "mapfile", "readarray", "getopts", "printf", "let",
        ];
        let is_writer = c.words().iter().any(|w| WRITERS.contains(&w.raw.as_str()));
        for w in c.words() {
            let target = w.raw.split(['=', '[', '+']).next().unwrap_or("");
            if is_name(target) && (is_writer || w.raw.contains('=')) {
                self.names.insert(target.to_string());
            }
        }
        self.parameters |= c.is_named("shift") || c.is_named("set");
    }

    fn is_used_in(&self, text: &str) -> bool {
        // Arithmetic reads a name without a `$`.
        if text.contains("((") && names(text).any(|n| self.names.contains(n)) {
            return true;
        }
        text.match_indices('$').any(|(at, _)| {
            let rest = text.get(at + 1..).unwrap_or("");
            let rest = rest.strip_prefix('{').unwrap_or(rest);
            let is_name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
            // `${#n}` and `${!n}`, but not `$#` and `$!`.
            let named = rest.strip_prefix(['#', '!']);
            let rest = named.filter(|n| n.starts_with(is_name_char)).unwrap_or(rest);
            let end = rest.find(|c: char| !is_name_char(c));
            let name = rest.get(..end.unwrap_or(rest.len())).unwrap_or("");
            let special = rest.get(..1).unwrap_or("");
            let is_parameter = matches!(special, "@" | "*" | "#") || matches!(name.as_bytes(), [b'1'..=b'9', ..]);
            self.names.contains(name)
                || NEVER_CONSTANT.contains(&name)
                || (name.is_empty() && NEVER_CONSTANT.contains(&special))
                || (self.parameters && is_parameter)
        })
    }
}

fn names(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|n| is_name(n))
}

fn report(result: &mut LintResult, line: usize, col: usize) {
    let span = Span::new(line, col, line, col + 2);
    result.add(Diagnostic::new(
        "PERF002",
        Severity::Warning,
        "Command substitution inside loop body forks a subshell each iteration. Consider moving outside the loop.",
        span,
    ));
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    // `$n` in `'...'` is text.
    let masked = mask_inert(source);
    let commands = script.commands();
    let loops = (0..commands.len()).filter_map(|at| Loop::starting_at(&script, at));
    let loops: Vec<Loop> = loops.collect();

    let mut found: Vec<usize> = Vec::new();
    for c in script.code() {
        // The last one that starts is the innermost.
        let Some(inner) = loops.iter().rev().find(|l| l.runs(c)) else {
            continue;
        };
        for e in c.words().iter().flat_map(|w| &w.substitutions) {
            let text = masked.get(e.col - 1..e.end_col - 1).unwrap_or(&e.text);
            if !inner.changed.is_used_in(text) {
                found.push(e.col - 1);
            }
        }
    }
    // One report for a line.
    found.sort_unstable();
    let mut places: Vec<_> = found.iter().map(|at| script.position(*at)).collect();
    places.dedup_by_key(|(line, _)| *line);
    for (line, col) in places {
        report(&mut result, line, col);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_perf002_detects_subst_in_for_loop() {
        let script = "for i in 1 2 3; do\n    val=$(echo hello)\ndone";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "PERF002");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
    }

    #[test]
    fn test_perf002_detects_subst_in_while_loop() {
        let script = "while true; do\n    val=$(date)\ndone";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_perf002_no_flag_outside_loop() {
        let script = "val=$(echo hello)\necho $val";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_perf002_no_flag_loop_control() {
        let script = "for i in $(seq 1 10); do\n    echo $i\ndone";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_perf002_no_fix_provided() {
        let script = "for i in 1 2 3; do\n    val=$(echo hello)\ndone";
        let result = check(script);
        assert!(result.diagnostics[0].fix.is_none());
    }

    #[test]
    fn test_perf002_skip_comments() {
        let script = "for i in 1 2 3; do\n    # val=$(echo hello)\ndone";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);
    }

    // GH-313: `$((...))` arithmetic expansion is not a command substitution -
    // the shell evaluates it in-process, forking no subshell.
    #[test]
    fn test_PMAT257_gh313_perf002_arithmetic_expansion_is_not_a_subshell() {
        let script = "for i in 1 2 3; do\n    j=$(( i + 1 ))\n    echo $j\ndone";
        let result = check(script);
        assert_eq!(result.diagnostics.len(), 0);

        // A real command substitution in a loop body must still be reported.
        let real = "for i in 1 2 3; do\n    d=$(date)\ndone";
        let result = check(real);
        assert_eq!(result.diagnostics.len(), 1);
    }

    fn first_col(line: &str) -> Option<usize> {
        let result = check(&format!("for i in a; do\n{line}\ndone"));
        result.diagnostics.first().map(|d| d.span.start_col)
    }

    // The column is the 1-indexed byte offset of the `$` or backtick that opens
    // the substitution. Expected values are traced through the lexer in
    // shell_words.rs.
    #[test]
    fn test_perf002_first_subst_col_is_dollar_byte_plus_one() {
        assert_eq!(first_col("echo $(date)"), Some(6));
        // `é` is two bytes, so the `$` sits at byte index 3 and column 4.
        assert_eq!(first_col("é $(date)"), Some(4));
    }

    #[test]
    fn test_perf002_first_subst_col_is_backtick_byte_plus_one() {
        assert_eq!(first_col("echo `date`"), Some(6));
        assert_eq!(first_col("echo hi `a` `b`"), Some(9));
    }

    #[test]
    fn test_perf002_first_subst_col_leftmost_marker_and_double_quotes() {
        // Two markers on the line: the leftmost one is reported.
        assert_eq!(first_col("echo hi $(a) $(b)"), Some(9));
        // A marker inside double quotes is still a command substitution.
        assert_eq!(first_col("echo \"x $(date)\""), Some(9));
    }

    #[test]
    fn test_perf002_first_subst_col_none_for_non_substitutions() {
        // `$((...))` is arithmetic expansion, not a command substitution.
        assert_eq!(first_col("echo $((1+2))"), None);
        // Inside single quotes the `$(` is literal text.
        assert_eq!(first_col("echo '$(date)'"), None);
        // A `#` that starts a word begins a comment, so the `$(` after it is ignored.
        assert_eq!(first_col("echo hi # $(date)"), None);
    }

    #[test]
    fn test_perf002_span() {
        let span = check("for a in b; do\n  c $(d)\ndone").diagnostics.remove(0).span;
        assert_eq!((span.start_line, span.start_col), (2, 5));
        assert_eq!((span.end_line, span.end_col), (2, 7));
    }

    fn lines(source: &str) -> Vec<usize> {
        let found = check(source).diagnostics.into_iter();
        found.map(|d| d.span.start_line).collect()
    }

    /// `done` closes a loop only as a command, and `do` opens a body only as one.
    #[test]
    fn test_PERF002_where_a_loop_ends() {
        for (body, expected) in [
            ("done", vec![]),
            ("done > out.txt", vec![]),
            ("done; echo hi", vec![]),
            ("done | sort", vec![]),
            ("donex", vec![4]),
            ("donex > out.txt", vec![4]),
            ("Done", vec![4]),
            ("echo done", vec![4]),
            ("echo '\ndone\n'", vec![6]),
        ] {
            let source = format!("while a; do\n  b\n{body}\nx=$(date)\n");
            assert_eq!(lines(&source), expected, "{source}");
        }
        for header in [
            "for f in $(ls)\ndo",
            "for f in $(ls); do",
            "for f in $(ls);do",
            "while a $(b)\ndo",
            "until a $(b); do",
            "select f in $(ls); do",
            "for ((i = $(a); i < 3; i++)); do",
            "if a; then for f in $(ls); do",
        ] {
            let at = header.lines().count() + 1;
            let source = format!("{header}\nx=$(date)\ndone");
            assert_eq!(lines(&source), [at], "{source}");
        }
    }

    /// What makes a substitution differ from one pass to the next.
    #[test]
    fn test_1460_perf002_what_changes() {
        let is_reported = |line: &str, used: &str| {
            let source = format!("while a; do\n{line}\nx=$(b {used})\ndone");
            !lines(&source).is_empty()
        };
        for (line, used) in [
            ("n=1", "$n"),
            ("n=1", "${n}"),
            ("n=1", "${#n}"),
            ("n=1", "${!n}"),
            ("n=1", "\"${n%x}\""),
            ("n+=1", "$n"),
            ("n[0]=1", "$n"),
            ("read -r n", "$n"),
            ("printf -v n x", "$n"),
            ("export n=1", "$n"),
            ("((n_1++))", "$n_1"),
            ("d=$((n--))", "$n"),
            ("d=$((n = 1))", "$n"),
            ("n=1", "$((n + 1))"),
            ("shift", "$1"),
            ("shift", "\"$@\""),
            ("shift", "$*"),
            ("shift", "$#"),
            ("shift", "${#}"),
            ("shift", "${@:2}"),
            ("set -- c", "${9}"),
            (":", "$RANDOM"),
            (":", "${SECONDS}"),
            (":", "$?"),
            (":", "$!"),
        ] {
            assert!(!is_reported(line, used), "{line}: {used}");
        }
        for (line, used) in [
            (":", "$n"),
            (":", "$1"),
            (":", "$#"),
            ("n=1", "n"),
            ("n=1", "$m"),
            ("n=1", "$n1"),
            ("n=1", "'$n'"),
            ("n=1", "$((1 + 1))"),
            ("n=1", "$((m + 1))"),
            ("d=$((n + 1))", "$n"),
            ("echo n", "$n"),
            ("((m++))", "$n"),
            ("(m; n)", "$n"),
            ("shift", "$0"),
            ("shift", "$n"),
            ("shift", "$$"),
        ] {
            assert!(is_reported(line, used), "{line}: {used}");
        }
        // Arithmetic counts on every line of the loop, and only there.
        let source = "((n++))\nfor a in b; do\nx=$(b $n)\ndone\n((n++))";
        assert_eq!(lines(source), [3]);
        assert!(lines("while ((n++)); do\nx=$(b $n)\ndone").is_empty());
        assert!(lines("for a in b; do\nx=$(b $n)\n((n++))\ndone").is_empty());
    }

    /// `tzselect` has a loop header whose `done` stands behind other text. The old stack of
    /// lines took all that follows for a loop.
    #[test]
    fn test_1460_perf002_loops_are_blocks() {
        let one_line = "for a in b; do c; done\nx=$(date)";
        assert!(lines(one_line).is_empty());
        let behind = "while a; do\n b\nc; done\nx=$(date)";
        assert!(lines(behind).is_empty());
        let printed = "echo '\nfor a in b; do\n'\nx=$(date)";
        assert!(lines(printed).is_empty());
        let unclosed = "for a in b\nx=$(date)";
        assert!(lines(unclosed).is_empty());
        assert_eq!(lines("for a in b; do x=$(date); done"), [1]);
        assert_eq!(lines("x=$(for a in b; do c $(date); done)"), [1]);
        // The innermost loop counts: `$a` is the same on each of its passes.
        let nested = "for a in b; do\n for c in d; do\n  x=$(e $a)\n  y=$(e $c)\n done\n z=$(e $a)\ndone";
        assert_eq!(lines(nested), [3]);
        // Two loops one after the other: what the second changes is constant in the first.
        let two = "for a in b; do\n x=$(e $c)\ndone\nfor c in d; do\n x=$(e $c)\n x=$(e $a)\ndone";
        assert_eq!(lines(two), [2, 6]);
        // One report for a line.
        assert_eq!(lines("for a in b; do\nx=$(c)$(d); y=$(e)\ndone"), [2]);
    }

    // A substitution after the loop closes is outside the loop body.
    #[test]
    fn test_PERF002_no_flag_after_loop_done() {
        let plain = "for i in 1 2; do\n    echo $i\ndone\nval=$(date)";
        assert_eq!(check(plain).diagnostics.len(), 0);
        let redirect = "for i in 1 2; do\n    echo $i\ndone > out.txt\nval=$(date)";
        assert_eq!(check(redirect).diagnostics.len(), 0);
        let same_line = "for i in 1 2; do\n    echo $i\ndone; val=$(date)";
        assert_eq!(check(same_line).diagnostics.len(), 0);
        // One character past `done` does not close the loop, so the substitution is flagged.
        let not_exit = "for i in 1 2; do\n    echo $i\ndonex=$(date)";
        assert_eq!(check(not_exit).diagnostics.len(), 1);
    }

    // The `do` on a multi-line loop header is loop control, not a body command.
    #[test]
    fn test_PERF002_skip_do_suffix_on_loop_header_continuation() {
        let semi = "for f in \\\n    $(ls); do\n    echo $f\ndone";
        assert_eq!(check(semi).diagnostics.len(), 0);
        let no_space = "for f in \\\n    $(ls);do\n    echo $f\ndone";
        assert_eq!(check(no_space).diagnostics.len(), 0);
        // A body line with a substitution is still reported.
        let body = "for f in a b; do\n    echo $(ls)\ndone";
        assert_eq!(check(body).diagnostics.len(), 1);
    }
}
