//! Compliance runner — orchestrates checks across artifacts and rules

use super::config::{ComplyConfig, Scope};
use super::discovery::{self, Artifact};
use super::rules::{self, RuleId, RuleResult};
use super::scoring::{self, ProjectScore};
use std::path::{Component, Path, PathBuf};

/// Run compliance check for a project
pub fn run_check(project_path: &Path, scope: Option<Scope>, config: &ComplyConfig) -> ProjectScore {
    let artifacts = collect_artifacts(project_path, scope, config);
    let mut artifact_scores = Vec::new();

    for artifact in &artifacts {
        let content = match read_artifact_content(project_path, artifact) {
            Some(c) => c,
            None => continue,
        };

        let rules = RuleId::applicable_rules(artifact.kind);
        let enabled_rules: Vec<RuleId> = rules
            .into_iter()
            .filter(|r| is_rule_enabled(r, config))
            .collect();

        let suppressions = parse_suppressions(&content);

        let results: Vec<RuleResult> = enabled_rules
            .iter()
            .map(|rule| {
                let result = rules::check_rule(*rule, &content, artifact);
                apply_suppressions(result, &suppressions)
            })
            .collect();

        let name = artifact.display_name();
        let score = scoring::compute_artifact_score(&name, &results);
        artifact_scores.push(score);
    }

    scoring::compute_project_score(artifact_scores)
}

/// Collect artifacts based on scope and config
fn collect_artifacts(
    project_path: &Path,
    scope: Option<Scope>,
    config: &ComplyConfig,
) -> Vec<Artifact> {
    match scope {
        Some(Scope::Project) => project_artifacts(project_path, config),
        Some(Scope::User) => {
            if config.scopes.user {
                discovery::discover(project_path, Scope::User)
            } else {
                vec![]
            }
        }
        Some(Scope::System) => {
            if config.scopes.system {
                discovery::discover(project_path, Scope::System)
            } else {
                vec![]
            }
        }
        None => {
            let mut artifacts = Vec::new();
            if config.scopes.project {
                artifacts.extend(project_artifacts(project_path, config));
            }
            if config.scopes.user {
                artifacts.extend(discovery::discover(project_path, Scope::User));
            }
            if config.scopes.system {
                artifacts.extend(discovery::discover(project_path, Scope::System));
            }
            artifacts
        }
    }
}

/// Project-scope artifacts: glob discovery plus the `[project].artifacts` list
fn project_artifacts(project_path: &Path, config: &ComplyConfig) -> Vec<Artifact> {
    let mut artifacts = discovery::discover(project_path, Scope::Project);
    let listed = listed_artifacts(project_path, &config.project.artifacts, &artifacts);
    for warning in &listed.warnings {
        eprintln!("warning: {warning}");
    }
    artifacts.extend(listed.artifacts);
    artifacts
}

/// Result of resolving the `[project].artifacts` list
#[derive(Debug, Default)]
struct ListedArtifacts {
    /// Listed files to check, not already found by glob discovery
    artifacts: Vec<Artifact>,
    /// One message per listed entry that was not checked
    warnings: Vec<String>,
}

/// Resolve each `[project].artifacts` entry against the project root.
///
/// Entries that are absolute, contain `..`, resolve outside the root through
/// a symlink, are missing, or have no recognised shell kind are reported in
/// `warnings`, never dropped silently.
fn listed_artifacts(
    project_path: &Path,
    entries: &[String],
    discovered: &[Artifact],
) -> ListedArtifacts {
    let mut out = ListedArtifacts::default();
    for entry in entries {
        let Some(rel) = normalize_listed_path(entry) else {
            out.warnings.push(format!(
                "[project].artifacts entry '{entry}' must be a relative path inside the project; skipped"
            ));
            continue;
        };
        let full = project_path.join(&rel);
        if !full.is_file() {
            out.warnings.push(format!(
                "[project].artifacts entry '{entry}' not found; skipped"
            ));
            continue;
        }
        if !resolves_inside(project_path, &full) {
            out.warnings.push(format!(
                "[project].artifacts entry '{entry}' resolves outside the project; skipped"
            ));
            continue;
        }
        let already = discovered
            .iter()
            .chain(out.artifacts.iter())
            .any(|a| a.path == rel);
        if already {
            continue;
        }
        match discovery::classify(&full) {
            Some(kind) => out.artifacts.push(Artifact::new(rel, Scope::Project, kind)),
            None => out.warnings.push(format!(
                "[project].artifacts entry '{entry}' has no recognised shell kind; skipped"
            )),
        }
    }
    out
}

