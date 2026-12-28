//! A sandbox that stays open and runs one script after another (#1408).
//!
//! Starting `bwrap` takes about 35 ms, and the kernel starts them one after the other however many
//! threads ask. The 17,000 scripts of a corpus run waited 27 minutes for that. A [`SandboxShell`]
//! is one `bwrap` with an `sh` that reads commands: one command for each script.

use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Linux refuses a single argument of this many bytes, with the zero at its end.
const MAX_ARGUMENT: usize = 128 * 1024;

/// Removes what a script left in `/tmp`, except the folder that has `$HOME` in it. The shell ends
/// where something cannot be removed, so no later script sees it.
const EMPTY_TMP: &str = r#"for f in /tmp/* /tmp/.[!.]* /tmp/..?*; do
case $HOME/ in "$f"/*) continue ;; esac
[ -e "$f" ] || [ -L "$f" ] || continue
rm -rf "$f" 2>/dev/null || exit
done"#;

pub(crate) struct SandboxShell {
    shell: Child,
    commands: ChildStdin,
    codes: BufReader<ChildStdout>,
}

/// Where the output of a script goes. A pipe would stay open for a process that it leaves behind.
pub(crate) struct Output {
    pub(crate) stdout: PathBuf,
    pub(crate) stderr: PathBuf,
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

impl SandboxShell {
    /// Starts the shell. `sandbox` has everything up to the program that runs inside.
    pub(crate) fn start(mut sandbox: Command) -> io::Result<Self> {
        let mut shell = sandbox
            .arg("sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let pipes = shell.stdin.take().zip(shell.stdout.take());
        let (commands, codes) = pipes.ok_or(io::ErrorKind::BrokenPipe)?;
        Ok(Self {
            shell,
            commands,
            codes: BufReader::new(codes),
        })
    }

    /// The exit code of `program args…`, run without input. Its output goes to the two files. An
    /// error means that the shell is gone, and that nothing is known about the program.
    pub(crate) fn exit_code(&mut self, program: &[&str], output: &Output) -> io::Result<i32> {
        let words: Vec<String> = program.iter().map(|word| quoted(word)).collect();
        let command = words.join(" ");
        writeln!(
            self.commands,
            "{command} </dev/null >{} 2>{}; echo $?\n{EMPTY_TMP}",
            quoted(&output.stdout.to_string_lossy()),
            quoted(&output.stderr.to_string_lossy()),
        )?;
        let mut code = String::new();
        self.codes.read_line(&mut code)?;
        code.trim_end()
            .parse()
            .map_err(|_| io::ErrorKind::UnexpectedEof.into())
    }
}

impl Drop for SandboxShell {
    fn drop(&mut self) {
        let _ = self.shell.kill();
        let _ = self.shell.wait();
    }
}

/// `Command` reports these two before it starts a program. `sh` would run the program without the
/// text after a zero, or give the exit code 126.
pub(crate) fn check_argument(text: &str) -> io::Result<()> {
    if text.contains('\0') || text.len() >= MAX_ARGUMENT {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}
