//! Runs a step with its time limit, its retries and what it does after a failure (#1419).

use super::{PostconditionResult, StepExecutionResult, StepExecutor};
use crate::installer::settings;
use crate::installer::spec::{Step, StepCheckpoint, StepConstraints};
use crate::models::{Error, Result};
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, Permissions};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// How a step ended, with its retries.
#[derive(Debug)]
pub struct StepRun {
    /// What the last attempt did
    pub result: Result<StepExecutionResult>,
    /// How often the step ran
    pub attempts: u32,
    /// What bashrs did after the failure, one line for each action
    pub undone: Vec<String>,
}

impl StepRun {
    /// Did the last attempt succeed?
    pub fn is_success(&self) -> bool {
        self.result.as_ref().is_ok_and(|result| result.success)
    }
}

/// A state file as it was before the step. `None`: there was none.
type SavedFile = (PathBuf, Option<(Vec<u8>, Permissions)>);

impl StepExecutor {
    /// Runs `step` with its `environment`, `timing`, `constraints` and `checkpoint`. `outer` has
    /// the variables that all steps get, and the artifacts of this one.
    pub fn run_step(&self, step: &Step, outer: &BTreeMap<String, String>) -> StepRun {
        let mut run = StepRun {
            result: Err(Error::Internal("the step did not run".to_string())),
            attempts: 0,
            undone: Vec::new(),
        };
        if let Err(e) = self.run_attempts(step, outer, &mut run) {
            run.result = Err(e);
        }
        run
    }

    fn run_attempts(
        &self,
        step: &Step,
        outer: &BTreeMap<String, String>,
        run: &mut StepRun,
    ) -> Result<()> {
        let executor = self.for_step(step, outer)?;
        let _lock = lock(&step.constraints)?;
        let saved = executor.save(&step.checkpoint)?;
        let retry = step.timing.retry.as_ref();
        let last = retry.map_or(1, |retry| retry.count.saturating_add(1));
        while run.attempts < last && !run.is_success() {
            run.attempts += 1;
            if let Some(retry) = retry.filter(|_| run.attempts > 1) {
                std::thread::sleep(settings::delay_before(retry, run.attempts)?);
            }
            run.result = executor.execute_step(step);
        }
        let is_kept = step.on_failure.as_ref().is_some_and(|f| f.preserve_state);
        if !run.is_success() && step.checkpoint.enabled && !is_kept {
            run.undone = executor.undo(&step.checkpoint, saved);
        }
        Ok(())
    }

    /// The executor with the variables and the time limit of `step`.
    fn for_step(&self, step: &Step, outer: &BTreeMap<String, String>) -> Result<Self> {
        let mut config = self.config.clone();
        config.environment.extend(outer.clone());
        let known: HashMap<String, String> = config.environment.clone();
        let value = |name: &str| {
            known
                .get(name)
                .cloned()
                .or_else(|| std::env::var(name).ok())
        };
        config
            .environment
            .extend(settings::variables(&step.environment, &value)?);
        let mut executor = Self::with_config(config);
        if let Some(timeout) = &step.timing.timeout {
            executor.timeout = Some(settings::duration(timeout)?);
        }
        Ok(executor)
    }

    fn save(&self, checkpoint: &StepCheckpoint) -> Result<Vec<SavedFile>> {
        let files = checkpoint.state_files.iter().filter(|_| checkpoint.enabled);
        let save = |name: &String| {
            let path = self.resolve(name);
            if !path.exists() {
                return Ok((path, None));
            }
            let named = |e: std::io::Error| {
                Error::Io(std::io::Error::new(
                    e.kind(),
                    format!("state file `{name}`: {e}"),
                ))
            };
            let mode = std::fs::metadata(&path).map_err(named)?.permissions();
            let content = std::fs::read(&path).map_err(named)?;
            Ok((path, Some((content, mode))))
        };
        files.map(save).collect()
    }

    /// Puts the state files back and runs `rollback`.
    fn undo(&self, checkpoint: &StepCheckpoint, saved: Vec<SavedFile>) -> Vec<String> {
        let mut done = Vec::new();
        for (path, before) in saved {
            let name = path.display();
            let restored = match before {
                Some((content, mode)) => std::fs::write(&path, content)
                    .and_then(|()| std::fs::set_permissions(&path, mode)),
                None if path.exists() => std::fs::remove_file(&path),
                None => continue,
            };
            done.push(match restored {
                Ok(()) => format!("restored {name}"),
                Err(e) => format!("could not restore {name}: {e}"),
            });
        }
        if let Some(command) = &checkpoint.rollback {
            let result = self.check_command_succeeds(command);
            let what = if result.passed {
                "rolled back"
            } else {
                "rollback failed"
            };
            done.push(format!("{what}: {command}"));
        }
        done
    }

    /// The conditions that need more than one command: `file_mode`, `user_in_group`, `env_matches`.
    pub(super) fn check_file_mode(&self, text: &str) -> PostconditionResult {
        let found = settings::file_and_mode(text).and_then(|(file, wanted)| {
            let mode = mode(&std::fs::metadata(self.resolve(file))?);
            Ok((mode == wanted, format!("The mode of {file} is {mode:o}")))
        });
        condition("file_mode", found)
    }