/// Lexically normalise a listed path to a relative path of normal components.
/// Returns `None` for absolute paths, `..`, or an empty path.
fn normalize_listed_path(entry: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in Path::new(entry).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) | Component::ParentDir => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// True when the canonical target of `full` lies inside the canonical root
fn resolves_inside(project_path: &Path, full: &Path) -> bool {
    match (project_path.canonicalize(), full.canonicalize()) {
        (Ok(root), Ok(target)) => target.starts_with(root),
        _ => false,
    }
}

fn read_artifact_content(project_path: &Path, artifact: &Artifact) -> Option<String> {
    let full_path = match artifact.scope {
        Scope::Project => project_path.join(&artifact.path),
        _ => artifact.path.clone(),
    };
    std::fs::read_to_string(full_path).ok()
}

fn is_rule_enabled(rule: &RuleId, config: &ComplyConfig) -> bool {
    match rule {
        RuleId::Posix => config.rules.posix,
        RuleId::Determinism => config.rules.determinism,
        RuleId::Idempotency => config.rules.idempotency,
        RuleId::Security => config.rules.security,
        RuleId::Quoting => config.rules.quoting,
        RuleId::ShellCheck => config.rules.shellcheck,
        RuleId::MakefileSafety => config.rules.makefile_safety,
        RuleId::DockerfileBest => config.rules.dockerfile_best,
        RuleId::ConfigHygiene => config.rules.config_hygiene,
        RuleId::PzshBudget => config.rules.pzsh_budget != "disabled",
    }
}

/// Format check results for human output
pub fn format_human(score: &ProjectScore) -> String {
    let mut out = String::new();

    out.push_str("═══════════════════════════════════════════════════════════\n");
    out.push_str("  COMPLIANCE CHECK — Layer 1 (Jidoka)\n");
    out.push_str("═══════════════════════════════════════════════════════════\n\n");

    // pzsh detection
    if let Some(pzsh) = discovery::detect_pzsh() {
        out.push_str(&format!(
            "Scope: project ({} artifacts) | pzsh: {} (integrated)\n\n",
            score.total_artifacts, pzsh.version
        ));
    } else {
        out.push_str(&format!(
            "Scope: project ({} artifacts) | pzsh: not found\n\n",
            score.total_artifacts
        ));
    }

    out.push_str(&format!(
        " {:<35} {:>5}  {}\n",
        "Artifact", "Score", "Status"
    ));
    out.push_str(&format!("{}\n", "─".repeat(57)));

    for artifact_score in &score.artifact_scores {
        let status = if artifact_score.violations == 0 {
            "COMPLIANT"
        } else {
            "NON-COMPLIANT"
        };
        let icon = if artifact_score.violations == 0 {
            "+"
        } else {
            "!"
        };

        out.push_str(&format!(
            " {:<35} {:>3.0}    {} {}\n",
            truncate(&artifact_score.artifact_name, 35),
            artifact_score.score,
            icon,
            status
        ));

        // Show violations
        for result in &artifact_score.results {
            for v in &result.violations {
                out.push_str(&format!("   {}\n", v));
            }
        }
    }

    out.push_str(&format!("\n{}\n", "─".repeat(57)));
    out.push_str(&format!(
        " Overall: {:.0}/100 ({}/{} compliant)\n",
        score.score, score.compliant_artifacts, score.total_artifacts
    ));
    out.push_str(&format!(" Grade: {}\n", score.grade));
    out.push_str(&format!(
        " Falsification attempts: {} ({} artifacts x rules)\n",
        score.total_falsification_attempts, score.total_artifacts
    ));
    out.push_str(&format!(
        " Falsifications succeeded: {}\n",
        score.successful_falsifications
    ));
    out.push_str("═══════════════════════════════════════════════════════════\n");

    out
}

