//! CONFIG-003: Consolidate Duplicate Aliases
//!
//! Detects and consolidates duplicate alias definitions.
//! When the same alias is defined multiple times, the last definition wins
//! (matching shell behavior).
//!
//! Transforms:
//! - `alias ls='ls --color=auto'` followed by `alias ls='ls -G'` → keep only last one
//! - Multiple definitions → single definition (last one wins)

use super::{ConfigIssue, Severity};
use regex::Regex;
use std::collections::HashMap;

/// Represents an alias definition found in the source
#[derive(Debug, Clone, PartialEq)]
pub struct AliasDefinition {
    pub line: usize,
    pub column: usize,
    pub name: String,
    pub value: String,
    pub context: String,
}

/// Analyze source for alias definitions
pub fn analyze_aliases(source: &str) -> Vec<AliasDefinition> {
    let mut aliases = Vec::new();
    let alias_pattern = create_alias_pattern();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        // Skip comments
        if line.trim().starts_with('#') {
            continue;
        }

        // Find alias definitions
        for cap in alias_pattern.captures_iter(line) {
            let full_match = cap.get(0).unwrap();
            let name = cap.get(1).unwrap().as_str();
            // Group 2 is the opening quote, group 3 is the value
            let value = cap.get(3).unwrap().as_str();

            aliases.push(AliasDefinition {
                line: line_num,
                column: full_match.start(),
                name: name.to_string(),
                value: value.to_string(),
                context: line.to_string(),
            });
        }
    }

    aliases
}

/// Create regex pattern for alias definitions
fn create_alias_pattern() -> Regex {
    // Matches: alias name='value' or alias name="value"
    // Note: Rust regex doesn't support backreferences, so we match the value liberally
    Regex::new(r#"alias\s+([A-Za-z_][A-Za-z0-9_]*)=(['"])([^'"]+)['"]"#).unwrap()
}

/// Detect duplicate alias definitions
pub fn detect_duplicate_aliases(aliases: &[AliasDefinition]) -> Vec<ConfigIssue> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut issues = Vec::new();

    for alias in aliases {
        if let Some(&first_line) = seen.get(alias.name.as_str()) {
            // Duplicate found!
            issues.push(ConfigIssue {
                rule_id: "CONFIG-003".to_string(),
                severity: Severity::Warning,
                message: format!(
                    "Duplicate alias definition: '{}' (first defined at line {})",
                    alias.name, first_line
                ),
                line: alias.line,
                column: alias.column,
                suggestion: Some(
                    "Remove earlier definition or rename alias. Last definition wins in shell."
                        .to_string(),
                ),
            });
        } else {
            seen.insert(&alias.name, alias.line);
        }
    }

    issues
}

