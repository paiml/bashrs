// SC2086: Double quote to prevent globbing and word splitting - THIN SHIM
// All logic extracted to sc2086_logic.rs

use super::sc2086_logic::*;
use crate::linter::constants::Constants;
use crate::linter::shell_words::{self, Expansion, PartKind, Script, ShellWord, WordRole};
use crate::linter::{Diagnostic, Fix, LintResult, Severity, Span};
use std::collections::{HashMap, HashSet};

/// bashrs#679: an unquoted `${NAME<op>WORD}` whose WORD holds an unquoted command
/// substitution (`${x:-$(date)}`) is word-split with the whole expansion. ShellCheck 0.8.0
/// reports SC2086 on that expansion; the inner `$(date)` is not SC2046 (sc2046 skips it).
/// Assignment words and `case` subjects are not split, so they are skipped.
fn default_cmdsub_expansions(line: &str) -> Vec<Expansion> {
    if line.trim_start().starts_with('#') {
        return Vec::new();
    }
    let mut out = Vec::new();
    for cmd in shell_words::simple_commands(line) {
        for (i, word) in cmd.words.iter().enumerate() {
            if is_split_word(&cmd.words, i) {
                out.extend(
                    word.expansions
                        .iter()
                        .filter(|e| {
                            is_unquoted_default_cmdsub(word, e) && !is_case_pattern(line, e)
                        })
                        .cloned(),
                );
            }
        }
    }
    out
}

/// True when `words[i]` is word-split by the shell: not an assignment prefix or reserved word,
/// and not the subject of `case`.
fn is_split_word(words: &[ShellWord], i: usize) -> bool {
    if matches!(words[i].role, WordRole::AssignPrefix | WordRole::Reserved) {
        return false;
    }
    !(i > 0 && is_case_keyword(&words[i - 1]))
}

fn is_case_keyword(word: &ShellWord) -> bool {
    word.role == WordRole::Reserved && word.literal == "case"
}

/// True when `e` is an unquoted `${NAME<op>WORD}` (a parameter default with a word operator)
/// whose WORD holds an unquoted command substitution.
fn is_unquoted_default_cmdsub(word: &ShellWord, e: &Expansion) -> bool {
    e.braced
        && !e.quoted
        && takes_word_operator(e)
        && word
            .substitutions
            .iter()
            .any(|s| !s.quoted && s.col > e.col && s.end_col <= e.end_col)
}

/// True when the text after `${NAME` starts with a word operator: `:-` `-` `:=` `=` `:+` `+`
/// `:?` `?`. `${#a[$(date)]}` and `${a[$(date)]:-x}` do not match.
fn takes_word_operator(e: &Expansion) -> bool {
    const OPS: [&str; 8] = [":-", "-", ":=", "=", ":+", "+", ":?", "?"];
    e.text
        .strip_prefix("${")
        .and_then(|s| s.strip_prefix(e.name.as_str()))
        .is_some_and(|rest| OPS.iter().any(|op| rest.starts_with(op)))
}

/// True when `e` ends a case pattern: `${y:-$(date)})` at the start of a line or right after
/// `in`. ShellCheck 0.8.0 reports SC2254 on such a pattern, not SC2086.
fn is_case_pattern(line: &str, e: &Expansion) -> bool {
    let after = line.get(e.end_col - 1..).unwrap_or("");
    let before = line.get(..e.col - 1).unwrap_or("").trim_end();
    after.starts_with(')') && (before.is_empty() || before.ends_with(" in"))
}

fn is_open_string(w: &ShellWord) -> bool {
    let last = shell_words::parts(w).pop();
    last.is_some_and(|p| {
        let text = w.raw.get(p.from..p.to).unwrap_or("");
        p.kind == PartKind::Double && (text.len() < 2 || !text.ends_with('"'))
    })
}

/// The byte columns of the words that the shell does not split although no quotes hold them:
/// between `[[` and `]]`, the subject of a `case`, and the list of a `for`, which is split on
/// purpose (#1291).
///
/// `&&` in a `[[ … ]]` ends a command for the scanner, so the words up to `]]` can be in several.
fn unsplit_words(script: &Script<'_>) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut open: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for c in script.code() {
        let words = c.words();
        let starts = |keyword: &str| {
            words
                .first()
                .is_some_and(|w| w.role == WordRole::Reserved && w.raw == keyword)
        };
        if starts("for") && words.get(2).is_some_and(|w| w.raw == "in") {
            out.extend(words.iter().skip(3).map(|w| w.col));
        }
        let subjects = words.windows(2).filter(|pair| is_case_keyword(&pair[0]));
        out.extend(subjects.map(|pair| pair[1].col));
        if starts("[[") {
            open.insert(c.parent, Vec::new());
        }
        let Some(test) = open.get_mut(&c.parent) else {
            continue;
        };
        let inside = words.iter().take_while(|w| w.raw != "]]");
        test.extend(inside.map(|w| w.col));
        if words.iter().any(|w| w.raw == "]]") {
            out.extend(open.remove(&c.parent).unwrap_or_default());
        }
    }
    out
}

