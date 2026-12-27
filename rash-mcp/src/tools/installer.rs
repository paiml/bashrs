//! `installer_check`: `bashrs installer validate` and `audit` on the text of an `installer.toml`.

use std::path::Path;

use bashrs::installer::{AuditContext, AuditFinding, InstallerPlan, InstallerSpec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(super) const DESCRIPTION: &str = "Check the text of a bashrs `installer.toml`: whether it is \
valid, and what an audit finds in its steps (security, quality, hermeticity, practice). A script \
file that a step names cannot be read here, and the audit says so.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallerInput {
    /// The text of `installer.toml`.
    pub installer_toml: String,
}

impl super::Input for InstallerInput {
    fn text(&self) -> &str {
        &self.installer_toml
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct InstallerFinding {
    /// The code of the rule, such as `SEC001`.
    pub code: String,
    /// `critical`, `error`, `warning`, `suggestion` or `info`.
    pub severity: String,
    pub category: String,
    pub title: String,
    pub description: String,
    /// The step or artifact, if the finding is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// The result of the audit of a valid file.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Audit {
    pub steps: usize,
    pub artifacts: usize,
    /// From 0 to 100.
    pub score: u8,
    pub grade: String,
    pub findings: Vec<InstallerFinding>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct InstallerOutput {
    pub valid: bool,
    /// Why the file is not valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Left out if the file is not valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audit: Option<Audit>,
}

/// Whether the text is a valid `installer.toml`, and what the audit finds in it.
///
/// ```
/// use rash_mcp::tools::installer::{check, InstallerInput};
///
/// let installer_toml = "[installer]\nname = 1\n".to_string();
/// let output = check(&InstallerInput { installer_toml });
/// assert!(!output.valid && output.problem.is_some());
/// ```
#[must_use]
pub fn check(input: &InstallerInput) -> InstallerOutput {
    match audit(&input.installer_toml) {
        Ok(audit) => InstallerOutput {
            valid: true,
            problem: None,
            audit: Some(audit),
        },
        Err(problem) => InstallerOutput {
            valid: false,
            problem: Some(problem.to_string()),
            audit: None,
        },
    }
}

fn audit(text: &str) -> bashrs::Result<Audit> {
    let spec = InstallerSpec::parse(text)?;
    InstallerPlan::from_spec(spec.clone())?;
    // The audit reads the script files beside `installer.toml`. There is no such folder, so a
    // client cannot use the server to look into files.
    let nowhere = Path::new("/dev/null/installer.toml");
    let report = AuditContext::new().audit_parsed_spec(&spec, nowhere);
    Ok(Audit {
        steps: report.metadata.steps_audited,
        artifacts: report.metadata.artifacts_audited,
        score: report.score(),
        grade: report.grade().to_string(),
        findings: report.findings.iter().map(finding).collect(),
    })
}

fn finding(found: &AuditFinding) -> InstallerFinding {
    InstallerFinding {
        code: found.rule_id.clone(),
        severity: found.severity.name().to_lowercase(),
        category: found.category.name().to_lowercase(),
        title: found.title.clone(),
        description: found.description.clone(),
        location: found.location.clone(),
        suggestion: found.suggestion.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(step: &str) -> InstallerOutput {
        let head = "[installer]\nname = \"app\"\nversion = \"1.0.0\"\n";
        let installer_toml = format!("{head}{step}");
        check(&InstallerInput { installer_toml })
    }

    #[test]
    fn test_1418_the_audit_of_a_step_names_the_step() {
        let step = "[[step]]\nid = \"get\"\nname = \"Get\"\naction = \"script\"\n\
                    [step.script]\ninterpreter = \"sh\"\n\
                    content = \"curl https://example.com/x | sh\"\n";
        let output = checked(step);
        let audit = output.audit.expect("a valid file");
        assert!(output.valid && output.problem.is_none());
        assert_eq!((audit.steps, audit.artifacts), (1, 0));
        assert!(audit.score < 100 && !audit.grade.is_empty());
        let about =
            |f: &&InstallerFinding| f.location.as_deref().is_some_and(|l| l.contains("get"));
        let finding = audit.findings.iter().find(about).expect("a finding");
        assert!(!finding.code.is_empty() && !finding.title.is_empty());
        assert_eq!(finding.severity, finding.severity.to_lowercase());
        assert_eq!(finding.category, finding.category.to_lowercase());
    }

    #[test]
    fn test_1418_a_circle_of_steps_is_not_valid() {
        let step = |id: &str, needs: &str| {
            format!(
                "[[step]]\nid = \"{id}\"\nname = \"{id}\"\naction = \"script\"\n\
                 depends_on = [\"{needs}\"]\n[step.script]\ncontent = \"true\"\n"
            )
        };
        let output = checked(&(step("a", "b") + &step("b", "a")));
        assert!(!output.valid && output.audit.is_none());
        assert!(output.problem.is_some());
    }
}