/// Consolidate duplicate aliases, keeping only the last definition
pub fn consolidate_aliases(source: &str) -> String {
    if analyze_aliases(source).is_empty() {
        return source.to_string();
    }

    // Every name each line defines, not only the first one after `alias` (#775).
    let parts_per_line: Vec<(Vec<String>, bool)> = source.lines().map(alias_line_parts).collect();

    // Last line that defines each name
    let mut last_definition: HashMap<&str, usize> = HashMap::new();
    for (idx, (names, _)) in parts_per_line.iter().enumerate() {
        for name in names {
            last_definition.insert(name.as_str(), idx + 1);
        }
    }

    // A line is a duplicate only when it holds nothing but alias definitions and every name
    // it defines is redefined on a later line. A line that also runs a command is kept whole.
    // An indented alias may sit in an if, case or function branch: never skip it (#774).
    let mut result = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let line_num = idx + 1;
        let (names, only_definitions) = &parts_per_line[idx];
        let indented = line.starts_with(char::is_whitespace);
        let all_redefined = !names.is_empty()
            && names.iter().all(|name| {
                last_definition
                    .get(name.as_str())
                    .is_some_and(|&l| l > line_num)
            });

        if all_redefined && *only_definitions && !indented {
            continue;
        }

        result.push(line.to_string());
    }

    result.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // RED PHASE: Write failing tests first

    #[test]
    fn test_config_003_detect_simple_duplicate() {
        // ARRANGE
        let source = r#"alias ls='ls --color=auto'
alias ls='ls -G'"#;

        // ACT
        let aliases = analyze_aliases(source);

        // ASSERT
        assert_eq!(aliases.len(), 2);
        assert_eq!(aliases[0].name, "ls");
        assert_eq!(aliases[0].value, "ls --color=auto");
        assert_eq!(aliases[1].name, "ls");
        assert_eq!(aliases[1].value, "ls -G");
    }

    #[test]
    fn test_config_003_detect_multiple_duplicates() {
        // ARRANGE
        let source = r#"alias ll='ls -la'
alias ls='ls --color=auto'
alias ll='ls -alh'
alias grep='grep --color=auto'
alias ll='ls -lAh'"#;

        // ACT
        let aliases = analyze_aliases(source);

        // ASSERT
        assert_eq!(aliases.len(), 5);
        // ll defined 3 times
        let ll_count = aliases.iter().filter(|a| a.name == "ll").count();
        assert_eq!(ll_count, 3);
    }

    #[test]
    fn test_config_003_ignore_comments() {
        // ARRANGE
        let source = r#"alias ls='ls --color=auto'
# alias ls='ls -G'
alias grep='grep --color=auto'"#;

        // ACT
        let aliases = analyze_aliases(source);

        // ASSERT
        assert_eq!(aliases.len(), 2);
        assert_eq!(aliases[0].name, "ls");
        assert_eq!(aliases[1].name, "grep");
    }

    #[test]
    fn test_config_003_generate_issues() {
        // ARRANGE
        let source = r#"alias ls='ls --color=auto'
alias ls='ls -G'"#;

        let aliases = analyze_aliases(source);

        // ACT
        let issues = detect_duplicate_aliases(&aliases);

        // ASSERT
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule_id, "CONFIG-003");
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].line, 2);
        assert!(issues[0].message.contains("Duplicate alias"));
        assert!(issues[0].message.contains("first defined at line 1"));
    }

    #[test]
    fn test_config_003_consolidate_simple() {
        // ARRANGE
        let source = r#"alias ls='ls --color=auto'
alias ls='ls -G'"#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, "alias ls='ls -G'");
    }

    #[test]
    fn test_config_003_consolidate_multiple() {
        // ARRANGE
        let source = r#"alias ll='ls -la'
alias ls='ls --color=auto'
alias ll='ls -alh'
alias grep='grep --color=auto'
alias ll='ls -lAh'"#;

        let expected = r#"alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias ll='ls -lAh'"#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, expected);
    }

    #[test]
    fn test_config_003_preserve_non_duplicates() {
        // ARRANGE
        let source = r#"alias ll='ls -la'
alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias vi='vim'"#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, source);
    }

    #[test]
    fn test_config_003_preserve_comments() {
        // ARRANGE
        let source = r#"# My aliases
alias ls='ls --color=auto'
alias ls='ls -G'
# End"#;

        let expected = r#"# My aliases
alias ls='ls -G'
# End"#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, expected);
    }

    #[test]
    fn test_config_003_idempotent() {
        // ARRANGE
        let source = r#"alias ls='ls --color=auto'
alias ls='ls -G'"#;

        // ACT
        let consolidated_once = consolidate_aliases(source);
        let consolidated_twice = consolidate_aliases(&consolidated_once);

        // ASSERT
        assert_eq!(
            consolidated_once, consolidated_twice,
            "Consolidation should be idempotent"
        );
    }

    #[test]
    fn test_config_003_empty_input() {
        // ARRANGE
        let source = "";

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, "");
    }

    #[test]
    fn test_config_003_no_aliases() {
        // ARRANGE
        let source = r#"export PATH="/usr/local/bin:$PATH"
echo "Hello world""#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, source);
    }

    #[test]
    fn test_config_003_double_quotes() {
        // ARRANGE
        let source = r#"alias ls="ls --color=auto"
alias ls="ls -G""#;

        // ACT
        let aliases = analyze_aliases(source);

        // ASSERT
        assert_eq!(aliases.len(), 2);
        assert_eq!(aliases[0].value, "ls --color=auto");
        assert_eq!(aliases[1].value, "ls -G");
    }

    #[test]
    fn test_config_003_real_world_example() {
        // ARRANGE
        let source = r#"# Navigation
alias ..='cd ..'
alias ...='cd ../..'

# List aliases
alias ll='ls -la'
alias l='ls -CF'
alias ll='ls -alh'  # Override with better format

# Tools
alias grep='grep --color=auto'
alias ll='ls -lAh'  # Final override"#;

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert!(!result.contains("alias ll='ls -la'"));
        assert!(!result.contains("alias ll='ls -alh'"));
        assert!(result.contains("alias ll='ls -lAh'"));
        assert!(result.contains("alias ..='cd ..'"));
        assert!(result.contains("alias grep='grep --color=auto'"));
    }
}