/// By line, the quoting of the expansions that the view of the whole file knows.
///
/// Counting the quotes on a line fails for quotes in quotes: a substitution starts its own
/// quoting (POSIX 2.6.3), so in `"$(echo "$b/$c")"` both variables are quoted, and in
/// `"$(echo $b/$c)"` neither is (#1457).
fn known_quoting(source: &str) -> HashMap<usize, KnownQuoting> {
    let script = Script::new(source);
    let unsplit = unsplit_words(&script);
    let constants = Constants::new(&script);
    let mut out: HashMap<usize, KnownQuoting> = HashMap::new();
    for c in script.code() {
        // Read alone, `x=1 cmd $y` looks like an assignment, and so does `x=1; cmd $y`.
        let is_known = c.parent.is_some()
            || c.words().first().is_some_and(|w| {
                let (line, _) = script.position(w.col - 1);
                w.role == WordRole::AssignPrefix || should_skip_line(script.line(line))
            });
        // In a string that never closes, nothing is known.
        for w in c.words().iter().filter(|w| !is_open_string(w)) {
            // Only an argument is split. For any other word the scanner decides as before.
            let is_split = w.role == WordRole::Argument && !w.raw.contains('=') && is_known;
            let is_unsplit = unsplit.contains(&w.col);
            for e in &w.expansions {
                let is_whole =
                    e.quoted || is_unsplit || constants.is_whole(&script, &e.name, e.col - 1);
                if is_whole || is_split {
                    let (line, col) = script.position(e.col - 1);
                    out.entry(line).or_default().insert(col, is_whole);
                }
            }
        }
    }
    // The shell does not split a case pattern (POSIX 2.9.4.3). BRS0019 reports it as a glob.
    for e in script.case_patterns().iter().flat_map(|w| &w.expansions) {
        let (line, col) = script.position(e.col - 1);
        out.entry(line).or_default().insert(col, true);
    }
    out
}

/// Compiled once per process, not once per script.
static VAR_PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(get_var_pattern);

/// Check for unquoted variable expansions (SC2086)
pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    // PMAT-654: a variable only ever assigned an integer literal cannot word-split; shellcheck 0.8.0 agrees.
    let mut cstyle_vars = get_cstyle_for_loop_vars(source);
    cstyle_vars.extend(get_integer_literal_vars(source));
    let body = super::sc2086_heredoc::body_command_substitution_bytes(source);
    let known = known_quoting(source);
    let unknown = KnownQuoting::new();
    let mut lines = LogicalLines::default();
    for (line_num, line) in source.lines().enumerate() {
        let subst = body.get(&(line_num + 1));
        let known = known.get(&(line_num + 1)).unwrap_or(&unknown);
        for e in default_cmdsub_expansions(line) {
            if subst.is_some_and(|s| !s.contains(&(e.col - 1))) {
                continue;
            }
            result.add(
                Diagnostic::new(
                    "SC2086",
                    Severity::Warning,
                    format!(
                        "Double quote to prevent globbing and word splitting on {}",
                        e.text
                    ),
                    Span::new(line_num + 1, e.col, line_num + 1, e.end_col),
                )
                .with_fix(Fix::new(format!("\"{}\"", e.text))),
            );
        }
        for uv in lines.unquoted_vars(line, subst.is_some(), &VAR_PATTERN, &cstyle_vars, known) {
            if subst.is_some_and(|s| !s.contains(&(uv.col - 1))) {
                continue;
            }
            let span = Span::new(line_num + 1, uv.col, line_num + 1, uv.end_col);
            let var_text = format_var_text(&uv.var_name, uv.is_braced);
            result.add(
                Diagnostic::new(
                    "SC2086",
                    Severity::Warning,
                    format!(
                        "Double quote to prevent globbing and word splitting on {}",
                        var_text
                    ),
                    span,
                )
                .with_fix(Fix::new(format_quoted_var(&uv.var_name, uv.is_braced))),
            );
        }
    }
    result
}

#[cfg(test)]
#[path = "sc2086_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sc2086_tests_heredoc.rs"]
mod tests_heredoc;

