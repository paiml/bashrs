//! Shell configuration file analyzer
//!
//! Analyzes shell configuration files to detect issues, performance problems,
//! and provide insights.

use super::{ConfigAnalysis, ConfigType, PerformanceIssue};
use crate::config::{aliaser, deduplicator, nondeterminism, quoter};
use std::path::PathBuf;

/// Analyze a shell configuration file
pub fn analyze_config(source: &str, file_path: PathBuf) -> ConfigAnalysis {
    let config_type = ConfigType::from_path(&file_path);
    let line_count = source.lines().count();
    let mut issues = Vec::new();

    // Analyze PATH entries (CONFIG-001)
    let path_entries = deduplicator::analyze_path_entries(source);
    let path_issues = deduplicator::detect_duplicate_paths(&path_entries);
    issues.extend(path_issues);

    // Analyze unquoted variables (CONFIG-002)
    let unquoted_vars = quoter::analyze_unquoted_variables(source);
    let quote_issues = quoter::detect_unquoted_variables(&unquoted_vars);
    issues.extend(quote_issues);

    // Analyze duplicate aliases (CONFIG-003)
    let aliases = aliaser::analyze_aliases(source);
    let alias_issues = aliaser::detect_duplicate_aliases(&aliases);
    issues.extend(alias_issues);

    // Analyze non-deterministic constructs (CONFIG-004)
    let nondeterministic_constructs = nondeterminism::analyze_nondeterminism(source);
    let nondeterminism_issues = nondeterminism::detect_nondeterminism(&nondeterministic_constructs);
    issues.extend(nondeterminism_issues);

    let complexity_score = calculate_complexity(source);
    let performance_issues = detect_performance_issues(source);

    ConfigAnalysis {
        file_path,
        config_type,
        line_count,
        complexity_score,
        issues,
        path_entries,
        performance_issues,
    }
}

/// Calculate complexity score (0-10)
fn calculate_complexity(source: &str) -> u8 {
    let line_count = source.lines().count();

    // Simple heuristic based on line count
    if line_count < 50 {
        3
    } else if line_count < 100 {
        5
    } else if line_count < 200 {
        7
    } else {
        9
    }
}

/// Detect performance issues (CONFIG-005)
fn detect_performance_issues(source: &str) -> Vec<PerformanceIssue> {
    let mut issues = Vec::new();

    for (line_num, line) in source.lines().enumerate() {
        let line_num = line_num + 1;

        // Detect expensive eval operations
        if line.contains("eval")
            && (line.contains("rbenv") || line.contains("pyenv") || line.contains("nodenv"))
        {
            let command = line.trim().to_string();
            issues.push(PerformanceIssue {
                line: line_num,
                command,
                estimated_cost_ms: 150, // Rough estimate
                suggestion: "Consider lazy-loading this version manager".to_string(),
            });
        }
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_config_basic() {
        // ARRANGE
        let source = r#"export PATH="/usr/local/bin:$PATH"
export EDITOR="vim"
alias ll='ls -la'"#;
        let path = PathBuf::from("/home/user/.bashrc");

        // ACT
        let analysis = analyze_config(source, path);

        // ASSERT
        assert_eq!(analysis.config_type, ConfigType::Bashrc);
        assert_eq!(analysis.line_count, 3);
        assert_eq!(analysis.path_entries.len(), 1);
        assert_eq!(analysis.issues.len(), 0);
    }

    #[test]
    fn test_analyze_config_with_duplicates() {
        // ARRANGE
        let source = r#"export PATH="/usr/local/bin:$PATH"
export PATH="/opt/homebrew/bin:$PATH"
export PATH="/usr/local/bin:$PATH""#;
        let path = PathBuf::from("/home/user/.bashrc");

        // ACT
        let analysis = analyze_config(source, path);

        // ASSERT
        assert_eq!(analysis.path_entries.len(), 3);
        assert_eq!(analysis.issues.len(), 1); // One duplicate
        assert_eq!(analysis.issues[0].rule_id, "CONFIG-001");
    }

    #[test]
    fn test_detect_performance_issues() {
        // ARRANGE
        let source = r#"eval "$(rbenv init -)""#;

        // ACT
        let issues = detect_performance_issues(source);

        // ASSERT
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 1);
        assert!(issues[0].command.contains("rbenv"));
    }

    #[test]
    fn test_calculate_complexity_bucket_boundaries() {
        // ARRANGE
        let lines = |n: usize| "x\n".repeat(n);

        // ACT / ASSERT
        assert_eq!(calculate_complexity(""), 3);
        assert_eq!(calculate_complexity(&lines(49)), 3);
        assert_eq!(calculate_complexity(&lines(50)), 5);
        assert_eq!(calculate_complexity(&lines(99)), 5);
        assert_eq!(calculate_complexity(&lines(100)), 7);
        assert_eq!(calculate_complexity(&lines(199)), 7);
        assert_eq!(calculate_complexity(&lines(200)), 9);
    }

    #[test]
    fn test_detect_performance_issues_skips_non_manager_and_no_eval_lines() {
        // ARRANGE
        let source = "rbenv init -\neval \"$(ssh-agent -s)\"\neval \"$(pyenv init -)\"";

        // ACT
        let issues = detect_performance_issues(source);

        // ASSERT
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 3);
        assert_eq!(issues[0].estimated_cost_ms, 150);
    }

    #[test]
    fn test_detect_performance_issues_flags_nodenv_and_trims_command() {
        // ARRANGE: two inputs that differ in line number and leading whitespace,
        // so a hardcoded line or an untrimmed command fails one of them.
        let indented = "  eval \"$(nodenv init -)\"";
        let tabbed = "export EDITOR=vim\n\teval \"$(nodenv init -)\"";

        // ACT
        let first = detect_performance_issues(indented);
        let second = detect_performance_issues(tabbed);

        // ASSERT
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].line, 1);
        assert_eq!(first[0].command, "eval \"$(nodenv init -)\"");
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].line, 2);
        assert_eq!(second[0].command, "eval \"$(nodenv init -)\"");
    }

    #[test]
    fn test_detect_performance_issues_nodenv_near_misses() {
        // ARRANGE: one character short of the manager name, and the manager
        // name without an eval.
        let one_short = "eval \"$(noden init -)\"";
        let no_eval = "nodenv init -";

        // ACT
        let short_issues = detect_performance_issues(one_short);
        let no_eval_issues = detect_performance_issues(no_eval);

        // ASSERT
        assert!(short_issues.is_empty());
        assert!(no_eval_issues.is_empty());
    }
}