    pub(super) fn check_user_in_group(&self, user: &str, group: &str) -> PostconditionResult {
        let found = self.run_command("id", &["-nG", "--", user]).map(|output| {
            let groups = String::from_utf8_lossy(&output.stdout).to_string();
            let is_in = groups.split_whitespace().any(|name| name == group);
            let what = if is_in { "is" } else { "is not" };
            (is_in, format!("{user} {what} in the group {group}"))
        });
        condition("user_in_group", found)
    }

    /// Does each variable that the step gets match its pattern?
    pub(super) fn check_environment(
        &self,
        patterns: &HashMap<String, String>,
    ) -> Vec<PostconditionResult> {
        let mut names: Vec<_> = patterns.iter().collect();
        names.sort();
        let check = |(name, pattern): (&String, &String)| {
            let own = self.config.environment.get(name).cloned();
            let value = own.or_else(|| std::env::var(name).ok()).unwrap_or_default();
            let found = settings::matches(pattern, &value);
            let details = format!("{name} is `{value}`, and `{pattern}` is wanted");
            condition("env_matches", found.map(|passed| (passed, details)))
        };
        names.into_iter().map(check).collect()
    }

    /// Runs each command of `[step.verification]`.
    pub(super) fn verify(&self, step: &Step) -> Vec<PostconditionResult> {
        let commands = step.verification.iter().flat_map(|v| &v.commands);
        let check = |command: &crate::installer::spec::VerificationCommand| {
            let cmd = &command.cmd;
            let found = self.run_command("sh", &["-c", cmd]).map(|output| {
                let text = String::from_utf8_lossy(&output.stdout).to_string();
                match &command.expect {
                    _ if !output.status.success() => (false, format!("Command failed: {cmd}")),
                    Some(expect) if !text.contains(expect.as_str()) => {
                        (false, format!("`{cmd}` does not print `{expect}`"))
                    }
                    _ => (true, format!("Command verified: {cmd}")),
                }
            });
            condition("verification", found)
        };
        commands.map(check).collect()
    }
}

fn condition(check_type: &str, found: Result<(bool, String)>) -> PostconditionResult {
    let (passed, details) = found.unwrap_or_else(|e| (false, e.to_string()));
    PostconditionResult {
        check_type: check_type.to_string(),
        passed,
        details,
    }
}

#[cfg(unix)]
fn mode(file: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    file.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode(_: &std::fs::Metadata) -> u32 {
    0
}

/// Waits until no other run on this system holds the resource. The lock ends with the `File`.
fn lock(constraints: &StepConstraints) -> Result<Option<File>> {
    let Some(name) = &constraints.exclusive_resource else {
        return Ok(None);
    };
    let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    let name: String = name.chars().map(safe).collect();
    let path = std::env::temp_dir().join(format!("bashrs-installer-{name}.lock"));
    // The file of another user can be read, which is enough to lock it.
    let file = File::open(&path).or_else(|_| File::create_new(&path));
    let file = file.or_else(|_| File::open(&path)).and_then(|file| {
        file.lock()?;
        Ok(file)
    });
    file.map(Some).map_err(|e| {
        Error::Io(std::io::Error::new(
            e.kind(),
            format!("{}: {e}", path.display()),
        ))
    })
}

/// Runs `command` and stops it, with all programs that it started, after `timeout`.
pub(super) fn output_within(command: &mut Command, timeout: Duration) -> std::io::Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let (stdout, stderr) = (reader(child.stdout.take()), reader(child.stderr.take()));
    let deadline = Instant::now().checked_add(timeout);
    let is_late = || deadline.is_some_and(|deadline| Instant::now() >= deadline);
    let status = loop {
        let is_read = stdout.is_finished() && stderr.is_finished();
        if is_read {
            if let Some(status) = child.try_wait()? {
                break status;
            }
        }
        if is_late() {
            stop(&mut child);
            let text = format!("stopped after {timeout:?}");
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, text));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = |reader: std::thread::JoinHandle<Vec<u8>>| reader.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout: text(stdout),
        stderr: text(stderr),
    })
}

fn reader(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            // What was read before an error is still the output.
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

/// Stops the program and its descendants. They stay in the process group of bashrs, so that
/// Ctrl-C still reaches them.
fn stop(child: &mut Child) {
    let table = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output();
    let table = table.map(|output| String::from_utf8_lossy(&output.stdout).to_string());
    let mut found = vec![child.id().to_string()];
    let mut at = 0;
    while let Some(parent) = found.get(at).cloned() {
        let lines = table.as_deref().unwrap_or_default().lines();
        let pairs = lines.filter_map(|line| line.trim().split_once(' '));
        let children = pairs.filter(|(_, ppid)| ppid.trim() == parent);
        found.extend(children.map(|(pid, _)| pid.to_string()));
        at += 1;
    }
    // The program itself is stopped by `Child`, so nothing here can fail unseen.
    let _ = Command::new("kill").arg("-9").args(&found).output();
    let _ = child.kill();
    let _ = child.wait();
}