/// Format check results showing only non-compliant artifacts
pub fn format_human_failures_only(score: &ProjectScore) -> String {
    let mut out = String::new();

    out.push_str("═══════════════════════════════════════════════════════════\n");
    out.push_str("  COMPLIANCE CHECK — Failures Only\n");
    out.push_str("═══════════════════════════════════════════════════════════\n\n");

    let failures: Vec<_> = score
        .artifact_scores
        .iter()
        .filter(|a| a.violations > 0)
        .collect();

    if failures.is_empty() {
        out.push_str(" No violations found.\n");
    } else {
        out.push_str(&format!(
            " {:<35} {:>5}  {}\n",
            "Artifact", "Score", "Violations"
        ));
        out.push_str(&format!("{}\n", "─".repeat(57)));

        for artifact_score in &failures {
            out.push_str(&format!(
                " {:<35} {:>3.0}    ! NON-COMPLIANT\n",
                truncate(&artifact_score.artifact_name, 35),
                artifact_score.score,
            ));

            for result in &artifact_score.results {
                for v in &result.violations {
                    out.push_str(&format!("   {}\n", v));
                }
            }
        }
    }

    out.push_str(&format!("\n{}\n", "─".repeat(57)));
    out.push_str(&format!(
        " Overall: {:.0}/100 | {} failures / {} artifacts\n",
        score.score,
        score.total_artifacts - score.compliant_artifacts,
        score.total_artifacts
    ));
    out.push_str(&format!(" Grade: {}\n", score.grade));
    out.push_str("═══════════════════════════════════════════════════════════\n");

    out
}

/// Format check results as JSON
pub fn format_json(score: &ProjectScore) -> String {
    let mut artifacts = Vec::new();
    for a in &score.artifact_scores {
        let violations: Vec<String> = a
            .results
            .iter()
            .flat_map(|r| r.violations.iter().map(|v| v.to_string()))
            .collect();
        artifacts.push(format!(
            r#"    {{"name":"{}","score":{:.1},"grade":"{}","violations":{}}}"#,
            a.artifact_name,
            a.score,
            a.grade,
            serde_json_array(&violations)
        ));
    }

    format!(
        r#"{{"schema":"bashrs-comply-check-v1","total_artifacts":{},"compliant_artifacts":{},"score":{:.1},"grade":"{}","falsification_attempts":{},"successful_falsifications":{},"artifacts":[
{}
]}}"#,
        score.total_artifacts,
        score.compliant_artifacts,
        score.score,
        score.grade,
        score.total_falsification_attempts,
        score.successful_falsifications,
        artifacts.join(",\n")
    )
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...", &s[..max - 3])
    }
}

fn serde_json_array(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("\"{}\"", s.replace('"', "\\\"")))
        .collect();
    format!("[{}]", quoted.join(","))
}

/// Parsed suppression directives from `# comply:disable=COMPLY-001,COMPLY-002`
pub(crate) struct Suppressions {
    /// Rules suppressed for the entire file (from first 10 lines)
    pub(crate) file_level: Vec<String>,
    /// Rules suppressed per line number
    pub(crate) line_level: std::collections::HashMap<usize, Vec<String>>,
}

/// Parse `# comply:disable=...` comments from file content
///
/// Supports:
/// - File-level: `# comply:disable=COMPLY-001` in first 10 lines
/// - Line-level: `code # comply:disable=COMPLY-001` on any line
/// - Multiple rules: `# comply:disable=COMPLY-001,COMPLY-002`
pub(crate) fn parse_suppressions(content: &str) -> Suppressions {
    let mut file_level = Vec::new();
    let mut line_level = std::collections::HashMap::new();

    for (i, line) in content.lines().enumerate() {
        let line_num = i + 1;
        if let Some(rules) = extract_disable_rules(line) {
            if is_file_level_suppression(line, line_num) {
                file_level.extend(rules);
            } else {
                line_level.insert(line_num, rules);
            }
        }
    }

    Suppressions {
        file_level,
        line_level,
    }
}

