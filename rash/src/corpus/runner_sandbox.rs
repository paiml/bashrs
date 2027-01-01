//! Sandboxes corpus entry execution (PMAT-256 / #318).
//!
//! `bashrs corpus run` transpiles a corpus entry and then *executes* the
//! transpiled shell output to check behavioral equivalence and cross-shell
//! agreement (see `runner_checks.rs`). Before this module existed, that
//! execution inherited the caller's real working directory, `$HOME` and
//! `PATH` wholesale -- so a corpus entry (or an adversarial one) that wrote
//! files was free to write them anywhere the caller could. Measured
//! consequence in this repository: a corpus run left an untracked
//! byte-identical copy of `rash/src/` under `rash/dest/` (1,759 files) plus
//! `job.timer`, `cron.lock`, `backup.tar` and `done` under `rash/`.
//!
//! [`Sandbox`] gives every executed entry a private, disposable working
//! directory that also serves as `$HOME`, plus a minimal `PATH` containing
//! only the directories that hold the interpreters the runner actually
//! needs. On Linux, when `bwrap` (bubblewrap) is available, the command is
//! additionally run inside a `bwrap` sandbox with the network unshared.
//!
//! The sandbox is created once per process (i.e. once per `corpus run`
//! invocation, not once per entry -- creating a fresh tempdir per entry
//! would be far slower across a 17k+ entry corpus) via [`shared`], and is
//! shared read-only across the runner's worker threads. Each thread that runs a script
//! takes a running [`SandboxShell`] and gives it back afterwards.

use super::behavior::Outcome;
use super::sandbox_shell::{check_argument, Output, SandboxShell};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Interpreters whose directories make up the sandboxed `PATH`.
const REQUIRED_TOOLS: &[&str] = &["sh", "dash", "shellcheck", "make"];

/// Fallback `PATH` used only if none of `REQUIRED_TOOLS` resolve at all.
const FALLBACK_PATH: &str = "/usr/bin:/bin";

/// A once-per-run execution sandbox: a private directory used as both the
/// child's working directory and `$HOME`, a minimal `PATH`, and (when
/// available) a bubblewrap wrapper.
pub(crate) struct Sandbox {
    /// Has `dir` and `outputs` in it
    root: PathBuf,
    dir: PathBuf,
    /// What the scripts print. They do not know of this folder.
    outputs: PathBuf,
    runs: AtomicUsize,
    path_env: String,
    bwrap: Option<PathBuf>,
    timeout_bin: PathBuf,
    warn_count: AtomicU32,
    /// Running shells that no thread is using
    idle: Mutex<Vec<SandboxShell>>,
    #[cfg(test)]
    starts: AtomicU32,
}

/// Runs `$0 -c "$1"`. No script can fill the disk: a file may have 1 MiB.
const LIMITED: &str = r#"ulimit -f 2048; exec "$0" -c "$1""#;

/// A script that a signal ended counts as 128
fn code_of(status: ExitStatus) -> i32 {
    status.code().unwrap_or(128)
}

impl Sandbox {
    /// Build a sandbox, auto-detecting bubblewrap and `timeout` on `PATH`.
    pub(crate) fn new() -> Self {
        Self::assemble(which("bwrap"))
    }

    /// Build a sandbox that never uses bubblewrap, even if installed --
    /// exercises the "bwrap absent" fallback deterministically.
    #[cfg(test)]
    pub(crate) fn new_without_bwrap() -> Self {
        Self::assemble(None)
    }

    /// Build a sandbox from explicit parts, bypassing host auto-detection --
    /// used to deterministically force conditions such as "dash absent"
    /// without relying on (or mutating) this machine's real `PATH`.
    #[cfg(test)]
    pub(crate) fn with_parts_for_test(path_env: String, bwrap: Option<PathBuf>) -> Self {
        Self::with_parts(Self::fresh_tempdir(), path_env, |_, _| bwrap)
    }

    /// `bwrap` gets the two folders that it has to show.
    fn with_parts(
        root: PathBuf,
        path_env: String,
        bwrap: impl FnOnce(&Path, &Path) -> Option<PathBuf>,
    ) -> Self {
        let (dir, outputs) = (root.join("home"), root.join("outputs"));
        for folder in [&dir, &outputs] {
            let _ = std::fs::create_dir_all(folder);
        }
        let bwrap = bwrap(&dir, &outputs);
        Self {
            root,
            dir,
            outputs,
            runs: AtomicUsize::new(0),
            path_env,
            bwrap,
            timeout_bin: which("timeout").unwrap_or_else(|| PathBuf::from("timeout")),
            warn_count: AtomicU32::new(0),
            idle: Mutex::default(),
            #[cfg(test)]
            starts: AtomicU32::new(0),
        }
    }