#[cfg(test)]
mod tests_774_branch_aliases {
    use super::consolidate_aliases;

    #[test]
    fn test_config_003_keeps_alias_in_if_branch() {
        // ARRANGE: the same alias in both branches of an if/else (#774)
        let source = "if [ -t 1 ]; then\n  alias ll='ls -l'\nelse\n  alias ll='ls -G'\nfi";

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT: both branches keep their definition, so the if stays valid
        assert!(
            result.contains("alias ll='ls -l'"),
            "if branch alias lost: {result}"
        );
        assert!(
            result.contains("alias ll='ls -G'"),
            "else branch alias lost: {result}"
        );
    }

    #[test]
    fn test_config_003_top_level_duplicate_still_removed() {
        // ARRANGE: a top-level redefinition keeps only the last definition
        let source = "alias a='1'\nalias a='3'";

        // ACT
        let result = consolidate_aliases(source);

        // ASSERT
        assert_eq!(result, "alias a='3'");
    }
}

/// `alias ...` line prefix; capture 1 is the text after `alias`. Compiled once.
fn alias_prefix_pattern() -> &'static Regex {
    static PATTERN: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^\s*alias\s+(.*)$").expect("valid alias prefix pattern"))
}

/// One `name=value` pair that starts a word (start of the text or after whitespace);
/// capture 1 is the name. A name that is only the tail of a longer word (`ll-a=`) is not
/// matched. An unquoted value stops at a command separator, so `alias a=1;echo` is not
/// read as definitions only. Compiled once.
fn alias_pair_pattern() -> &'static Regex {
    static PATTERN: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r#"(?:^|\s)([A-Za-z_][A-Za-z0-9_]*)=('[^']*'|"[^"]*"|[^\s;&|()<>'"]+)"#)
            .expect("valid alias pair pattern")
    })
}

/// The part of `body` before an unquoted `#` that starts a word (a shell comment).
fn before_comment(body: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut word_start = true;
    for (idx, ch) in body.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                '#' if word_start => return &body[..idx],
                _ => {}
            },
        }
        word_start = quote.is_none() && ch.is_whitespace();
    }
    body
}

/// Names defined by one `alias name=value ...` line, and whether the line is definitions
/// only. A line gives names only when its whole body (after the trailing comment is cut)
/// is `name=value` pairs. If anything is left once the pairs are taken out, this code
/// cannot read the line: it gives no names and is not definitions-only, so it is kept
/// whole and never makes another line a duplicate. Any line that is not an alias gives
/// no names and `false`.
fn alias_line_parts(line: &str) -> (Vec<String>, bool) {
    let Some(body) = alias_prefix_pattern()
        .captures(line)
        .and_then(|cap| cap.get(1).map(|m| m.as_str()))
    else {
        return (Vec::new(), false);
    };
    let body = before_comment(body);
    let pair = alias_pair_pattern();
    // Only a line whose whole body is pairs gives names. Anything left after the pairs
    // are taken out means this code cannot read the line: no names, and kept whole.
    if !pair.replace_all(body, "").trim().is_empty() {
        return (Vec::new(), false);
    }
    let names = pair
        .captures_iter(body)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
        .collect();
    (names, true)
}

