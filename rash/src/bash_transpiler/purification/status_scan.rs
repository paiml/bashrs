//! Whether `$?` still means in sh what it means in the source.
//!
//! Bash sets `$?` after each `$(...)` in a command, and sh keeps the status of the
//! command before. So a `$?` that comes after a `$(...)` in the same command cannot
//! be translated, unless a command of its own ran between the two.

/// Whether the shell text reads a `$?` that sh would set differently: from the start
/// if `changed`, and after the first `$(...)` or backquoted command.
pub(super) fn reads_status(text: &str, changed: bool) -> bool {
    let mut scan = StatusScan::new(changed);
    let mut any = false;
    for (at, c) in text.char_indices() {
        let here = &text[at..];
        any |= begins_status(here);
        if scan.reads_stale(c, here) {
            return true;
        }
    }
    // With something left open the text was not read right, so nothing is sure.
    any && scan.levels.len() > 1
}

fn begins_status(here: &str) -> bool {
    here.starts_with("$?") || here.starts_with("${?")
}

#[derive(Clone, Copy, PartialEq)]
enum Inside {
    /// Quotes, or the text as a whole: `(` and `;` are plain characters
    Text,
    /// `(...)` in a substitution
    Parens,
    /// `$(...)` or a backquoted command
    Substitution,
}

/// Something that is open at this point of the text.
#[derive(Clone, Copy)]
struct Level {
    /// The character that ends it; nothing ends the text as a whole
    end: Option<char>,
    inside: Inside,
    /// `$?` would not be here what it is in the source
    stale: bool,
}

struct StatusScan {
    /// What is open, the text as a whole first
    levels: Vec<Level>,
    /// The character before this one, unless a backslash escapes that one
    last: Option<char>,
    /// This character comes after a backslash
    escaped: bool,
    /// Backquotes inside backquotes: no telling which command ran last
    lost: bool,
}

impl StatusScan {
    fn new(stale: bool) -> Self {
        let text = Level {
            end: None,
            inside: Inside::Text,
            stale,
        };
        Self {
            levels: vec![text],
            last: None,
            escaped: false,
            lost: false,
        }
    }

    fn level(&self) -> Level {
        self.levels[self.levels.len() - 1]
    }

    /// The level of the backquotes around this point, if there are any.
    fn backquotes(&self) -> Option<usize> {
        self.levels.iter().rposition(|level| level.end == Some('`'))
    }

    /// Reads one more character, and says whether it begins a `$?` that is stale.
    fn reads_stale(&mut self, c: char, here: &str) -> bool {
        let stale = (self.lost || self.level().stale) && begins_status(here);
        if std::mem::take(&mut self.escaped) {
            self.last = None;
            return self.after_backslash(c, here) && stale;
        }
        self.escaped = c == '\\' && self.is_escape(here);
        self.step(c, here);
        self.last = Some(c);
        stale
    }

    /// Whether the backslash at `here` escapes the next character. In single quotes
    /// it does so only for the backquotes around them.
    fn is_escape(&self, here: &str) -> bool {
        self.level().end != Some('\'')
            || self.backquotes().is_some() && here[1..].starts_with(['$', '`', '\\'])
    }

    /// A character after a backslash. Backquotes take away the backslash, so the
    /// command inside them may see the character bare. Whether it sees a bare `$`.
    fn after_backslash(&mut self, c: char, here: &str) -> bool {
        let Some(at) = self.backquotes() else {
            return false;
        };
        match c {
            '"' if self.levels[at - 1].end == Some('"') => self.step(c, here),
            '`' => self.lost = true,
            '\\' if self.level().end != Some('\'') => self.lost = true,
            _ => {}
        }
        c == '$'
    }

    fn step(&mut self, c: char, here: &str) {
        let Level { end, inside, stale } = self.level();
        if end == Some(c) {
            self.close();
        } else if let (Some(at), '`') = (self.backquotes(), c) {
            // It ends the command, whatever is open in it.
            self.levels.truncate(at + 1);
            self.close();
        } else if let Some((end, inside)) = self.opening(c, here) {
            let end = Some(end);
            self.levels.push(Level { end, inside, stale });
        } else if inside != Inside::Text && self.ends_command(c) {
            self.set_stale(false);
        }
    }

