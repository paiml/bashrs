//! Step Executor for Installer Framework (Issue #113)
//!
//! This module provides actual execution of installer steps:
//!
//! - Script execution (shell commands)
//! - Package installation (apt-get, dnf, etc.)
//! - File operations (write, chmod)
//! - User/group management
//!
//! # Limits
//!
//! The steps change the system directly: there is no sandbox. A step that runs
//! twice does its work twice, unless its precondition fails the second time.

use crate::models::{Error, Result};
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Output, Stdio};

#[path = "executor_run.rs"]
mod run;
pub use run::StepRun;

/// Execution result for a step
#[derive(Debug, Clone)]
pub struct StepExecutionResult {
    /// Step ID that was executed
    pub step_id: String,
    /// Whether the step succeeded
    pub success: bool,
    /// Exit code (for script/command execution)
    pub exit_code: Option<i32>,
    /// Standard output
    pub stdout: String,
    /// Standard error
    pub stderr: String,
    /// Duration of execution
    pub duration_ms: u64,
    /// Any postcondition check results
    pub postcondition_results: Vec<PostconditionResult>,
}

/// Result of a postcondition check
#[derive(Debug, Clone)]
pub struct PostconditionResult {
    /// Type of check (file_exists, command_succeeds, etc.)
    pub check_type: String,
    /// Whether the check passed
    pub passed: bool,
    /// Details about the check
    pub details: String,
}

/// Step executor configuration
#[derive(Debug, Clone, Default)]
pub struct ExecutorConfig {
    /// Whether to run in dry-run mode (simulate only)
    pub dry_run: bool,
    /// Whether to use sudo for privileged operations
    pub use_sudo: bool,
    /// Environment variables to inject
    pub environment: HashMap<String, String>,
    /// Working directory for execution
    pub working_dir: Option<String>,
    /// How many seconds a command may run. 0: until it ends
    pub timeout_secs: u64,
}

/// Step executor handles actual step execution
pub struct StepExecutor {
    config: ExecutorConfig,
    /// The time limit of one step, instead of `timeout_secs`
    timeout: Option<std::time::Duration>,
}

impl StepExecutor {
    /// Create a new executor with default config
    pub fn new() -> Self {
        Self::with_config(ExecutorConfig::default())
    }

    /// Create a new executor with custom config
    pub fn with_config(config: ExecutorConfig) -> Self {
        let limit = Some(config.timeout_secs).filter(|seconds| *seconds > 0);
        Self {
            config,
            timeout: limit.map(std::time::Duration::from_secs),
        }
    }

    /// Execute a script action
    pub fn execute_script(
        &self,
        step_id: &str,
        interpreter: &str,
        content: &str,
    ) -> Result<StepExecutionResult> {
        let start = std::time::Instant::now();

        if self.config.dry_run {
            return Ok(StepExecutionResult {
                step_id: step_id.to_string(),
                success: true,
                exit_code: Some(0),
                stdout: format!(
                    "[DRY-RUN] Would execute script with {}:\n{}",
                    interpreter, content
                ),
                stderr: String::new(),
                duration_ms: 0,
                postcondition_results: vec![],
            });
        }

        // Execute the script
        let output = self.run_command(interpreter, &["-c", content])?;

        let success = output.status.success();
        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(StepExecutionResult {
            step_id: step_id.to_string(),
            success,
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            duration_ms,
            postcondition_results: vec![],
        })
    }

    /// Execute an apt-install action
    pub fn execute_apt_install(
        &self,
        step_id: &str,
        packages: &[String],
    ) -> Result<StepExecutionResult> {
        let start = std::time::Instant::now();

        if packages.is_empty() {
            return Ok(StepExecutionResult {
                step_id: step_id.to_string(),
                success: true,
                exit_code: Some(0),
                stdout: "No packages to install".to_string(),
                stderr: String::new(),
                duration_ms: 0,
                postcondition_results: vec![],
            });
        }

        if self.config.dry_run {
            return Ok(StepExecutionResult {
                step_id: step_id.to_string(),
                success: true,
                exit_code: Some(0),
                stdout: format!("[DRY-RUN] Would install packages: {}", packages.join(", ")),
                stderr: String::new(),
                duration_ms: 0,
                postcondition_results: vec![],
            });
        }

        // Build apt-get command
        let mut args = vec!["-y", "install"];
        let package_refs: Vec<&str> = packages.iter().map(|s| s.as_str()).collect();
        args.extend(package_refs);

        let program = if self.config.use_sudo {
            "sudo"
        } else {
            "apt-get"
        };

        let output = if self.config.use_sudo {
            let mut sudo_args = vec!["apt-get"];
            sudo_args.extend(args);
            self.run_command(program, &sudo_args)?
        } else {
            self.run_command(program, &args)?
        };

        let success = output.status.success();
        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(StepExecutionResult {
            step_id: step_id.to_string(),
            success,
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            duration_ms,
            postcondition_results: vec![],
        })
    }