#[cfg(test)]
#[path = "sc2086_command_word_tests.rs"]
mod command_word_tests;

#[cfg(test)]
mod integer_literal_tests_654 {
    use super::check;

    // PMAT-654 / bashrs#654: shellcheck 0.8.0 does not flag $n when n is assigned an integer literal.
    #[test]
    fn echo_of_integer_literal_var_is_not_flagged() {
        let r = check("n=1\necho $n\n");
        assert!(
            r.diagnostics.is_empty(),
            "SC2086 fired on integer-literal var: {:?}",
            r.diagnostics
                .iter()
                .map(|d| d.message.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_bracket_of_integer_literal_var_is_not_flagged() {
        let r = check("n=1\nif [ $n -le 1 ]; then\n  echo ok\nfi\n");
        assert!(
            r.diagnostics.is_empty(),
            "SC2086 fired in [ ] on integer-literal var"
        );
    }

    #[test]
    fn non_literal_var_is_still_flagged() {
        let r = check("n=$(date)\necho $n\n");
        assert!(!r.diagnostics.is_empty());
    }

    // Shellcheck 0.8.0 flags an unquoted positional parameter ($1..$9) with SC2086.
    #[test]
    fn unquoted_positional_param_is_flagged_sc2086() {
        let r = check("#!/bin/bash\necho $1 $2\n");
        let codes: Vec<String> = r.diagnostics.iter().map(|d| d.code.clone()).collect();
        assert_eq!(
            codes.iter().filter(|c| *c == "SC2086").count(),
            2,
            "SC2086 must fire on $1 and $2, got {:?}",
            r.diagnostics
                .iter()
                .map(|d| (d.code.clone(), d.message.clone()))
                .collect::<Vec<_>>()
        );
    }

    // Positional-parameter parity with shellcheck 0.8.0 (measured, `shellcheck -s bash -f gcc`):
    //   echo $10        -> SC2086 at col 6 (one note; SC1037 error)
    //   echo $12 $99    -> SC2086 at col 6 and col 10
    //   echo $1$foo     -> SC2086 at col 6 and col 8
    //   echo "$1" / echo $# -> none
    fn sc2086_cols(src: &str) -> Vec<usize> {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .map(|d| d.span.start_col)
            .collect()
    }

    #[test]
    fn adjacent_positional_then_var_reports_both() {
        // Regression: the `$1` match used to consume the `1` that `$foo` needs as its `pre` char.
        assert_eq!(sc2086_cols("#!/bin/bash\necho $1$foo\n"), vec![6, 8]);
    }

    #[test]
    fn adjacent_var_then_var_reports_both() {
        assert_eq!(sc2086_cols("#!/bin/bash\necho $foo$bar\n"), vec![6, 10]);
    }

    #[test]
    fn multi_digit_positional_matches_shellcheck_at_dollar() {
        // shellcheck 0.8.0 reports SC2086 at the `$` of `$10`, and at each of `$12` and `$99`.
        assert_eq!(sc2086_cols("#!/bin/bash\necho $10\n"), vec![6]);
        assert_eq!(sc2086_cols("#!/bin/bash\necho $12 $99\n"), vec![6, 10]);
    }

    #[test]
    fn quoted_positional_stays_silent() {
        assert!(sc2086_cols("#!/bin/bash\necho \"$1\"\n").is_empty());
        assert!(sc2086_cols("#!/bin/bash\necho '$1'\n").is_empty());
    }

    #[test]
    fn special_params_stay_silent() {
        assert!(sc2086_cols("#!/bin/bash\necho $#\n").is_empty());
    }
}

#[cfg(test)]
mod command_name_tests_671 {
    use super::check;

    // bashrs#671: a variable in command-name position (first word of a simple command) is not
    // word-split into arguments by the shell's command lookup; shellcheck 0.8.0 is silent on it.
    fn sc2086_count(src: &str) -> usize {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .count()
    }

    #[test]
    fn unquoted_command_name_var_is_not_flagged() {
        assert_eq!(sc2086_count("#!/bin/bash\ncmd=ls\n$cmd --flag\n"), 0);
    }

    #[test]
    fn indented_and_chained_command_name_var_is_not_flagged() {
        assert_eq!(
            sc2086_count("#!/bin/bash\nif true; then\n  $cmd --flag\nfi\n"),
            0
        );
        assert_eq!(sc2086_count("#!/bin/bash\ntrue && $cmd --flag\n"), 0);
    }

    #[test]
    fn variable_argument_is_still_flagged() {
        assert_eq!(sc2086_count("#!/bin/bash\necho $cmd\n"), 1);
        assert_eq!(sc2086_count("#!/bin/bash\ndir=$1\nls $dir\n"), 1);
    }
}

#[cfg(test)]
mod default_cmdsub_tests_679 {
    use super::check;

    // bashrs#679: shellcheck 0.8.0 reports SC2086 on the `${x:-$(date)}` expansion.
    #[test]
    fn default_value_cmdsub_expansion_is_sc2086() {
        let r = check("x=\"\"; echo ${x:-$(date)}");
        let n = r.diagnostics.iter().filter(|d| d.code == "SC2086").count();
        assert_eq!(
            n, 1,
            "SC2086 must fire once on ${{x:-$(date)}}, got {:?}",
            r.diagnostics
        );
    }
}

#[cfg(test)]
mod default_cmdsub_oracle_tests_679 {
    use super::check;

    // Every expectation below was measured with local shellcheck 0.8.0 (`-s bash -f gcc`).
    fn sc2086_cols(src: &str) -> Vec<usize> {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .map(|d| d.span.start_col)
            .collect()
    }

    #[test]
    fn quoted_default_cmdsub_is_silent() {
        // shellcheck 0.8.0: no finding on `echo "${x:-$(date)}"`.
        assert!(sc2086_cols("#!/bin/bash\nx=\"\"; echo \"${x:-$(date)}\"\n").is_empty());
    }

    #[test]
    fn array_length_subscript_cmdsub_is_silent() {
        // shellcheck 0.8.0: no finding on `${#a[$(date)]}`, which is not a parameter default.
        assert!(sc2086_cols("#!/bin/bash\na=(1); echo ${#a[$(date)]}\n").is_empty());
    }

    #[test]
    fn case_pattern_default_cmdsub_is_not_sc2086() {
        // shellcheck 0.8.0 reports SC2254 (not SC2086) on a case pattern, on the same line and on its own line.
        assert!(sc2086_cols(
            "#!/bin/bash\nx=\"\"; y=\"\"; case $x in ${y:-$(date)}) echo hi;; esac\n"
        )
        .is_empty());
        assert!(sc2086_cols(
            "#!/bin/bash\nx=\"\"; y=\"\"\ncase $x in\n  ${y:-$(date)}) echo hi;;\nesac\n"
        )
        .is_empty());
    }
}

#[cfg(test)]
mod continuation_tests_1259 {
    use super::check;

    // bashrs#1259: the first word of a line that continues an argument list is an argument, not a
    // command name. shellcheck 0.8.0 reports `$b` at 5:3 for `echo $a \` + `  $b`.
    fn sc2086_at(src: &str) -> Vec<(usize, usize)> {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .map(|d| (d.span.start_line, d.span.start_col))
            .collect()
    }

    #[test]
    fn test_1259_continuation_first_word_is_flagged() {
        let src = "#!/bin/sh\na=$1\nb=$2\necho $a \\\n  $b\n";
        assert_eq!(sc2086_at(src), vec![(4, 6), (5, 3)]);
        let src = "#!/bin/sh\na=$1\nb=$2\necho $a \\\n  $b $a\n";
        assert_eq!(sc2086_at(src), vec![(4, 6), (5, 3), (5, 6)]);
        let src = "#!/bin/sh\nb=$2\ncp \\\n  ${b} \\\n  $b\n";
        assert_eq!(sc2086_at(src), vec![(4, 3), (5, 3)]);
    }

    #[test]
    fn test_1259_continuation_after_separator_stays_command_name() {
        for sep in ["|", "&&", "||", ";", "&", "("] {
            let src = format!("#!/bin/sh\nb=$2\ntrue {sep} \\\n  $b x\n");
            assert_eq!(sc2086_at(&src), vec![], "separator {sep}");
        }
    }

    #[test]
    fn test_1259_blank_continuation_inherits_position() {
        let src = "#!/bin/sh\nb=$2\necho x \\\n  \\\n  $b\n";
        assert_eq!(sc2086_at(src), vec![(5, 3)]);
        let src = "#!/bin/sh\nb=$2\ntrue | \\\n  \\\n  $b x\n";
        assert_eq!(sc2086_at(src), vec![]);
    }

    #[test]
    fn test_1259_comment_or_escaped_backslash_does_not_continue() {
        let src = "#!/bin/sh\nb=$2\n# note \\\n$b x\n";
        assert_eq!(sc2086_at(src), vec![]);
        let src = "#!/bin/sh\nb=$2\necho x\\\\\n$b x\n";
        assert_eq!(sc2086_at(src), vec![]);
        let src = "#!/bin/sh\nb=$2\necho x\n$b x\n";
        assert_eq!(sc2086_at(src), vec![]);
    }

    #[test]
    fn test_1259_joined_and_split_forms_agree() {
        let joined = check("#!/bin/sh\na=$1\nb=$2\necho $a $b\n");
        let split = check("#!/bin/sh\na=$1\nb=$2\necho $a \\\n  $b\n");
        let names = |r: &crate::linter::LintResult| -> Vec<String> {
            r.diagnostics
                .iter()
                .filter(|d| d.code == "SC2086")
                .map(|d| d.message.clone())
                .collect()
        };
        assert_eq!(names(&joined), names(&split));
        assert_eq!(names(&split).len(), 2);
    }
}

#[cfg(test)]
mod continuation_context_tests_1259 {
    use super::check;

    // The joined logical line decides the context. Each case was compared with shellcheck 0.8.0.
    fn sc2086_at(src: &str) -> Vec<(usize, usize)> {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .map(|d| (d.span.start_line, d.span.start_col))
            .collect()
    }

    const HEAD: &str = "#!/bin/bash\na=$1\nb=$2\n";

    #[test]
    fn test_1259_continuation_inside_quotes_arithmetic_or_assignment_stays_silent() {
        for body in [
            "echo $(( 1 + \\\n  $b ))\n",
            "x=foo\\\n$b\necho \"$x\"\n",
            "echo \"one \\\n$b two\"\n",
            "echo 'one \\\n$b two'\n",
            "cat <<EOF\nline \\\n$b\nEOF\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![], "{body}");
        }
    }

    #[test]
    fn test_1259_continuation_argument_forms_still_fire() {
        for body in [
            "echo x \\\n  ${b}\n",
            "echo hi > \\\n  $b\n",
            "[ -n \"$a\" ] && [ x = \\\n  $b ]\n",
            "x=$(echo \\\n  $b)\necho \"$x\"\n",
            "env \\\n  $b=1 true\n",
            "f() { local y=1 \\\n  $b; }\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![(5, 3)], "{body}");
        }
    }
}

#[cfg(test)]
mod continuation_lexer_tests_1259 {
    use super::check;

    // Review round 1 of PR #1285: a line is a continuation only where the shell says so.
    fn sc2086_at(src: &str) -> Vec<(usize, usize)> {
        check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SC2086")
            .map(|d| (d.span.start_line, d.span.start_col))
            .collect()
    }

    const HEAD: &str = "#!/bin/bash\na=$1\nb=$2\n";

    #[test]
    fn test_1259_backslash_inside_a_multi_line_string_is_not_a_command_continuation() {
        for body in [
            // A double-quoted string opened on an earlier line.
            "msg=\"hello\nworld \\\n$b is here\"\necho \"$msg\"\n",
            // A single-quoted string opened on an earlier line.
            "echo 'hello\nworld \\\n$b x'\n",
            // An escaped quote inside $'...' does not close it.
            "echo $'a\\'b \\\n$b x'\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![], "{body}");
        }
    }

    #[test]
    fn test_1259_backslash_at_the_end_of_a_comment_does_not_continue() {
        for body in [
            // A trailing comment: the next line is a new command and `$b` is its name.
            "echo x # note \\\n$b x\n",
            // A comment line inside a continuation ends the logical line.
            "echo x \\\n# note \\\n$b x\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![], "{body}");
        }
        // `#` inside a word is not a comment, so this line still continues.
        let src = format!("{HEAD}echo x#y \\\n  $b\n");
        assert_eq!(sc2086_at(&src), vec![(5, 3)]);
    }

    #[test]
    fn test_1259_a_string_closed_before_the_backslash_still_continues() {
        for body in [
            "echo \"one\" \\\n  $b\n",
            "echo 'one' \\\n  $b\n",
            "echo $'o\\'ne' \\\n  $b\n",
            "echo \"a # b\" \\\n  $b\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![(5, 3)], "{body}");
        }
    }

    #[test]
    fn test_1259_a_very_long_continuation_stays_bounded_and_silent_past_the_limit() {
        // Past the joined-text limit the first word of a continuation line is not judged
        // (a stated limit); every line before the limit is judged as usual.
        let mut src = format!("{HEAD}echo x \\\n  $b \\\n");
        for _ in 0..3_000 {
            src.push_str("  word \\\n");
        }
        src.push_str("  $b\n");
        assert_eq!(sc2086_at(&src), vec![(5, 3)]);
    }

    // Review round 2 of PR #1285: after a reserved word or a list operator the first word of a
    // continuation line is a command name; shellcheck 0.8.0 is silent on each of these.
    #[test]
    fn test_1259_command_position_after_a_continuation_stays_silent() {
        for body in [
            "if true; then \\\n  $b x\nfi\n",
            "while true; do \\\n  $b x\ndone\n",
            "if false; then :; else \\\n  $b x\nfi\n",
            "{ \\\n  $b x; }\n",
            "! \\\n  $b x\n",
            "true && \\\n  $b x\n",
            "true | \\\n  $b x\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![], "{body}");
        }
    }

    #[test]
    fn test_1259_continuation_inside_a_command_substitution_stays_silent() {
        for body in [
            // `$b` is inside the inner double-quoted string.
            "echo \"$(echo \"a \\\n  $b c\")\"\n",
            "echo `echo \"a \\\n  $b c\"`\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{body}")), vec![], "{body}");
        }
    }

