//! RA-2 (#850, first slice): labels how an original script and its purified output differ.
//!
//! Each run is observed as stdout, exit code and files written. Any difference between the
//! original and the purified run is a finding, so an equivalence run that sees one fails.

/// What one run of a script produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub stdout: String,
    pub exit_code: i32,
    /// Files written, as (path, content), in any order.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Labels for every way the purified run differs from the original, in the order
/// stdout, exit code, files written. An empty result means the runs are equivalent.
pub fn equivalence_findings(original: &Observed, purified: &Observed) -> Vec<&'static str> {
    let mut findings = Vec::new();
    if original.stdout != purified.stdout {
        findings.push("stdout differs");
    }
    if original.exit_code != purified.exit_code {
        findings.push("exit code differs");
    }
    if !same_files(&original.files, &purified.files) {
        findings.push("files written differ");
    }
    findings
}

/// Reads every regular file under `root`, recursively, as (relative path with `/`
/// separators, bytes), sorted by path so two runs compare deterministically.
pub fn collect_files(root: &std::path::Path) -> std::io::Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    collect_into(root, root, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Symbolic links are skipped, never followed, so a link cannot pull in files from outside `root`.
fn collect_into(
    root: &std::path::Path,
    dir: &std::path::Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_into(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel, std::fs::read(&path)?));
        }
    }
    Ok(())
}

fn same_files(a: &[(String, Vec<u8>)], b: &[(String, Vec<u8>)]) -> bool {
    let mut a: Vec<&(String, Vec<u8>)> = a.iter().collect();
    let mut b: Vec<&(String, Vec<u8>)> = b.iter().collect();
    a.sort();
    b.sort();
    a == b
}

/// RAII guard for a per-run private scratch directory (`HOME` and `TMPDIR`).
struct ScratchGuard(std::path::PathBuf);

impl ScratchGuard {
    fn new() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..64 {
            let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = base.join(format!("bashrs-ra2-{pid}-{seq}"));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not create unique RA-2 scratch directory",
        ))
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run the original and the purified script, each in its own distinct directory, and return the
/// equivalence findings for the pair. Refuses equal canonical directories so run A cannot leak
/// files into run B.
pub fn equivalence_run(
    original: &str,
    purified: &str,
    dir_a: &std::path::Path,
    dir_b: &std::path::Path,
) -> std::io::Result<Vec<&'static str>> {
    if std::fs::canonicalize(dir_a)? == std::fs::canonicalize(dir_b)? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "equivalence_run requires two distinct workdirs",
        ));
    }
    let a = observe_script(original, dir_a)?;
    let b = observe_script(purified, dir_b)?;
    Ok(equivalence_findings(&a, &b))
}

