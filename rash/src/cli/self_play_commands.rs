//! `bashrs self-play teacher|student|run` (GH-1273, contract `selfplay-loop-v1`).
//!
//! Two modes of this one binary talk over stdin and stdout with the contracted protocol, and
//! `run` starts one of each. Every script the loop runs goes through the container sandbox: there
//! is no host fallback. Without a container runtime (`podman` or `docker`) and a digest-pinned
//! image in `SELFPLAY_IMAGE` (`<name>@sha256:<64 hex>`) each mode exits with an error before it
//! reads or writes a message.
//!
//! Candidate scripts are executed twice in the same kept work directory via
//! `selfplay_oracle::run_oracle_twice` (`sandbox::run_twice`, #1309) so the idempotency gate is
//! evaluated against real container runs.

use crate::cli::args_ext::SelfPlayCommands;
use crate::linter::{lint_shell, Severity};
use crate::models::{Error, Result};
use bashrs_oracle::selfplay_loop::{
    hello_of, preflight, run_student_session, run_teacher_session, training_tasks, Environment,
    LoopError, StudentState, TeacherSession, MAX_TRAINING_TASKS,
};
use bashrs_oracle::selfplay_oracle::OracleSpec;
use bashrs_oracle::selfplay_policy::BanditPolicy;
use bashrs_oracle::selfplay_protocol::Outcome;
use bashrs_oracle::selfplay_reward::{LintFinding, Severity as RewardSeverity};
use bashrs_oracle::selfplay_sandbox::{ProductionRunner, SystemLookup};
use std::io::Write;
use std::process::{Command, Stdio};

/// The environment variable that names the image: `<name>@sha256:<64 hex>`.
const IMAGE_ENV: &str = "SELFPLAY_IMAGE";

fn refuse(message: impl std::fmt::Display) -> Error {
    Error::Validation(format!(
        "self-play refused: {message}. It needs podman or docker and {IMAGE_ENV}=<name>@sha256:<64 hex>; \
         there is no host fallback"
    ))
}

/// An [`OracleSpec`] paired with the private `0o700` temporary parent directory that holds its
/// `work_dir`. Dropping this value removes the parent directory so no `/tmp/selfplay-priv-*`
/// directory ever leaks (audit Finding #5).
pub(crate) struct ScopedOracleSpec {
    pub(crate) spec: OracleSpec,
    parent: std::path::PathBuf,
}

impl Drop for ScopedOracleSpec {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.parent);
    }
}

/// Create a fresh private `0o700` directory under `std::env::temp_dir()`.
fn create_private_parent(role: &str) -> Result<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let base = std::env::temp_dir();
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = base.join(format!(
            "selfplay-priv-{role}-{pid}-{nanos:x}-{seq}-{attempt}"
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::Io(e)),
        }
    }
    Err(Error::Validation(
        "failed to create private self-play temp directory after 64 attempts".to_string(),
    ))
}

/// The oracle spec of one process. Uses a private `0o700` parent directory created atomically
/// and removed on drop so the work directory path is unpredictable and never leaks.
pub(crate) fn oracle_spec(role: &str) -> Result<ScopedOracleSpec> {
    let image = std::env::var(IMAGE_ENV).map_err(|_| refuse(format!("{IMAGE_ENV} is not set")))?;
    let parent = create_private_parent(role)?;
    let work_dir = parent.join("work").to_string_lossy().into_owned();
    Ok(ScopedOracleSpec {
        spec: OracleSpec {
            image,
            work_dir,
            timeout_secs: 10,
            memory_mb: 256,
            pids_limit: 64,
            include_zsh: false,
        },
        parent,
    })
}

/// Check the runtime and the image before anything is read or written.
fn checked_environment<'a>(spec: &'a OracleSpec) -> Result<Environment<'a>> {
    let env = Environment::new(spec, &SystemLookup, &ProductionRunner);
    preflight(&env).map_err(refuse)?;
    Ok(env)
}

/// `bashrs lint` as the loop's findings: the rule code and whether it is an error.
pub(crate) fn findings(script: &str) -> Vec<LintFinding> {
    lint_shell(script)
        .diagnostics
        .iter()
        .map(|d| LintFinding {
            code: d.code.clone(),
            severity: if matches!(d.severity, Severity::Error) {
                RewardSeverity::Error
            } else {
                RewardSeverity::Other
            },
        })
        .collect()
}