#[cfg(test)]
mod consolidate_keeps_second_alias_tests {
    use super::*;

    // bashrs#775: a line defining several aliases was dropped when only its first
    // alias was redefined later, so the second alias was lost.
    #[test]
    fn test_config_003_keeps_second_alias_on_line() {
        let out = consolidate_aliases("alias a='1' b='2'\nalias a='3'");
        assert!(
            out.contains("b='2'"),
            "b must survive: line defines b, which is never redefined. got:\n{out}"
        );
        assert!(
            out.contains("alias a='3'"),
            "last definition of a must stay. got:\n{out}"
        );
    }

    // A name=value after an unquoted # is a comment, not a definition.
    #[test]
    fn test_config_003_comment_pair_is_not_a_definition() {
        let out = consolidate_aliases("alias a='1' # b=2\nalias a='3'");
        assert_eq!(out, "alias a='3'", "got:\n{out}");

        let out = consolidate_aliases("alias b='0'\nalias a='1' # b=2\nalias a='3'");
        assert!(
            out.contains("alias b='0'"),
            "b is never defined. got:\n{out}"
        );
    }

    // A name must start a word: the tail of `ll-a` is not the name `a`.
    #[test]
    fn test_config_003_partial_name_is_not_a_definition() {
        let source = "alias a='0'\nalias ll-a='1'";
        assert_eq!(consolidate_aliases(source), source);
    }

    // `apt-get` is a name this code does not read, so `a` stays defined.
    #[test]
    fn test_config_003_hyphenated_name_keeps_earlier_alias() {
        let source = "alias a='0'\nalias apt-get='x'";
        assert_eq!(consolidate_aliases(source), source);
    }

    // A name with a dot is not read, so the line is kept as it is.
    #[test]
    fn test_config_003_dotted_name_is_left_as_is() {
        let source = "alias cd..='cd ..'\nalias cd..='cd ..'";
        assert_eq!(consolidate_aliases(source), source);
    }

    // A line with a word this code cannot read gives no names, so it never makes another
    // line a duplicate: the `y=2` inside the quoted value is not the name y.
    #[test]
    fn test_config_003_unreadable_line_defines_no_name_quoted_value() {
        let source = "alias y='0'\nalias ll-a='x y=2'";
        assert_eq!(consolidate_aliases(source), source);
    }

    #[test]
    fn test_config_003_unreadable_line_defines_no_name_command_arg() {
        let source = "alias a='0'\nalias ll-a='env a=1 cmd'";
        assert_eq!(consolidate_aliases(source), source);
    }

    #[test]
    fn test_config_003_unreadable_word_gives_line_no_names() {
        let source = "alias a='0'\nalias a='1' ll-a='2'";
        assert_eq!(consolidate_aliases(source), source);
    }

    // A quoted value may hold = and spaces: the only names on the line are a and b.
    #[test]
    fn test_config_003_quoted_value_with_equals_and_space() {
        let out = consolidate_aliases("alias a='x=1 y' b='2'\nalias a='3' b='4'");
        assert_eq!(out, "alias a='3' b='4'", "x is not a name. got:\n{out}");
    }

    // A # inside quotes is not a comment, so the pair before it still counts.
    #[test]
    fn test_config_003_quoted_hash_is_not_a_comment() {
        let out = consolidate_aliases("alias a='#1' b='2'\nalias a='3' b='4'");
        assert_eq!(out, "alias a='3' b='4'", "got:\n{out}");
    }

    // A line that also runs a command is kept whole, even when its alias is redefined.
    #[test]
    fn test_config_003_keeps_line_that_also_runs_a_command() {
        let out = consolidate_aliases("alias a='1'; echo hi\nalias a='3'");
        assert!(out.contains("echo hi"), "echo must survive. got:\n{out}");
    }

    #[test]
    fn test_config_003_drops_line_when_every_alias_is_redefined() {
        let out = consolidate_aliases("alias a='1' b='2'\nalias a='3' b='4'");
        assert!(!out.contains("a='1'"), "got:\n{out}");
        assert!(!out.contains("b='2'"), "got:\n{out}");
    }
}