    #[test]
    fn test_1259_hash_after_a_word_is_not_a_comment_when_the_chain_began_in_a_string() {
        // Line 5 ends a string, so the chain is not judged and its text is not kept. Line 6
        // starts with `#` glued to `x`: a word, whose `"` opens a string holding lines 7 and 8.
        let src = format!("{HEAD}echo \"a\nb\" x\\\n#\"y \\\n$c \\\n  $d\n");
        assert_eq!(sc2086_at(&src), vec![]);
    }

    #[test]
    fn test_1259_argument_after_a_plain_word_still_fires_beside_the_silent_forms() {
        assert_eq!(
            sc2086_at(&format!("{HEAD}if true; then echo \\\n  $b x\nfi\n")),
            vec![(5, 3)]
        );
        assert_eq!(
            sc2086_at(&format!("{HEAD}cmd -a \"$a\" \\\n  $b\n")),
            vec![(5, 3)]
        );
    }

    #[test]
    fn test_1259_reserved_word_glued_to_a_separator_is_still_command_position() {
        // `;then`, `;do`, `&&then`-style gluing and `coproc`: the first word of the next line
        // is a command name. shellcheck 0.8.0 is silent on each.
        for opener in [
            "if true;then \\\n  $b x\nfi\n",
            "while true;do \\\n  $b x\n  break\ndone\n",
            "if false;then :;else \\\n  $b x\nfi\n",
            "true&&if true;then \\\n  $b x\nfi\n",
            "coproc \\\n  $b x\n",
            "true|while read -r l;do\t\\\n  $b x\ndone\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{opener}")), vec![], "{opener}");
        }
        // Beside them: a word after the glued keyword makes the next line an argument.
        assert_eq!(
            sc2086_at(&format!("{HEAD}if true;then echo \\\n  $b x\nfi\n")),
            vec![(5, 3)]
        );
    }

    #[test]
    fn test_1259_open_double_bracket_or_arithmetic_is_not_judged() {
        // Inside `[[ ]]` and `(( ))` there is no word splitting. shellcheck 0.8.0 is silent on
        // each of these; the closing `]]` or `))` is on a later line, so only the joined text
        // before the word can tell.
        for open in [
            "[[ -n x \\\n  $b \\\n  ]]\n",
            "(( 1 + \\\n  $b \\\n  ))\n",
            "if [[ -n x && \\\n  $b == y ]]; then :; fi\n",
            "true && (( 1 + \\\n  $b ))\n",
            "[[ a ]] && [[ -n x \\\n  $b ]]\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{open}")), vec![], "{open}");
        }
        // Beside them: once the bracket is closed the next word is an argument again, and a
        // single `[` splits words as any command does.
        assert_eq!(
            sc2086_at(&format!("{HEAD}[[ -n x ]] && echo \\\n  $b x\n")),
            vec![(5, 3)]
        );
        assert_eq!(
            sc2086_at(&format!("{HEAD}(( 1 )) && echo \\\n  $b x\n")),
            vec![(5, 3)]
        );
        assert_eq!(sc2086_at(&format!("{HEAD}[ -n \\\n  $b ]\n")), vec![(5, 3)]);
    }

    #[test]
    fn test_1259_closer_in_a_string_and_open_substitution_are_not_judged() {
        // A `]]` or `))` inside quotes closes nothing, and nothing is judged while a `$( )`
        // or backticks opened on an earlier line is still open (its quoting is tracked per
        // level only to find where it closes). shellcheck 0.8.0 is silent on each of these.
        for silent in [
            "[[ \"]]\" == \\\n  $b ]]\n",
            "[[ ']]' == \\\n  $b ]]\n",
            "(( \"))\" + \\\n  $b ))\n",
            "echo \"$(echo \"one\ntwo \\\n$b x\")\"\n",
            "echo \"`echo \"one\ntwo \\\n$b x\"`\"\n",
            "x=$(echo \"one\ntwo \\\n$b x\")\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{silent}")), vec![], "{silent}");
        }
        // Beside them: once the substitution is closed on its own line, the next logical
        // line is judged again.
        assert_eq!(
            sc2086_at(&format!("{HEAD}x=$(echo one\necho two)\necho \\\n  $b x\n")),
            vec![(7, 3)]
        );
        assert_eq!(
            sc2086_at(&format!("{HEAD}x=\"$(echo \"one\")\"\necho \\\n  $b x\n")),
            vec![(6, 3)]
        );
    }

    #[test]
    fn test_1259_word_after_prefix_assignments_or_exec_is_not_judged() {
        // After `NAME=value` words alone the next word is the command name, and `exec` takes a
        // command name. shellcheck 0.8.0 is silent on each of these.
        for silent in [
            "x=1 \\\n  $b\n",
            "x=1 y=2 \\\n  $b\n",
            "if true; then x=1 \\\n  $b\nfi\n",
            "true && x=1 y=\"a b\" \\\n  $b\n",
            // `$b; do` on one line is flagged on main as well (single-line path), so the
            // word stands alone on its line here.
            "while x=1 \\\n  $b\ndo :; done\n",
            "exec \\\n  $b\n",
        ] {
            assert_eq!(sc2086_at(&format!("{HEAD}{silent}")), vec![], "{silent}");
        }
        // Beside them: an assignment-looking word after a command is an argument, and so is
        // the word after it; `exec CMD` takes arguments like any command.
        assert_eq!(
            sc2086_at(&format!("{HEAD}if true; then echo x=1 \\\n  $b\nfi\n")),
            vec![(5, 3)]
        );
        assert_eq!(
            sc2086_at(&format!("{HEAD}exec ls \\\n  $b\n")),
            vec![(5, 3)]
        );
    }

    #[test]
    fn test_1259_comment_inside_a_substitution_does_not_leave_it_open() {
        // A `#` after a blank starts a comment inside `$( )` too, so a `(` or a `'` in that
        // comment opens nothing and the lines after the closing `)` are judged again.
        assert_eq!(
            sc2086_at(&format!("{HEAD}x=$(echo a # (\n)\necho \\\n  $b\n")),
            vec![(7, 3)]
        );
        assert_eq!(
            sc2086_at(&format!("{HEAD}x=$(echo a # don't\n)\necho \\\n  $b\n")),
            vec![(7, 3)]
        );
    }

    #[test]
    fn test_1259_word_after_append_or_subscript_assignment_is_not_judged() {
        // `x+=1` and `arr[0]=1` are prefix assignments like `x=1`: the word after them is the
        // command name.
        for prefix in ["x+=1", "arr[0]=1", "arr[i]+=1", "x=1 y+=2"] {
            let script = format!("{HEAD}true && {prefix} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![], "{prefix}");
        }
        // Must still fire: the same words after a command are arguments, and so is `$b`.
        assert_eq!(
            sc2086_at(&format!("{HEAD}echo x+=1 \\\n  $b\n")),
            vec![(5, 3)]
        );
        // Not assignments: no name before the `=`, or a subscript that is not closed.
        for word in ["+=1", "a[0=1", "1x+=2"] {
            let script = format!("{HEAD}echo a {word} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{word}");
        }
    }

    #[test]
    fn test_1259_word_after_command_builtin_time_p_or_redirection_is_not_judged() {
        // Each of these leaves the next word in command position.
        for before in [
            "command",
            "builtin",
            "time -p",
            ">out.txt",
            "2>err.txt",
            "x=1 >out.txt",
            "> out.txt",
            "2>> err.txt x=1",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![], "{before}");
        }
        // Must still fire: an option or a redirection after a command leaves `$b` an argument.
        for before in [
            "command -v",
            "echo -p",
            "echo >out.txt",
            "echo a 2>err.txt",
            "echo > out.txt",
            "echo a 2>&1",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{before}");
        }
    }

    #[test]
    fn test_1259_hash_inside_parameter_expansion_is_not_a_comment() {
        // The `#` in `${y:- #}` follows a blank but starts no comment, so the `)` after it
        // closes the substitution and the next lines are judged.
        assert_eq!(
            sc2086_at(&format!(
                "{HEAD}x=$(echo \"${{y:- #}}\" ${{y:- #}})\necho x \\\n  $b\n"
            )),
            vec![(6, 3)]
        );
        // A real comment inside `$( )` hides its `)`. The substitution goes on, and ShellCheck
        // 0.9.0 reports the word too (#1291).
        assert_eq!(
            sc2086_at(&format!("{HEAD}x=$(echo a # )\necho x \\\n  $b\n)\n")),
            vec![(6, 3)]
        );
    }

    #[test]
    fn test_1259_redirection_with_amp_or_pipe_does_not_end_the_command() {
        // `&>f`, `>|f` and `<<< x` are redirections: the `&` and `|` in them end no command,
        // so `$b` on the next line is still an argument of `echo` / `cat`.
        for before in [
            "echo &>out.txt",
            "echo &>>out.txt",
            "echo &> out.txt",
            "echo >|out.txt",
            "echo a >&2",
            "cat <<< x",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{before}");
        }
        // Must stay unjudged: with no command before them the next word is the command name,
        // and a real `&`, `|` or `|&` ends the command.
        for before in [
            "&>out.txt",
            "&> out.txt",
            ">|out.txt",
            "echo a &",
            "echo a |",
            "echo a |&",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![], "{before}");
        }
    }

    #[test]
    fn test_1259_time_p_is_reserved_only_in_command_position() {
        // `time` after a command name is that command's argument, so `-p` and `$b` are too.
        for before in ["foo time -p", "nice time -p", "echo a; foo time -p"] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{before}");
        }
        // Must stay unjudged: `time -p` where `time` is the reserved word.
        for before in [
            "time -p",
            "x=1 time -p",
            "echo a; time -p",
            "! time -p",
            "true && time -p",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![], "{before}");
        }
    }

    #[test]
    fn test_1259_time_after_command_or_exec_is_a_command_name() {
        // shellcheck 0.8.0 reports `$b` after both; after `builtin time -p` it does not.
        for before in ["command time -p", "exec time -p"] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{before}");
        }
        let script = format!("{HEAD}builtin time -p \\\n  $b\n");
        assert_eq!(sc2086_at(&script), vec![], "builtin");
    }

    #[test]
    fn test_1259_multibyte_character_does_not_panic_and_is_judged() {
        // U+00A0, U+2003 and U+3000 are more than one byte long; to the shell they
        // are word characters, so the continuation word here is still an argument.
        for before in [
            "echo\u{a0}a",
            "echo a\u{3000}>f",
            "\u{3000}echo a",
            "echo \u{2003}",
        ] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![(5, 3)], "{before:?}");
        }
    }

    #[test]
    fn test_1259_only_space_and_tab_separate_words() {
        // bash and dash split words on space and tab only: U+00A0 and U+3000 are
        // word characters, so `x=1<U+00A0>echo` is one assignment word and the
        // continuation word is the command name.
        for before in ["true && x=1\u{a0}echo", "true && x=1\u{3000}echo"] {
            let script = format!("{HEAD}{before} \\\n  $b\n");
            assert_eq!(sc2086_at(&script), vec![], "{before:?}");
        }
        // A tab does separate words.
        let script = format!("{HEAD}echo\ta \\\n  $b\n");
        assert_eq!(sc2086_at(&script), vec![(5, 3)]);
    }
}

