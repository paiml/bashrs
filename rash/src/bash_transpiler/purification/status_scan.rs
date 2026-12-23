//! Whether `$?` still means in sh what it means in the source.
//!
//! Bash sets `$?` after each `$(...)` in a command, and sh keeps the status of the
//! command before. So a `$?` that comes after a `$(...)` in the same test cannot be
//! translated. In `$(a)$(b; echo $?)` it could, as `b` has set it for both, but
//! to see that takes a parser for the commands: here such a test is refused too.

/// The status, and its length.
const STATUS: [&str; 3] = ["$?", "${?", "${#?"];

/// Whether the text of a test reads a `$?` that sh may set differently: any `$?` if
/// `changed`, or one that comes after the first `$(...)` or backquoted command.
pub(super) fn reads_status(text: &str, changed: bool) -> bool {
    let text = &on_one_line(text);
    match end_of_substitution(text) {
        // `\$?` counts as well: backquotes and `eval` take the backslash away.
        Some(end) => {
            let from = if changed { 0 } else { end };
            STATUS.iter().any(|status| text[from..].contains(status))
        }
        None => changed && first_live(text, &STATUS).is_some(),
    }
}

/// The text without its line continuations, as `$` and `?` may be on two lines. In
/// backquotes `\\` before a newline is one too, so every backslash there goes.
fn on_one_line(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match line.strip_suffix("\\\n") {
            Some(start) => joined.push_str(start.trim_end_matches('\\')),
            None => joined.push_str(line),
        }
    }
    joined
}

/// Where the first `$(...)` or backquoted command may have ended: at the next `)` or
/// backquote. That one may be in quotes, or end something inside the command. Then
/// this is too early, which refuses more, and never too late.
fn end_of_substitution(text: &str) -> Option<usize> {
    let start = first_live(text, &["$(", "`"])? + 1;
    Some(start + text[start..].find([')', '`']).unwrap_or(0))
}

/// Where one of these first comes without a backslash. Text from single quotes has a
/// backslash before every `$` and backquote by now.
fn first_live(text: &str, any_of: &[&str]) -> Option<usize> {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        if !escaped && any_of.iter().any(|begin| text[at..].starts_with(begin)) {
            return Some(at);
        }
        escaped = c == '\\' && !escaped;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::reads_status;
    use proptest::prelude::*;

    #[test]
    fn test_1356_status_scan_finds_a_stale_status() {
        for text in [
            r#""$(a)$?""#,
            r#""$(a)" = "$?""#,
            r#""$(a)${#?}""#,
            r#""`a`${?}""#,
            r#""${x:-$(a)}$?""#,
            // brackets in quotes
            r#""`echo '('`$?""#,
            r#""$(echo '(')$?""#,
            r#""$(echo ")")$?""#,
            // a substitution inside a substitution
            r#""$(a; echo "$(b)$?")""#,
            r#""$(echo `b`$?)""#,
            r#""`a; echo \`b\`$?`""#,
            r#""`a; echo $(b)$?`""#,
            // no command between the two, whatever it looks like
            "\"$(b)$(\necho $?)\"",
            "\"$(b)$(# c\necho $?)\"",
            "\"`b``\necho $?`\"",
            r#""$(b)$(echo $((0 || $?)))""#,
            r#""$(b)$(echo ${u:-a&&b} $?)""#,
            r#""$(b)$(echo ${u:-;} $?)""#,
            r#""$(b)" = "$(echo ';' $?)""#,
            r#""$(b)$(if echo $?; then a; fi)""#,
            // the command sees a bare `$`
            r#""$(b)" = "`echo \$?`""#,
            r#""$(b)" = "$(eval "echo \$?")""#,
            // an even number of backslashes
            r#""\\$(b)$?""#,
            // line continuations, in backquotes with two backslashes
            "\"$(b)$\\\n?\"",
            "\"$(b)$\\\n\\\n?\"",
            "\"$(b)${\\\n?}\"",
            "\"$(b)${#\\\n?}\"",
            "\"$\\\n(b)$?\"",
            "\"`b`$\\\n?\"",
            "\"`b; a``echo $\\\\\n?`\"",
            "\"\\\\\n$(b)$?\"",
        ] {
            assert!(reads_status(text, false), "{text}");
            assert!(reads_status(text, true), "{text}");
        }
    }

    #[test]
    fn test_1356_status_scan_lets_a_known_status_pass() {
        for text in [
            "$?",
            r#""${?}""#,
            r#""${#?}""#,
            r#""$((1 + $?))""#,
            r#""$?" = "$(a)""#,
            r#""$(a; echo $?)""#,
            r#""$(a || echo $?)""#,
            "\"$(a\necho $?)\"",
            r#""`grep -q "x" f; echo $?`""#,
            r#""`a; echo \$?`""#,
            "$\\\n?",
            "\"${#\\\n?}\"",
            "\"\\\\\n$?\"",
        ] {
            assert!(!reads_status(text, false), "{text}");
            assert!(reads_status(text, true), "{text}");
        }
    }

    #[test]
    fn test_1356_status_scan_knows_text_from_a_status() {
        for text in [
            "",
            "a?",
            r#""\$?""#,
            r#""\$(a)\$?""#,
            r#""\`a\`\${?}""#,
            r#""\\\$(a)\\\$?""#,
            r#""$(a)" = "?""#,
            "\0$(a)",
            "\"$(a)$\n?\"",
            "\"$(a)\\\n?\"",
        ] {
            assert!(!reads_status(text, false), "{text}");
            assert!(!reads_status(text, true), "{text}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(500))]

        /// Nothing in the substitutions, or between them, hides the `$?`.
        #[test]
        fn prop_1356_status_scan_after_a_substitution(
            inside in "[a();&|#'\"\\\\$`{}\n ]{0,12}",
            between in "[a();&|#'\"\\\\$`{}\n ]{0,12}",
            status in prop::sample::select(vec![
                "$?", "\\$?", "${?}", "${#?}", "$\\\n?", "$\\\\\n?", "${\\\n?}",
            ]),
        ) {
            for text in [
                format!("\"$({inside}){between}{status}\""),
                format!("\"`{inside}`{between}{status}\""),
            ] {
                prop_assert!(reads_status(&text, false), "{}", text);
            }
        }

        /// Without a substitution every `$?` has the status from before the test.
        #[test]
        fn prop_1356_status_scan_without_a_substitution(
            text in "[a(){};&|#'\" ]{0,12}",
            status in prop::sample::select(vec!["$?", "${?}", "${#?}"]),
        ) {
            let text = format!("{text}{status}");
            prop_assert!(!reads_status(&text, false), "{}", text);
            prop_assert!(reads_status(&text, true), "{}", text);
        }
    }
}
