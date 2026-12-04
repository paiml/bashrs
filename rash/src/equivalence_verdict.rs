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

fn same_files(a: &[(String, Vec<u8>)], b: &[(String, Vec<u8>)]) -> bool {
    let mut a: Vec<&(String, Vec<u8>)> = a.iter().collect();
    let mut b: Vec<&(String, Vec<u8>)> = b.iter().collect();
    a.sort();
    b.sort();
    a == b
}

/// Run `script` with `sh -c` in `workdir`, with a cleared environment apart from a fixed PATH,
/// and observe its stdout and exit code. Files written are not captured yet (RA-2 second slice),
/// so `files` is empty. A signal death reports exit code -1.
pub fn observe_script(script: &str, workdir: &std::path::Path) -> std::io::Result<Observed> {
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(workdir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()?;
    Ok(Observed {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        exit_code: out.status.code().unwrap_or(-1),
        files: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ra2a_{}_{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn test_ra2_observe_captures_stdout_and_exit_code() {
        let dir = scratch_dir("stdout_exit");
        let seen = observe_script("echo hi; exit 3", &dir).expect("run script");
        assert_eq!(seen.stdout, "hi\n");
        assert_eq!(seen.exit_code, 3);
    }

    #[test]
    fn test_ra2_planted_stdout_change_is_a_finding() {
        let dir = scratch_dir("planted");
        let original = observe_script("echo a", &dir).expect("run original");
        let purified = observe_script("echo b", &dir).expect("run purified");
        assert_eq!(
            equivalence_findings(&original, &purified),
            vec!["stdout differs"]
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
}