    /// Execute a file-write action
    pub fn execute_file_write(
        &self,
        step_id: &str,
        path: &str,
        content: &str,
    ) -> Result<StepExecutionResult> {
        let start = std::time::Instant::now();

        if self.config.dry_run {
            return Ok(StepExecutionResult {
                step_id: step_id.to_string(),
                success: true,
                exit_code: Some(0),
                stdout: format!("[DRY-RUN] Would write {} bytes to {}", content.len(), path),
                stderr: String::new(),
                duration_ms: 0,
                postcondition_results: vec![],
            });
        }

        // Create parent directories if needed
        let file = self.resolve(path);
        if let Some(parent) = file.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    Error::Io(std::io::Error::new(
                        e.kind(),
                        format!("Failed to create parent directory for {}: {}", path, e),
                    ))
                })?;
            }
        }

        // Write the file
        std::fs::write(&file, content).map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to write file {}: {}", path, e),
            ))
        })?;

        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(StepExecutionResult {
            step_id: step_id.to_string(),
            success: true,
            exit_code: Some(0),
            stdout: format!("Wrote {} bytes to {}", content.len(), path),
            stderr: String::new(),
            duration_ms,
            postcondition_results: vec![],
        })
    }

    /// Execute a user-add-to-group action
    pub fn execute_user_group(
        &self,
        step_id: &str,
        user: &str,
        group: &str,
    ) -> Result<StepExecutionResult> {
        let start = std::time::Instant::now();

        if self.config.dry_run {
            return Ok(StepExecutionResult {
                step_id: step_id.to_string(),
                success: true,
                exit_code: Some(0),
                stdout: format!("[DRY-RUN] Would add user {} to group {}", user, group),
                stderr: String::new(),
                duration_ms: 0,
                postcondition_results: vec![],
            });
        }

        // Use usermod -aG to add user to group
        let program = if self.config.use_sudo {
            "sudo"
        } else {
            "usermod"
        };

        let output = if self.config.use_sudo {
            self.run_command(program, &["usermod", "-aG", group, user])?
        } else {
            self.run_command(program, &["-aG", group, user])?
        };

        let success = output.status.success();
        let duration_ms = start.elapsed().as_millis() as u64;

        Ok(StepExecutionResult {
            step_id: step_id.to_string(),
            success,
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            duration_ms,
            postcondition_results: vec![],
        })
    }

    /// The commands run in the working directory, and a relative path starts there too (#1417)
    fn resolve(&self, path: &str) -> std::path::PathBuf {
        let folder = self.config.working_dir.as_deref().unwrap_or_default();
        Path::new(folder).join(path)
    }

    /// Check a postcondition: file_exists
    pub fn check_file_exists(&self, path: &str) -> PostconditionResult {
        let exists = self.resolve(path).exists();
        PostconditionResult {
            check_type: "file_exists".to_string(),
            passed: exists,
            details: if exists {
                format!("File exists: {}", path)
            } else {
                format!("File does not exist: {}", path)
            },
        }
    }

    /// Check a postcondition: command_succeeds
    pub fn check_command_succeeds(&self, command: &str) -> PostconditionResult {
        let result = self.run_command("sh", &["-c", command]);
        match result {
            Ok(output) => {
                let success = output.status.success();
                PostconditionResult {
                    check_type: "command_succeeds".to_string(),
                    passed: success,
                    details: if success {
                        format!("Command succeeded: {}", command)
                    } else {
                        format!(
                            "Command failed (exit {}): {}",
                            output.status.code().unwrap_or(-1),
                            command
                        )
                    },
                }
            }
            Err(e) => PostconditionResult {
                check_type: "command_succeeds".to_string(),
                passed: false,
                details: format!("Command execution error: {}", e),
            },
        }
    }

    /// Check a postcondition: service_active
    pub fn check_service_active(&self, service: &str) -> PostconditionResult {
        let result = self.run_command("systemctl", &["is-active", service]);
        match result {
            Ok(output) => {
                let active = output.status.success();
                PostconditionResult {
                    check_type: "service_active".to_string(),
                    passed: active,
                    details: if active {
                        format!("Service is active: {}", service)
                    } else {
                        format!("Service is not active: {}", service)
                    },
                }
            }
            Err(e) => PostconditionResult {
                check_type: "service_active".to_string(),
                passed: false,
                details: format!("Failed to check service status: {}", e),
            },
        }
    }

    /// Execute a step from the spec
    pub fn execute_step(&self, step: &super::spec::Step) -> Result<StepExecutionResult> {
        let start = std::time::Instant::now();

        if let Some(failed) = self.failed_precondition(&step.preconditions) {
            return Ok(StepExecutionResult {
                step_id: step.id.clone(),
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: format!("Precondition failed: {}", failed.details),
                duration_ms: start.elapsed().as_millis() as u64,
                postcondition_results: vec![],
            });
        }

        // Dispatch based on action type
        let mut result = match step.action.as_str() {
            "script" => {
                if let Some(ref script) = step.script {
                    self.execute_script(&step.id, &script.interpreter, &script.content)?
                } else {
                    StepExecutionResult {
                        step_id: step.id.clone(),
                        success: false,
                        exit_code: None,
                        stdout: String::new(),
                        stderr: "Script action requires script content".to_string(),
                        duration_ms: 0,
                        postcondition_results: vec![],
                    }
                }
            }
            "apt-install" => self.execute_apt_install(&step.id, &step.packages)?,
            "file-write" => match (&step.path, &step.content) {
                (Some(path), Some(content)) => self.execute_file_write(&step.id, path, content)?,
                _ => StepExecutionResult {
                    step_id: step.id.clone(),
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: "file-write action requires path and content".to_string(),
                    duration_ms: 0,
                    postcondition_results: vec![],
                },
            },
            "user-add-to-group" => match (&step.user, &step.group) {
                (Some(user), Some(group)) => self.execute_user_group(&step.id, user, group)?,
                _ => StepExecutionResult {
                    step_id: step.id.clone(),
                    success: false,
                    exit_code: None,
                    stdout: String::new(),
                    stderr: "user-add-to-group action requires user and group".to_string(),
                    duration_ms: 0,
                    postcondition_results: vec![],
                },
            },
            other => StepExecutionResult {
                step_id: step.id.clone(),
                success: false,
                exit_code: None,
                stdout: String::new(),
                stderr: format!("Unknown action type: {}", other),
                duration_ms: 0,
                postcondition_results: vec![],
            },
        };

        // Check postconditions if step succeeded
        if result.success {
            result.postcondition_results = self.check_postconditions(&step.postconditions);
            result.postcondition_results.extend(self.verify(step));

            // Step fails if any postcondition fails
            let all_passed = result.postcondition_results.iter().all(|r| r.passed);
            if !all_passed {
                result.success = false;
                result.stderr.push_str("\nPostcondition check failed");
            }
        }

        result.duration_ms = start.elapsed().as_millis() as u64;
        Ok(result)
    }

    /// The first condition that has to hold before the step runs, and does not (#1417)
    fn failed_precondition(
        &self,
        preconditions: &super::spec::Precondition,
    ) -> Option<PostconditionResult> {
        let file = preconditions.file_exists.as_ref();
        let command = preconditions.command_succeeds.as_ref();
        let file = file.map(|path| self.check_file_exists(path));
        let failed = file.filter(|result| !result.passed).or_else(|| {
            let command = command.map(|command| self.check_command_succeeds(command));
            command.filter(|result| !result.passed)
        });
        failed.or_else(|| {
            let mut environment = self
                .check_environment(&preconditions.env_matches)
                .into_iter();
            environment.find(|result| !result.passed)
        })
    }

    /// Check all postconditions for a step
    fn check_postconditions(
        &self,
        postconditions: &super::spec::Postcondition,
    ) -> Vec<PostconditionResult> {
        let mut results = Vec::new();

        if let Some(ref path) = postconditions.file_exists {
            results.push(self.check_file_exists(path));
        }

        if let Some(ref cmd) = postconditions.command_succeeds {
            results.push(self.check_command_succeeds(cmd));
        }

        if let Some(ref service) = postconditions.service_active {
            results.push(self.check_service_active(service));
        }

        if let Some(mode) = &postconditions.file_mode {
            results.push(self.check_file_mode(mode));
        }

        if let Some(check) = &postconditions.user_in_group {
            results.push(self.check_user_in_group(&check.user, &check.group));
        }

        results.extend(self.check_environment(&postconditions.env_matches));

        // Check packages_absent (packages should NOT be installed)
        for pkg in &postconditions.packages_absent {
            let (passed, details) = match self.run_command("dpkg", &["-s", pkg]) {
                Ok(output) if output.status.success() => (
                    false,
                    format!("Package is installed (should be absent): {pkg}"),
                ),
                // dpkg ends with 1 for a package that is not installed, and with 2 for an error
                Ok(output) if output.status.code() == Some(1) => {
                    (true, format!("Package is absent: {pkg}"))
                }
                Ok(output) => {
                    let reason = String::from_utf8_lossy(&output.stderr);
                    let reason = reason.lines().next().unwrap_or_default();
                    (
                        false,
                        format!("Cannot tell whether {pkg} is installed: {reason}"),
                    )
                }
                Err(e) => (
                    false,
                    format!("Cannot tell whether {pkg} is installed: {e}"),
                ),
            };
            results.push(PostconditionResult {
                check_type: "package_absent".to_string(),
                passed,
                details,
            });
        }

        results
    }

    /// Run a command with the executor's configuration
    fn run_command(&self, program: &str, args: &[&str]) -> Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());

        // Set environment variables
        for (key, value) in &self.config.environment {
            cmd.env(key, value);
        }

        // Set working directory if configured
        if let Some(ref dir) = self.config.working_dir {
            cmd.current_dir(dir);
        }

        let output = match self.timeout {
            Some(timeout) => run::output_within(&mut cmd, timeout),
            None => cmd.output(),
        };
        output.map_err(|e| {
            Error::Io(std::io::Error::new(
                e.kind(),
                format!("Failed to execute {}: {}", program, e),
            ))
        })
    }
}

include!("executor_default.rs");

#[cfg(test)]
#[path = "executor_tests.rs"]
mod executor_tests;
