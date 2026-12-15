//! Compliance configuration (.bashrs/comply.toml)

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Artifact scope for compliance tracking
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Project,
    User,
    System,
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Scope::Project => write!(f, "project"),
            Scope::User => write!(f, "user"),
            Scope::System => write!(f, "system"),
        }
    }
}

/// Top-level comply configuration
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComplyConfig {
    pub comply: ComplyMeta,
    pub scopes: ScopeConfig,
    pub project: ArtifactList,
    pub user: ArtifactList,
    pub rules: RuleConfig,
    pub thresholds: ThresholdConfig,
    pub integration: IntegrationConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ComplyMeta {
    pub version: String,
    pub bashrs_version: String,
    pub created: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScopeConfig {
    pub project: bool,
    pub user: bool,
    pub system: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactList {
    pub artifacts: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleConfig {
    pub posix: bool,
    pub determinism: bool,
    pub idempotency: bool,
    pub security: bool,
    pub quoting: bool,
    pub shellcheck: bool,
    pub makefile_safety: bool,
    pub dockerfile_best: bool,
    pub config_hygiene: bool,
    pub pzsh_budget: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThresholdConfig {
    pub min_score: u32,
    pub max_violations: u32,
    pub shellcheck_severity: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntegrationConfig {
    pub pzsh: String,
    pub pmat: String,
}

impl ComplyConfig {
    /// Create default configuration for a new project
    pub fn new_default(bashrs_version: &str) -> Self {
        Self {
            comply: ComplyMeta {
                version: "1.0.0".to_string(),
                bashrs_version: bashrs_version.to_string(),
                created: chrono_now(),
            },
            scopes: ScopeConfig {
                project: true,
                user: false,
                system: false,
            },
            project: ArtifactList {
                artifacts: Vec::new(),
            },
            user: ArtifactList {
                artifacts: Vec::new(),
            },
            rules: RuleConfig {
                posix: true,
                determinism: true,
                idempotency: true,
                security: true,
                quoting: true,
                shellcheck: true,
                makefile_safety: true,
                dockerfile_best: true,
                config_hygiene: true,
                pzsh_budget: "auto".to_string(),
            },
            thresholds: ThresholdConfig {
                min_score: 80,
                max_violations: 0,
                shellcheck_severity: "warning".to_string(),
            },
            integration: IntegrationConfig {
                pzsh: "auto".to_string(),
                pmat: "auto".to_string(),
            },
        }
    }

    /// Load from .bashrs/comply.toml.
    ///
    /// A missing file is `None` with no output. A file that exists but does not
    /// parse is reported on stderr (path and toml error) and is also `None`, so
    /// the caller falls back to defaults visibly rather than silently.
    pub fn load(project_path: &Path) -> Option<Self> {
        let config_path = project_path.join(".bashrs").join("comply.toml");
        let content = std::fs::read_to_string(&config_path).ok()?;
        match toml::from_str(&content) {
            Ok(config) => Some(config),
            Err(e) => {
                eprintln!("warning: ignoring {}: {e}", config_path.display());
                None
            }
        }
    }

    /// Save to .bashrs/comply.toml
    pub fn save(&self, project_path: &Path) -> std::io::Result<()> {
        let dir = project_path.join(".bashrs");
        std::fs::create_dir_all(&dir)?;
        let config_path = dir.join("comply.toml");
        let content =
            toml::to_string_pretty(self).map_err(|e| std::io::Error::other(e.to_string()))?;
        std::fs::write(config_path, content)
    }

    /// Check if a comply.toml already exists
    pub fn exists(project_path: &Path) -> bool {
        project_path.join(".bashrs").join("comply.toml").exists()
    }

    /// Get the config file path
    pub fn config_path(project_path: &Path) -> PathBuf {
        project_path.join(".bashrs").join("comply.toml")
    }
}

fn chrono_now() -> String {
    // ISO 8601 timestamp without external chrono dependency
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = duration.as_secs();
    // Simple UTC timestamp format
    format!("{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set on the child process so it runs `load` directly and its stderr is
    /// the real process stderr (libtest captures `eprintln!` in-process).
    const CHILD_DIR_ENV: &str = "BASHRS_COMPLY_LOAD_CHILD_DIR";

    #[test]
    fn load_warns_on_unparseable_comply_toml() {
        if let Ok(dir) = std::env::var(CHILD_DIR_ENV) {
            assert!(ComplyConfig::load(Path::new(&dir)).is_none());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".bashrs")).unwrap();
        let config_path = ComplyConfig::config_path(dir.path());
        std::fs::write(&config_path, "not = [valid\n").unwrap();

        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "comply::config::tests::load_warns_on_unparseable_comply_toml",
                "--nocapture",
            ])
            .env(CHILD_DIR_ENV, dir.path())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "child failed: {stderr}");
        assert!(
            stderr.contains(&config_path.display().to_string()),
            "stderr must name the path: {stderr}"
        );
        assert!(
            stderr.contains("parse error"),
            "stderr must carry the toml error: {stderr}"
        );
    }

    #[test]
    fn load_missing_file_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ComplyConfig::load(dir.path()).is_none());
    }
}