#[cfg(test)]
mod nested_quoting_tests_1457 {
    use super::check;

    /// Line and column of every finding.
    fn found(source: &str) -> Vec<(usize, usize)> {
        let spans = check(source).diagnostics.into_iter().map(|d| d.span);
        spans.map(|s| (s.start_line, s.start_col)).collect()
    }

    #[test]
    fn a_substitution_starts_its_own_quoting() {
        assert_eq!(found("ls\na \"$(b \"$c/$d\")\""), []);
        assert_eq!(found("ls\na \"$(b $c/$d)\""), [(2, 8), (2, 11)]);
        assert_eq!(found("a \"$(b $c\"\")\""), [(1, 8)]);
        assert_eq!(found("a \"$(b \\\n  $c)\""), [(2, 3)]);
    }

    /// Only an argument is split: not a value, a word of `[[ … ]]` or a case word.
    #[test]
    fn words_that_are_not_split() {
        assert_eq!(found("a \"$(b=$c; local d=$e; [[ $f = g ]])\""), []);
        assert_eq!(found("a \"$(case $b in c) d ;; esac)\""), []);
        assert_eq!(found("local a=$b\nexport c=$d"), []);
    }

    /// A case pattern is not split, wherever it stands on the line. Its body is.
    #[test]
    fn case_patterns() {
        assert_eq!(found("case a in\n  b|$c) d $e ;;\nesac"), [(2, 11)]);
        assert_eq!(found("case a in\n$b|c) d ;;\n$c) d ;;\nesac"), []);
    }
}