/// Extract a here-document delimiter if `line` opens one (`<<DELIM` or `<<-DELIM`).
fn heredoc_delimiter(line: &str) -> Option<(String, bool)> {
    let (_, after) = line.split_once("<<")?;
    if after.starts_with('<') {
        return None; // here-string `<<<`
    }
    let (strip_tabs, rest) = match after.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, after),
    };
    let rest = rest.trim_start_matches([' ', '\t']);
    let tok = rest.split([' ', '\t', ';', '|', '&', ')', '\n']).next()?;
    let delim = tok.trim_matches(['\'', '"', '\\']);
    if delim.is_empty() {
        None
    } else {
        Some((delim.to_string(), strip_tabs))
    }
}

fn strip_comment_lines(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut in_heredoc: Option<(String, bool)> = None;
    for (i, line) in script.split_inclusive('\n').enumerate() {
        if let Some((ref delim, strip_tabs)) = in_heredoc {
            out.push_str(line);
            let trimmed = line.trim_end_matches('\n');
            let cmp = if strip_tabs {
                trimmed.trim_start_matches('\t')
            } else {
                trimmed
            };
            if cmp == delim {
                in_heredoc = None;
            }
            continue;
        }
        let is_comment = !(i == 0 && line.starts_with("#!")) && line.trim_start().starts_with('#');
        if !is_comment {
            out.push_str(line);
            in_heredoc = heredoc_delimiter(line);
        }
    }
    out
}

fn trim_trailing_space(script: &str) -> String {
    let mut out = String::with_capacity(script.len());
    let mut in_heredoc: Option<(String, bool)> = None;
    for line in script.split_inclusive('\n') {
        if let Some((ref delim, strip_tabs)) = in_heredoc {
            out.push_str(line);
            let trimmed = line.trim_end_matches('\n');
            let cmp = if strip_tabs {
                trimmed.trim_start_matches('\t')
            } else {
                trimmed
            };
            if cmp == delim {
                in_heredoc = None;
            }
            continue;
        }
        match line.strip_suffix('\n') {
            Some(body) => {
                out.push_str(body.trim_end_matches([' ', '\t']));
                out.push('\n');
            }
            None => out.push_str(line.trim_end_matches([' ', '\t'])),
        }
        in_heredoc = heredoc_delimiter(line);
    }
    out
}

fn collapse_blank_lines(script: &str) -> String {
    let mut out = String::new();
    let mut blank = false;
    let mut in_heredoc: Option<(String, bool)> = None;
    for line in script.split_inclusive('\n') {
        if let Some((ref delim, strip_tabs)) = in_heredoc {
            out.push_str(line);
            blank = false;
            let trimmed = line.trim_end_matches('\n');
            let cmp = if strip_tabs {
                trimmed.trim_start_matches('\t')
            } else {
                trimmed
            };
            if cmp == delim {
                in_heredoc = None;
            }
            continue;
        }
        let is_blank = line.trim().is_empty();
        if !(is_blank && blank) {
            out.push_str(line);
        }
        blank = is_blank;
        in_heredoc = heredoc_delimiter(line);
    }
    out
}

/// The eight arms of the student: the subsets of three text passes, chosen by the bits of `arm`
/// (1 strips comment lines, 2 trims trailing blanks, 4 collapses blank-line runs). Arm 0 is the
/// identity. A pass that changes what a script does is caught by the oracle, not here.
pub(crate) fn rewrite(script: &str, arm: usize) -> String {
    let mut text = script.to_string();
    if arm & 1 != 0 {
        text = strip_comment_lines(&text);
    }
    if arm & 2 != 0 {
        text = trim_trailing_space(&text);
    }
    if arm & 4 != 0 {
        text = collapse_blank_lines(&text);
    }
    text
}

fn report(role: &str, outcome: &Outcome) {
    let head = outcome.heads.last().map_or_else(String::new, |h| {
        h.iter().map(|b| format!("{b:02x}")).collect::<String>()
    });
    eprintln!(
        "self-play {role}: {} rounds, chain head {head}",
        outcome.run.rounds.len()
    );
}

fn loop_error(error: LoopError) -> Error {
    Error::Validation(format!("self-play: {error}"))
}

fn teacher(seed: u64, rounds: usize) -> Result<()> {
    let tasks = training_tasks(seed, rounds).map_err(loop_error)?;
    let scoped = oracle_spec("teacher")?;
    let env = checked_environment(&scoped.spec)?;
    let session = TeacherSession {
        hello: hello_of(&BanditPolicy::new(seed)),
        run_seed: seed,
        tasks: &tasks,
    };
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let outcome = run_teacher_session(
        &mut stdin.lock(),
        &mut stdout.lock(),
        &env,
        &findings,
        &session,
    )
    .map_err(loop_error)?;
    report("teacher", &outcome);
    Ok(())
}