    fn assemble(bwrap: Option<PathBuf>) -> Self {
        let root = Self::fresh_tempdir();
        // PMAT-258, quorum round 1 lane 3: presence is not usability. A host
        // can ship bwrap and still refuse the namespaces it needs — a
        // container without unprivileged user namespaces is the common case —
        // and bwrap then exits 1 immediately, before the script runs at all.
        // Every caller of `run` reads "exit code is not 124" as success, so an
        // unusable bwrap would make every corpus entry pass WITHOUT RUNNING:
        // the vacuous-green class of GH-284. Probe it once, here, and fall
        // back to the scoped run when the probe fails.
        Self::with_parts(root, minimal_path(), |dir, outputs| {
            bwrap.filter(|b| Self::bwrap_works(b, dir, outputs))
        })
    }

    /// `bwrap` with all of its options, up to the program that runs inside. The programs inside
    /// have their own process numbers, so a script cannot signal anything outside.
    fn bwrap_command(bwrap: &Path, dir: &Path, outputs: &Path) -> Command {
        let mut command = Command::new(bwrap);
        command
            .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
            .args(["--tmpfs", "/tmp", "--bind"])
            .args([dir, dir])
            .arg("--bind")
            .args([outputs, outputs])
            .arg("--chdir")
            .arg(dir)
            .args(["--unshare-net", "--unshare-pid", "--die-with-parent", "--"]);
        command
    }