/// Run `script` with `sh -c` in `workdir`, with a cleared environment apart from fixed
/// `PATH=/usr/bin:/bin`, `LC_ALL=C`, `TZ=UTC`, and per-run private `HOME`/`TMPDIR` scratch
/// directories removed on return. Observes stdout, exit code, and files under `workdir`.
/// A signal death reports exit code -1.
pub fn observe_script(script: &str, workdir: &std::path::Path) -> std::io::Result<Observed> {
    let scratch = ScratchGuard::new()?;
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(workdir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .env("HOME", &scratch.0)
        .env("TMPDIR", &scratch.0)
        .output()?;
    Ok(Observed {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        exit_code: out.status.code().unwrap_or(-1),
        files: collect_files(workdir)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ra2_observe_script_captures_files_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let obs = observe_script("echo hi > out.txt; mkdir d; echo x > d/n.txt", dir.path())
            .expect("observe");
        assert_eq!(obs.exit_code, 0);
        let paths: Vec<&str> = obs.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, vec!["d/n.txt", "out.txt"]);
        assert_eq!(obs.files[1].1, b"hi\n".to_vec());
    }

    #[test]
    fn test_ra2_collect_files_nested_sorted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("b.txt"), b"two").expect("write b");
        std::fs::create_dir(root.join("sub")).expect("mkdir");
        std::fs::write(root.join("sub").join("a.txt"), b"one").expect("write a");
        std::fs::write(root.join("0.txt"), b"zero").expect("write 0");

        let files = collect_files(root).expect("collect");
        let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, vec!["0.txt", "b.txt", "sub/a.txt"]);
        assert_eq!(files[2].1, b"one".to_vec());
    }

    #[test]
    fn test_ra2_collect_files_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(collect_files(dir.path()).expect("collect").is_empty());
    }

    #[test]
    fn test_ra2_collect_files_missing_is_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(collect_files(&dir.path().join("absent")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_outside_root_is_not_walked() {
        let base = tempfile::tempdir().expect("tempdir");
        let root = base.path().join("root");
        let outside = base.path().join("outside");
        std::fs::create_dir(&root).expect("mkdir root");
        std::fs::create_dir(&outside).expect("mkdir outside");
        std::fs::write(root.join("a.txt"), b"one").expect("write a");
        std::fs::write(outside.join("secret.txt"), b"secret").expect("write secret");
        std::os::unix::fs::symlink(&outside, root.join("out")).expect("symlink");

        let files = collect_files(&root).expect("collect");
        assert!(files.iter().all(|(p, _)| !p.ends_with("secret.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_does_not_fail_the_collection() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        std::fs::write(root.join("a.txt"), b"one").expect("write a");
        std::os::unix::fs::symlink(root.join("no-such-target"), root.join("link"))
            .expect("symlink");

        let files = collect_files(root).expect("collect");
        assert!(files.iter().any(|(p, _)| p == "a.txt"));
    }

    fn run(stdout: &str, exit_code: i32, files: &[(&str, &str)]) -> Observed {
        Observed {
            stdout: stdout.to_string(),
            exit_code,
            files: files
                .iter()
                .map(|(p, c)| (p.to_string(), c.as_bytes().to_vec()))
                .collect(),
        }
    }

    #[test]
    fn test_ra2_observe_captures_stdout_and_exit_code() {
        let dir = tempfile::tempdir().expect("tempdir");
        let seen = observe_script("echo hi; exit 3", dir.path()).expect("run script");
        assert_eq!(seen.stdout, "hi\n");
        assert_eq!(seen.exit_code, 3);
    }

    #[test]
    fn test_ra2_planted_stdout_change_is_a_finding() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings = equivalence_run("echo a", "echo b", a.path(), b.path()).expect("run");
        assert_eq!(findings, vec!["stdout differs"]);
    }

    #[test]
    fn test_ra2_run_planted_exit_code_change_is_a_finding() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings = equivalence_run("exit 0", "exit 7", a.path(), b.path()).expect("run");
        assert_eq!(findings, vec!["exit code differs"]);
    }

    #[test]
    fn test_ra2_run_refuses_same_workdir_for_both_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let err = equivalence_run("echo x", "echo x", dir.path(), dir.path())
            .expect_err("same workdir must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn test_ra2_observe_isolates_home_tmpdir_and_pins_locale_tz() {
        let dir = tempfile::tempdir().expect("tempdir");
        let obs = observe_script(
            "printf '%s|%s|%s|%s' \"$LC_ALL\" \"$TZ\" \"$HOME\" \"$TMPDIR\"; echo leak > \"$TMPDIR/t.txt\"; echo leak > \"$HOME/h.txt\"",
            dir.path(),
        )
        .expect("observe");
        assert_eq!(obs.exit_code, 0);
        let parts: Vec<&str> = obs.stdout.split('|').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], "C");
        assert_eq!(parts[1], "UTC");
        assert_eq!(parts[2], parts[3]);
        assert!(
            !std::path::Path::new(parts[2]).exists(),
            "per-run scratch dir {} must be cleaned up on return",
            parts[2]
        );
        assert!(
            obs.files.is_empty(),
            "TMPDIR/HOME writes must not pollute workdir"
        );
    }

    #[test]
    fn test_850_identical_runs_have_no_findings() {
        let a = run("hello\n", 0, &[("out.txt", "x")]);
        assert!(equivalence_findings(&a, &a.clone()).is_empty());
    }

    #[test]
    fn test_850_stdout_change_is_reported() {
        let a = run("hello\n", 0, &[]);
        let b = run("hello!\n", 0, &[]);
        assert_eq!(equivalence_findings(&a, &b), vec!["stdout differs"]);
    }

    #[test]
    fn test_850_exit_code_change_is_reported() {
        let a = run("", 0, &[]);
        let b = run("", 1, &[]);
        assert_eq!(equivalence_findings(&a, &b), vec!["exit code differs"]);
    }

    #[test]
    fn test_850_changed_file_content_is_reported() {
        let a = run("", 0, &[("out.txt", "a")]);
        let b = run("", 0, &[("out.txt", "b")]);
        assert_eq!(equivalence_findings(&a, &b), vec!["files written differ"]);
    }

    #[test]
    fn test_850_reordered_identical_files_have_no_findings() {
        let a = run("", 0, &[("a.txt", "1"), ("b.txt", "2")]);
        let b = run("", 0, &[("b.txt", "2"), ("a.txt", "1")]);
        assert!(equivalence_findings(&a, &b).is_empty());
    }

    #[test]
    fn test_850_extra_file_is_reported_regardless_of_order() {
        let a = run("", 0, &[("a.txt", "1"), ("b.txt", "2")]);
        let b = run("", 0, &[("b.txt", "2"), ("a.txt", "1"), ("c.txt", "3")]);
        assert_eq!(equivalence_findings(&a, &b), vec!["files written differ"]);
    }

    #[test]
    fn test_850_all_three_changes_report_all_labels_in_order() {
        let a = run("x", 0, &[("f", "1")]);
        let b = run("y", 2, &[("f", "2")]);
        assert_eq!(
            equivalence_findings(&a, &b),
            vec![
                "stdout differs",
                "exit code differs",
                "files written differ"
            ]
        );
    }

    #[test]
    fn test_ra2_run_identical_scripts_have_no_findings() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let script = "echo hi > out.txt";
        let findings = equivalence_run(script, script, a.path(), b.path()).expect("run");
        assert!(findings.is_empty());
    }

    #[test]
    fn test_ra2_run_planted_file_change_is_a_finding() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings =
            equivalence_run("echo x > f", "echo x > g", a.path(), b.path()).expect("run");
        assert_eq!(findings, vec!["files written differ"]);
    }
}