/// Extract rule IDs from a `# comply:disable=COMPLY-001,COMPLY-002` comment
pub(crate) fn extract_disable_rules(line: &str) -> Option<Vec<String>> {
    let marker = "comply:disable=";
    let pos = line.find(marker)?;
    // Must be preceded by # (possibly with spaces)
    let before = line[..pos].trim_end();
    if !before.ends_with('#') {
        return None;
    }

    let after = &line[pos + marker.len()..];
    // Take until end of line or next whitespace
    let rule_str = after.split_whitespace().next().unwrap_or("");
    let rules: Vec<String> = rule_str
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("COMPLY-"))
        .collect();

    if rules.is_empty() {
        None
    } else {
        Some(rules)
    }
}

/// File-level suppression: comment-only line in the first 10 lines
fn is_file_level_suppression(line: &str, line_num: usize) -> bool {
    line_num <= 10 && line.trim().starts_with('#')
}

/// Remove suppressed violations from a rule result
pub(crate) fn apply_suppressions(
    mut result: RuleResult,
    suppressions: &Suppressions,
) -> RuleResult {
    let rule_code = result.rule.code().to_string();

    // File-level suppression: remove all violations for this rule
    if suppressions.file_level.contains(&rule_code) {
        result.violations.clear();
        result.passed = true;
        return result;
    }

    // Line-level suppression: remove violations on specific lines
    result.violations.retain(|v| {
        if let Some(line) = v.line {
            if let Some(rules) = suppressions.line_level.get(&line) {
                return !rules.contains(&rule_code);
            }
        }
        true
    });

    result.passed = result.violations.is_empty();
    result
}

#[cfg(test)]
mod listed_artifact_tests {
    use super::collect_artifacts;
    use crate::comply::config::{ComplyConfig, Scope};
    use std::fs;
    use std::path::Path;

    fn write(root: &Path, rel: &str, body: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("parent dir")).expect("create dir");
        fs::write(path, body).expect("write file");
    }

    fn config_listing(entries: &[&str]) -> ComplyConfig {
        let mut config = ComplyConfig::new_default("test");
        config.project.artifacts = entries.iter().map(|e| e.to_string()).collect();
        config
    }

    #[test]
    fn check_includes_project_artifacts_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "tools/deploy", "#!/bin/sh\necho deploy\n");
        let config = config_listing(&["tools/deploy"]);

        let found = collect_artifacts(dir.path(), Some(Scope::Project), &config);

        assert!(
            found.iter().any(|a| a.path == Path::new("tools/deploy")),
            "listed artifact not collected: {found:?}"
        );
    }

    #[test]
    fn check_dedupes_listed_and_discovered() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "scripts/build.sh", "#!/bin/sh\necho build\n");
        let config = config_listing(&["scripts/build.sh", "./scripts/build.sh"]);

        let found = collect_artifacts(dir.path(), Some(Scope::Project), &config);

        let count = found
            .iter()
            .filter(|a| a.path == Path::new("scripts/build.sh"))
            .count();
        assert_eq!(
            count, 1,
            "listed and discovered artifact must appear once: {found:?}"
        );
    }

    #[test]
    fn check_warns_on_missing_listed_artifact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = config_listing(&["tools/missing"]);
        let listed = super::listed_artifacts(dir.path(), &config.project.artifacts, &[]);

        assert!(
            listed.artifacts.is_empty(),
            "missing file must not be collected"
        );
        assert_eq!(
            listed.warnings.len(),
            1,
            "missing file must be reported: {listed:?}"
        );
        assert!(listed.warnings[0].contains("tools/missing"));
    }

    #[test]
    fn check_rejects_path_escaping_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        // The file exists, but one level above the project root
        write(dir.path(), "escape_probe.sh", "#!/bin/sh\n");
        let root = dir.path().join("project");
        fs::create_dir_all(&root).expect("create project root");
        let config = config_listing(&["../escape_probe.sh", "/etc/passwd"]);

        let listed = super::listed_artifacts(&root, &config.project.artifacts, &[]);

        assert!(
            listed.artifacts.is_empty(),
            "escaping path must not be collected"
        );
        assert_eq!(
            listed.warnings.len(),
            2,
            "both entries must be reported: {listed:?}"
        );
    }
}