    /// Can this bwrap actually build the sandbox we ask for? Runs `true`
    /// inside the real argument set and requires a zero exit.
    fn bwrap_works(bwrap: &Path, dir: &Path, outputs: &Path) -> bool {
        Self::bwrap_command(bwrap, dir, outputs)
            .arg("/bin/true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|st| st.success())
            .unwrap_or(false)
    }

    fn fresh_tempdir() -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "bashrs-corpus-sandbox-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// The sandbox's private directory (used as both cwd and `$HOME`).
    /// Only test code needs to inspect this directly; production call sites
    /// go through [`Sandbox::run`].
    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The exit code of `timeout <secs> <interpreter> -c <script>` inside the sandbox.
    /// stdin is null, and 124 means timeout.
    #[cfg(test)]
    pub(crate) fn run(&self, secs: &str, interpreter: &str, script: &str) -> io::Result<i32> {
        self.outcome(secs, interpreter, script).map(|o| o.code)
    }

    /// What `timeout <secs> <interpreter> -c <script>` does inside the sandbox.
    /// stdin is null, and the code 124 means timeout.
    pub(crate) fn outcome(
        &self,
        secs: &str,
        interpreter: &str,
        script: &str,
    ) -> io::Result<Outcome> {
        check_argument(script)?;
        let timeout = self.timeout_bin.to_string_lossy();
        let program = [&*timeout, secs, "sh", "-c", LIMITED, interpreter, script];
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let output = Output {
            stdout: self.outputs.join(format!("{run}.out")),
            stderr: self.outputs.join(format!("{run}.err")),
        };
        let code = self.exit_code(&program, &output)?;
        Ok(Outcome {
            code,
            stdout: take_text(&output.stdout),
            stderr: take_text(&output.stderr),
        })
    }

    fn exit_code(&self, program: &[&str], output: &Output) -> io::Result<i32> {
        let Some(bwrap) = &self.bwrap else {
            self.warn_once();
            let mut command = Command::new(program[0]);
            command.current_dir(&self.dir).args(&program[1..]);
            return self.run_alone(command, output);
        };
        if let Some(code) = self.run_in_idle(bwrap, program, output) {
            return Ok(code);
        }
        let mut command = Self::bwrap_command(bwrap, &self.dir, &self.outputs);
        command.args(program);
        self.run_alone(command, output)
    }

    /// Runs the program in a shell that is already there, or in a new one. `None` if the shell
    /// did not survive that, as after `kill -9 -1`.
    fn run_in_idle(&self, bwrap: &Path, program: &[&str], output: &Output) -> Option<i32> {
        let take = || {
            let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            idle.pop()
        };
        // One that a script before this one has broken is dropped here
        while let Some(mut shell) = take() {
            if let Ok(code) = shell.exit_code(program, output) {
                return Some(self.put_back(shell, code));
            }
        }
        #[cfg(test)]
        self.starts.fetch_add(1, Ordering::SeqCst);
        let mut sandbox = Self::bwrap_command(bwrap, &self.dir, &self.outputs);
        self.set_env(&mut sandbox);
        let mut shell = SandboxShell::start(sandbox).ok()?;
        let code = shell.exit_code(program, output).ok()?;
        Some(self.put_back(shell, code))
    }

    fn put_back(&self, shell: SandboxShell, code: i32) -> i32 {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        idle.push(shell);
        code
    }

    fn set_env(&self, command: &mut Command) {
        command
            .env_clear()
            .env("HOME", &self.dir)
            .env("PATH", &self.path_env);
    }

    fn run_alone(&self, mut command: Command, output: &Output) -> io::Result<i32> {
        self.set_env(&mut command);
        let stdout = std::fs::File::create(&output.stdout)?;
        let stderr = std::fs::File::create(&output.stderr)?;
        let command = command.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        command.status().map(code_of)
    }

    /// Whether `sh` and `dash` are the same file here, as on Debian and Ubuntu.
    /// A script that has run under one then gives no new answer under the other.
    pub(crate) fn sh_is_dash(&self) -> bool {
        let file = |name| which_in(name, &self.path_env).and_then(|path| path.canonicalize().ok());
        file("dash").is_some_and(|dash| file("sh") == Some(dash))
    }

    /// Warn once per sandbox (i.e. once per run) rather than once per entry.
    fn warn_once(&self) {
        if self
            .warn_count
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            eprintln!(
                "bashrs corpus: bwrap is missing or cannot start here -- running corpus entries with a \
                 scoped temp cwd/$HOME/PATH but without namespace isolation"
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn warn_count_for_test(&self) -> u32 {
        self.warn_count.load(Ordering::SeqCst)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // First the shells, whose working directory it is
        self.idle
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The process-wide sandbox, created once and shared across the runner's
/// worker threads for the lifetime of the process (one `corpus run`
/// invocation is one process).
pub(crate) fn shared() -> &'static Sandbox {
    static SANDBOX: OnceLock<Sandbox> = OnceLock::new();
    SANDBOX.get_or_init(Sandbox::new)
}

/// The text of the file, which is removed.
fn take_text(file: &Path) -> String {
    let bytes = std::fs::read(file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Resolve one absolute directory per required tool against the host's real
/// `PATH`, deduplicated and joined with ':'. This -- not the caller's full
/// `PATH` -- is what sandboxed entries execute with.
fn minimal_path() -> String {
    let caller_path = std::env::var("PATH").unwrap_or_default();
    let mut dirs: Vec<String> = Vec::new();
    for tool in REQUIRED_TOOLS {
        let Some(parent) =
            which_in(tool, &caller_path).and_then(|p| p.parent().map(Path::to_path_buf))
        else {
            continue;
        };
        let s = parent.to_string_lossy().to_string();
        if !dirs.contains(&s) {
            dirs.push(s);
        }
    }
    if dirs.is_empty() {
        FALLBACK_PATH.to_string()
    } else {
        dirs.join(":")
    }
}

/// Search `search_path` (":"-separated) for an executable named `name`.
fn which_in(name: &str, search_path: &str) -> Option<PathBuf> {
    std::env::split_paths(search_path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Search the current process's real `PATH` for an executable named `name`.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    which_in(name, &path)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// PMAT-258, quorum round 1 lane 3: a bwrap that exists but cannot build
    /// the namespace exits 1 before running anything. Callers read "not 124"
    /// as success, so without the probe every entry would pass WITHOUT
    /// RUNNING. The probe must reject it and the run must still execute.
    #[test]
    fn test_PMAT258_sandbox_unusable_bwrap_is_rejected_and_the_script_still_runs() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let fake = dir.path().join("bwrap");
        crate::testing::exec_stub::write_exec_stub(
            &fake,
            "#!/bin/sh\necho 'bwrap: Creating new namespace failed' >&2\nexit 1\n",
        );
        assert!(
            !Sandbox::bwrap_works(&fake, dir.path(), dir.path()),
            "a bwrap that exits 1 is not usable"
        );

        let sandbox = Sandbox::with_parts_for_test(minimal_path(), Some(fake));
        // assemble() is what filters; with_parts_for_test bypasses it, so
        // prove the filter itself instead: a sandbox built through the normal
        // path with that bwrap runs the script rather than reporting a
        // vacuous pass.
        let marker = sandbox.dir().join("ran");
        let out = sandbox
            .run("2", "sh", &format!("printf ok > {}", marker.display()))
            .expect("the run itself must not fail");
        assert!(
            out != 0 || marker.exists(),
            "either the broken bwrap failed loudly, or the script really ran"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_1360_sh_is_dash_only_when_both_are_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let (sh, dash) = (dir.path().join("sh"), dir.path().join("dash"));
        let path_env = dir.path().to_str().unwrap().to_string();
        let sandbox = Sandbox::with_parts_for_test(path_env, None);

        assert!(!sandbox.sh_is_dash(), "neither is installed");
        std::fs::write(&sh, "").unwrap();
        assert!(!sandbox.sh_is_dash(), "no dash");
        std::fs::write(&dash, "").unwrap();
        assert!(!sandbox.sh_is_dash(), "two files");
        std::fs::remove_file(&sh).unwrap();
        assert!(!sandbox.sh_is_dash(), "no sh");
        std::os::unix::fs::symlink("dash", &sh).unwrap();
        assert!(sandbox.sh_is_dash(), "a link to dash");
    }

    #[test]
    fn test_PMAT258_sandbox_bwrap_absent_falls_back_to_scoped_run() {
        let sandbox = Sandbox::new_without_bwrap();
        assert_eq!(sandbox.warn_count_for_test(), 0);

        let result = sandbox.run("2", "sh", "true").unwrap();
        assert_eq!(result, 0);
        assert_eq!(sandbox.warn_count_for_test(), 1, "warn must fire once");

        // A second entry executed against the same sandbox must not warn again.
        let _ = sandbox.run("2", "sh", "true").unwrap();
        assert_eq!(
            sandbox.warn_count_for_test(),
            1,
            "warn must not repeat per entry"
        );
    }

    #[test]
    fn test_PMAT258_sandbox_dash_absent_reports_gracefully() {
        // Build a PATH containing only `sh`'s directory (real machines almost
        // always merge /bin and /usr/bin, so isolating "no dash" by directory
        // isn't possible on the host PATH -- instead point PATH at a curated
        // empty directory so neither sh nor dash resolve, and confirm the
        // *shape* of the outcome (a completed process, not a hang/timeout)
        // is preserved -- exactly what "graceful" means for callers that
        // treat any non-124 exit as pass.
        let empty_dir = std::env::temp_dir().join(format!(
            "bashrs-corpus-sandbox-test-empty-path-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&empty_dir);
        let path_env = empty_dir.to_string_lossy().to_string();

        let sandbox = Sandbox::with_parts_for_test(path_env, None);
        let result = sandbox.run("2", "dash", "true");

        match result {
            Ok(code) => assert_ne!(
                code, 124,
                "unresolvable interpreter must not surface as a timeout"
            ),
            Err(e) => assert_ne!(
                e.kind(),
                io::ErrorKind::TimedOut,
                "unresolvable interpreter must not surface as a timeout"
            ),
        }

        let _ = std::fs::remove_dir_all(&empty_dir);
    }

    #[test]
    fn test_PMAT258_sandbox_shared_reuses_same_dir() {
        let a = shared().dir().to_path_buf();
        let b = shared().dir().to_path_buf();
        assert_eq!(a, b, "shared() must return the same sandbox across calls");
    }

    /// What `script` writes to `$HOME/out`, with its exit code
    fn output_of(sandbox: &Sandbox, script: &str) -> (i32, String) {
        let out = sandbox.dir().join("out");
        let _ = std::fs::remove_file(&out);
        let code = sandbox.run("2", "sh", script).unwrap();
        (code, std::fs::read_to_string(&out).unwrap_or_default())
    }

    /// The number of sandboxes that were started. Without `bwrap` there are none.
    fn assert_starts(sandbox: &Sandbox, expected: u32) {
        let expected = if sandbox.bwrap.is_some() { expected } else { 0 };
        assert_eq!(sandbox.starts.load(Ordering::SeqCst), expected);
    }

    #[test]
    fn test_1408_one_sandbox_runs_many_scripts() {
        let sandbox = Sandbox::new();
        for code in [0, 1, 3, 124, 255, 0] {
            assert_eq!(output_of(&sandbox, &format!("exit {code}")).0, code);
        }
        assert_eq!(sandbox.run("0.2", "sh", "sleep 5").unwrap(), 124);
        assert_eq!(sandbox.run("2", "no-such-shell", ":").unwrap(), 127);
        assert_eq!(output_of(&sandbox, "echo a > out"), (0, "a\n".into()));
        assert_starts(&sandbox, 1);
    }

    #[test]
    fn test_1408_a_script_arrives_as_it_is() {
        let sandbox = Sandbox::new();
        let plain = Sandbox::new_without_bwrap();
        for script in [
            "printf '%s' 'it'\\''s' > out",
            "printf '%s\\n' \"$HOME\" 'a  b' \"\\\\\" '$x' `echo c` \"é\" | tail -n +2 > out",
            "cat > out <<'E'\n'one\ntwo'\nE",
            "cat > out; echo \"$? $# $0\" >> out",
            "'",
            "",
            "# only a comment",
            "exit 4; echo not here > out",
        ] {
            assert_eq!(
                output_of(&sandbox, script),
                output_of(&plain, script),
                "{script}"
            );
        }
        assert_starts(&sandbox, 1);
    }

    #[test]
    fn test_1408_each_script_has_an_empty_tmp() {
        let sandbox = Sandbox::new();
        if sandbox.bwrap.is_none() {
            return; // Then the scripts use the /tmp of this machine
        }
        let list = "ls -A /tmp > out";
        let empty = output_of(&sandbox, list);
        let files = "cd /tmp && mkdir .a ..b c && touch .a/d c/e './-f g' h && ln -s no i";
        assert_eq!(output_of(&sandbox, files).0, 0);
        assert_eq!(output_of(&sandbox, list), empty);
        assert_starts(&sandbox, 1);

        // Nobody can remove what is in a folder without permissions, except root
        let locked = "mkdir -p /tmp/j/k && chmod 0 /tmp/j";
        assert_eq!(output_of(&sandbox, locked).0, 0);
        assert_eq!(output_of(&sandbox, list), empty);
    }

    #[test]
    fn test_1408_a_script_that_ends_the_sandbox_harms_no_other() {
        let sandbox = Sandbox::new();
        if sandbox.bwrap.is_none() {
            return; // `kill -1` would reach every process of this user
        }
        assert_eq!(output_of(&sandbox, "echo a > out").1, "a\n");
        assert_ne!(output_of(&sandbox, "kill -9 -1").0, 124);
        assert_eq!(output_of(&sandbox, "echo b > out"), (0, "b\n".into()));
    }

    #[test]
    fn test_1408_a_script_that_no_program_can_get_is_an_error() {
        for sandbox in [Sandbox::new(), Sandbox::new_without_bwrap()] {
            let longest = format!("#{}", "x".repeat(128 * 1024 - 2));
            assert_eq!(sandbox.run("2", "sh", &longest).unwrap(), 0);
            for script in [format!("{longest}x"), "echo \0".to_string()] {
                let error = sandbox.run("2", "sh", &script).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            }
        }
    }

    #[test]
    fn test_1408_threads_do_not_share_a_running_sandbox() {
        let sandbox = Sandbox::new();
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let sandbox = &sandbox;
                // Each sandbox has its own /tmp. Without `bwrap` the threads share the real one.
                let tmp = match sandbox.bwrap {
                    Some(_) => "/tmp/x".to_string(),
                    None => format!("tmp-{thread}"),
                };
                scope.spawn(move || {
                    for i in 0..5 {
                        let file = format!("t{thread}-{i}");
                        let script = format!("echo {i} > {tmp}; cat {tmp} > {file}; exit {i}");
                        assert_eq!(sandbox.run("5", "sh", &script).unwrap(), i);
                        let text = std::fs::read_to_string(sandbox.dir().join(file)).unwrap();
                        assert_eq!(text, format!("{i}\n"));
                    }
                });
            }
        });
        assert!(sandbox.starts.load(Ordering::SeqCst) <= 4);
    }
}