    fn opening(&self, c: char, here: &str) -> Option<(char, Inside)> {
        let Level { end, inside, .. } = self.level();
        let is_substitution = self.last == Some('$') && !here.starts_with("((");
        match c {
            _ if end == Some('\'') => None,
            '\'' if end == Some('"') => None,
            '\'' | '"' => Some((c, Inside::Text)),
            '`' => Some((c, Inside::Substitution)),
            '(' if is_substitution => Some((')', Inside::Substitution)),
            '(' if inside != Inside::Text => Some((')', Inside::Parens)),
            _ => None,
        }
    }

    fn ends_command(&self, c: char) -> bool {
        matches!(c, ';' | '\n') || matches!(c, '&' | '|') && self.last == Some(c)
    }

    fn close(&mut self) {
        if let Some(level) = self.levels.pop() {
            self.set_stale(level.stale || level.inside == Inside::Substitution);
        }
    }

    fn set_stale(&mut self, stale: bool) {
        if let Some(level) = self.levels.last_mut() {
            level.stale = stale;
        }
    }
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
            r#""`a`${?}""#,
            // brackets and separators in quotes are text
            r#""`echo '('`$?""#,
            r#""`echo \"(\"`$?""#,
            r#""`echo '(0'`" = "($?""#,
            r#""$(echo '(')$?""#,
            r#""$(echo ")")$?""#,
            r#""$(b)" = "$(echo ';' $?)""#,
            r#""$(b)" = "$(echo "&&" $?)""#,
            r#""$(b)" = "`echo \"||\" $?`""#,
            r#""$(b)" = "$(echo \; $?)""#,
            // a substitution inside a substitution
            r#""$(a; echo "$(b)$?")""#,
            r#""$(a; echo "$(b)"$?)""#,
            r#""`a; echo \`b\`$?`""#,
            r#""`a; echo $(b)$?`""#,
            // `eval` reads what is in single quotes
            r#""$(a)" = "$(eval 'echo $?')""#,
            // backquotes give the command a bare `$`
            r#""$(b)" = "`echo \$?`""#,
            // a backquote ends the command in quotes too
            r#""`echo '`$?""#,
            // not read to the end: a comment, `case`
            "\"$(a; # it's\n)$?\"",
            r#""$(case x in x) a;; esac)$?""#,
            r#""`printf a\\\"; b`$?""#,
        ] {
            assert!(reads_status(text, false), "{text}");
        }
        for text in ["$?", "\"$?\"", "\"${?}\"", "\"$((1 + $?))\""] {
            assert!(reads_status(text, true), "{text}");
            assert!(!reads_status(text, false), "{text}");
        }
    }

    #[test]
    fn test_1356_status_scan_lets_a_known_status_pass() {
        for text in [
            r#""$?" = "$(a)""#,
            r#""$(a)" = "\$?""#,
            r#""$(a; echo $?)""#,
            r#""$(a || echo $?)""#,
            "\"$(a\necho $?)\"",
            r#""$(grep -q "x;y" f; echo $?)""#,
            r#""$(grep -q 'x)' f; echo $?)""#,
            r#""$(grep -q '\' f; echo $?)""#,
            r#""`grep -q "x" f; echo $?`""#,
            r#""`grep -q \"x\" f; echo $?`""#,
            r#""`printf 'a\\n' | b; echo $?`""#,
            r#""$(a; (b; echo "$?"); echo $((1 + $?)))""#,
            r#""$(b)" = "$(a; echo $?)""#,
            "\0$(a)",
        ] {
            assert!(!reads_status(text, false), "{text}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(500))]

        /// Whatever is in the substitution, `$?` right after it is stale.
        #[test]
        fn prop_1356_status_scan_after_a_substitution(inside in "[a();&|'\"\\\\$ ]{0,12}") {
            for text in [format!("\"$({inside})$?\""), format!("\"`{inside}`$?\"")] {
                // A `\` before the end, or a quote around it: the end is text.
                let read_on = inside.ends_with('\\') || inside.contains(['\'', '"', '(', ')']);
                prop_assert!(read_on || reads_status(&text, false), "{}", text);
            }
        }
    }
}