fn student(seed: u64) -> Result<()> {
    let scoped = oracle_spec("student")?;
    let env = checked_environment(&scoped.spec)?;
    let policy = BanditPolicy::new(seed);
    let hello = hello_of(&policy);
    let mut state = StudentState::new(policy);
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let mut out = stdout.lock();
    let outcome = run_student_session(
        &mut stdin.lock(),
        &mut out,
        &env,
        &rewrite,
        &mut state,
        &hello,
    )
    .map_err(loop_error)?;
    out.flush().map_err(Error::Io)?;
    report("student", &outcome);
    Ok(())
}

/// Start a teacher and a student of this binary and wire their pipes to each other.
fn run(rounds: usize, seed: u64) -> Result<()> {
    if rounds > MAX_TRAINING_TASKS {
        return Err(loop_error(LoopError::TooManyTasks {
            requested: rounds,
            max: MAX_TRAINING_TASKS,
        }));
    }
    let scoped = oracle_spec("run")?;
    checked_environment(&scoped.spec)?;
    let exe = std::env::current_exe().map_err(Error::Io)?;
    let (seed_text, rounds_text) = (seed.to_string(), rounds.to_string());
    let mut teacher = Command::new(&exe)
        .args([
            "self-play",
            "teacher",
            "--seed",
            &seed_text,
            "--rounds",
            &rounds_text,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(Error::Io)?;
    let teacher_out = teacher
        .stdout
        .take()
        .ok_or_else(|| Error::Internal("teacher stdout is not piped".to_string()))?;
    let mut student = Command::new(&exe)
        .args(["self-play", "student", "--seed", &seed_text])
        .stdin(Stdio::from(teacher_out))
        .stdout(Stdio::piped())
        .spawn()
        .map_err(Error::Io)?;
    let (mut from_student, mut to_teacher) = student
        .stdout
        .take()
        .zip(teacher.stdin.take())
        .ok_or_else(|| Error::Internal("a pipe is missing".to_string()))?;
    let pump = std::thread::spawn(move || std::io::copy(&mut from_student, &mut to_teacher));
    let (teacher_status, student_status) = (teacher.wait(), student.wait());
    let _ = pump.join();
    let (teacher_status, student_status) = (
        teacher_status.map_err(Error::Io)?,
        student_status.map_err(Error::Io)?,
    );
    if teacher_status.success() && student_status.success() {
        Ok(())
    } else {
        Err(Error::Validation(format!(
            "self-play run failed: teacher {teacher_status}, student {student_status}"
        )))
    }
}

/// Handle `bashrs self-play ...`.
///
/// # Errors
/// A missing runtime or image, a protocol refusal, an oracle failure or a failed child.
pub(crate) fn handle_self_play_command(command: SelfPlayCommands) -> Result<()> {
    match command {
        SelfPlayCommands::Teacher { seed, rounds } => teacher(seed, rounds),
        SelfPlayCommands::Student { seed } => student(seed),
        SelfPlayCommands::Run { rounds, seed } => run(rounds, seed),
    }
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn rewrite_arm_zero_is_the_identity_and_every_arm_is_deterministic() {
        let script = "#!/bin/sh\n# note\necho a  \n\n\n\necho b\n";
        assert_eq!(rewrite(script, 0), script);
        for arm in 0..8 {
            assert_eq!(rewrite(script, arm), rewrite(script, arm));
        }
    }

    #[test]
    fn rewrite_passes_keep_the_shebang_and_do_each_one_thing() {
        let script = "#!/bin/sh\n# note\necho a  \n\n\n\necho b\n";
        assert_eq!(rewrite(script, 1), "#!/bin/sh\necho a  \n\n\n\necho b\n");
        assert_eq!(
            rewrite(script, 2),
            "#!/bin/sh\n# note\necho a\n\n\n\necho b\n"
        );
        assert_eq!(
            rewrite(script, 4),
            "#!/bin/sh\n# note\necho a  \n\necho b\n"
        );
        assert_eq!(rewrite(script, 7), "#!/bin/sh\necho a\n\necho b\n");
    }

    #[test]
    fn test_1314_rounds_above_max_is_refused_before_preflight() {
        let err = super::run(super::MAX_TRAINING_TASKS + 1, 42).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("exceeds the limit"), "{msg}");
        let err = super::teacher(42, super::MAX_TRAINING_TASKS + 1).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("exceeds the limit"), "{msg}");
    }
}
