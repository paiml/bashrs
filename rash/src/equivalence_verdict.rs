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

/// RAII guard for a per-run private scratch root holding separate `home/` and `tmp/`
/// subdirectories for `HOME` and `TMPDIR`. Removed automatically on drop.
struct ScratchGuard {
    root: std::path::PathBuf,
    home: std::path::PathBuf,
    tmp: std::path::PathBuf,
}

impl ScratchGuard {
    fn new() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..64 {
            let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = base.join(format!("bashrs-ra2-{pid}-{seq}"));
            match std::fs::create_dir(&root) {
                Ok(()) => {
                    let home = root.join("home");
                    let tmp = root.join("tmp");
                    let guard = Self { root, home, tmp };
                    std::fs::create_dir(&guard.home)?;
                    std::fs::create_dir(&guard.tmp)?;
                    return Ok(guard);
                }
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
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

/// Run the original and the purified script, each in its own disjoint directory, and return the
/// equivalence findings for the pair. Refuses equal or nested canonical directories so run A
/// cannot leak files into run B's recursive collection.
pub fn equivalence_run(
    original: &str,
    purified: &str,
    dir_a: &std::path::Path,
    dir_b: &std::path::Path,
) -> std::io::Result<Vec<&'static str>> {
    let ca = std::fs::canonicalize(dir_a)?;
    let cb = std::fs::canonicalize(dir_b)?;
    if ca == cb || ca.starts_with(&cb) || cb.starts_with(&ca) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "equivalence_run requires two disjoint workdirs",
        ));
    }
    let a = observe_script(original, dir_a)?;
    let b = observe_script(purified, dir_b)?;
    Ok(equivalence_findings(&a, &b))
}

fn is_gnu_mktemp_segment(seg: &str) -> bool {
    seg.strip_prefix("tmp.").is_some_and(|suffix| {
        suffix.len() == 10 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Assigns deterministic numbered tokens (`<RA2_MKTEMP_0>`, `<RA2_MKTEMP_1>`, ...) to distinct
/// GNU `mktemp` path segments (`tmp.<10 alnum>`) in order of first appearance, preserving identity
/// links between printed/saved paths and files under `$TMPDIR`.
struct MktempTable {
    seen: Vec<String>,
}

fn path_seg_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
    {
        i += 1;
    }
    i
}

impl MktempTable {
    fn new() -> Self {
        Self { seen: Vec::new() }
    }

    fn token_for(&mut self, seg: &str) -> String {
        if let Some(idx) = self.seen.iter().position(|s| s == seg) {
            return format!("<RA2_MKTEMP_{idx}>");
        }
        let idx = self.seen.len();
        self.seen.push(seg.to_string());
        format!("<RA2_MKTEMP_{idx}>")
    }

    fn push_segment(&mut self, seg_bytes: &[u8], out: &mut Vec<u8>) {
        if let Some(seg) = std::str::from_utf8(seg_bytes)
            .ok()
            .filter(|s| is_gnu_mktemp_segment(s))
        {
            out.extend_from_slice(self.token_for(seg).as_bytes());
        } else {
            out.extend_from_slice(seg_bytes);
        }
    }

    fn normalize_bytes(&mut self, bytes: &[u8]) -> Vec<u8> {
        const PREFIX: &[u8] = b"<RA2_TMP>/";
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if !bytes[i..].starts_with(PREFIX) {
                out.push(bytes[i]);
                i += 1;
                continue;
            }
            out.extend_from_slice(PREFIX);
            i += PREFIX.len();
            loop {
                let end = path_seg_end(bytes, i);
                self.push_segment(&bytes[i..end], &mut out);
                i = end;
                if i < bytes.len() && bytes[i] == b'/' {
                    out.push(b'/');
                    i += 1;
                } else {
                    break;
                }
            }
        }
        out
    }

    fn normalize_rel_path(&mut self, rel: &str) -> String {
        rel.split('/')
            .map(|seg| {
                if is_gnu_mktemp_segment(seg) {
                    self.token_for(seg)
                } else {
                    seg.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// Run `script` with `sh -c` in `workdir`, with a cleared environment apart from fixed
/// `PATH=/usr/bin:/bin`, `LC_ALL=C`, `TZ=UTC`, and per-run private `HOME`/`TMPDIR` directories
/// removed on return. Observes stdout, exit code, and files written under `workdir` (relative
/// paths), `HOME` (prefixed `//HOME/<rel>`), and `TMPDIR` (prefixed `//TMPDIR/<rel>`), keeping
/// all three namespaces disjoint so literal `$HOME`/`$TMPDIR` directories inside `workdir` never
/// collide with env-redirected writes. Per-run `HOME`/`TMPDIR` paths are normalized to
/// `<RA2_HOME>`/`<RA2_TMP>`, and GNU default `mktemp` / `mktemp -d` segments (`tmp.<10 alnum>`)
/// are mapped consistently by order of first appearance to numbered `<RA2_MKTEMP_N>` tokens
/// across stdout, file contents, and `//TMPDIR/` path components so identical `mktemp` scripts
/// compare equal while preserving per-file identity links. Custom `mktemp` templates with
/// non-`tmp.` prefixes (or non-10-char suffixes) are not normalized; a fixed 10-char
/// `tmp.<10 alnum>` filename would match the pattern. A signal death reports exit code -1.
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
        .env("HOME", &scratch.home)
        .env("TMPDIR", &scratch.tmp)
        .output()?;
    let home_s = scratch.home.to_string_lossy().into_owned();
    let tmp_s = scratch.tmp.to_string_lossy().into_owned();
    let norm_roots = |b: Vec<u8>| -> Vec<u8> {
        let b = replace_bytes(&b, home_s.as_bytes(), b"<RA2_HOME>");
        replace_bytes(&b, tmp_s.as_bytes(), b"<RA2_TMP>")
    };
    let mut mktemp = MktempTable::new();
    let stdout =
        String::from_utf8_lossy(&mktemp.normalize_bytes(&norm_roots(out.stdout))).into_owned();
    let mut files: Vec<(String, Vec<u8>)> = collect_files(workdir)?
        .into_iter()
        .map(|(p, b)| (p, mktemp.normalize_bytes(&norm_roots(b))))
        .collect();
    for (p, b) in collect_files(&scratch.home)? {
        files.push((
            format!("//HOME/{p}"),
            mktemp.normalize_bytes(&norm_roots(b)),
        ));
    }
    let mut tmp_entries: Vec<(String, Vec<u8>)> = collect_files(&scratch.tmp)?
        .into_iter()
        .map(|(p, b)| (p, norm_roots(b)))
        .collect();
    // Order unseen mktemp entries deterministically by content before assigning remaining tokens.
    tmp_entries.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (p, b) in tmp_entries {
        let norm_p = mktemp.normalize_rel_path(&p);
        let norm_b = mktemp.normalize_bytes(&b);
        files.push((format!("//TMPDIR/{norm_p}"), norm_b));
    }
    files.sort();
    Ok(Observed {
        stdout,
        exit_code: out.status.code().unwrap_or(-1),
        files,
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
    fn test_ra2_run_refuses_same_or_nested_workdirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).expect("mkdir sub");

        for (a, b) in [
            (dir.path(), dir.path()),
            (dir.path(), sub.as_path()),
            (sub.as_path(), dir.path()),
        ] {
            let err = equivalence_run("echo x", "echo x", a, b)
                .expect_err("equal or nested workdirs must be refused");
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn test_ra2_run_planted_workdir_file_content_diff_is_a_finding() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings = equivalence_run(
            "echo one > out.txt",
            "echo two > out.txt",
            a.path(),
            b.path(),
        )
        .expect("run");
        assert_eq!(findings, vec!["files written differ"]);
    }

    #[test]
    fn test_ra2_run_identical_home_and_tmpdir_scripts_have_no_findings() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let script = r#"printf '%s|%s\n' "$HOME" "$TMPDIR"; printf '%s\n' "$HOME" > path.txt; echo a > "$HOME/.rc"; echo b > "$TMPDIR/t.txt""#;
        let findings = equivalence_run(script, script, a.path(), b.path()).expect("run");
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn test_ra2_run_planted_home_or_tmpdir_write_is_a_finding() {
        for (orig, puri) in [
            (r#"echo x > "$HOME/.rc""#, "true"),
            (r#"echo y > "$TMPDIR/t.txt""#, "true"),
            (r#"echo x > "$HOME/same""#, r#"echo x > "$TMPDIR/same""#),
        ] {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            assert_eq!(
                equivalence_run(orig, puri, a.path(), b.path()).expect("run"),
                vec!["files written differ"]
            );
        }
    }

    #[test]
    fn test_ra2_scratch_guard_cleans_up_on_drop() {
        let guard = ScratchGuard::new().expect("scratch");
        let root = guard.root.clone();
        assert!(guard.home.is_dir());
        assert!(guard.tmp.is_dir());
        drop(guard);
        assert!(!root.exists(), "scratch dir leaked: {}", root.display());
    }

    #[test]
    fn test_ra2_run_workdir_literal_env_dir_differs_from_real_home_or_tmpdir() {
        for (orig, puri) in [
            (
                r#"mkdir '$HOME'; echo x > '$HOME/f'"#,
                r#"echo x > "$HOME/f""#,
            ),
            (
                r#"mkdir '$TMPDIR'; echo x > '$TMPDIR/f'"#,
                r#"echo x > "$TMPDIR/f""#,
            ),
        ] {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            assert_eq!(
                equivalence_run(orig, puri, a.path(), b.path()).expect("run"),
                vec!["files written differ"]
            );
        }
    }

    #[test]
    fn test_ra2_run_identical_and_divergent_mktemp_scripts() {
        for script in [
            r#"f=$(mktemp); printf '%s\n' "$f"; printf '%s\n' "$f" > p.txt; echo x > "$f""#,
            r#"d=$(mktemp -d); printf '%s\n' "$d"; echo x > "$d/f""#,
        ] {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            let findings = equivalence_run(script, script, a.path(), b.path()).expect("run");
            assert!(findings.is_empty(), "unexpected findings: {findings:?}");
        }

        for (orig, puri) in [
            (
                r#"f=$(mktemp); echo x > "$f""#,
                r#"f=$(mktemp); echo y > "$f""#,
            ),
            (
                r#"d=$(mktemp -d); echo x > "$d/f""#,
                r#"d=$(mktemp -d); echo y > "$d/f""#,
            ),
            (r#"f=$(mktemp); echo x > "$f""#, "true"),
            // Fixed non-10-char tmp.* names must not collapse into the mktemp token.
            (
                r#"echo x > "$TMPDIR/tmp.output""#,
                r#"echo x > "$TMPDIR/tmp.result""#,
            ),
            // Numbered mktemp tokens preserve the identity link between printed path and file content.
            (
                r#"a=$(mktemp); b=$(mktemp); echo 1 > "$a"; echo 2 > "$b"; echo "$a""#,
                r#"a=$(mktemp); b=$(mktemp); echo 1 > "$a"; echo 2 > "$b"; echo "$b""#,
            ),
        ] {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            assert_eq!(
                equivalence_run(orig, puri, a.path(), b.path()).expect("run"),
                vec!["files written differ"],
                "expected finding for {orig} vs {puri}"
            );
        }
    }

    #[test]
    fn test_ra2_observe_isolates_home_tmpdir_and_pins_locale_tz() {
        let dir = tempfile::tempdir().expect("tempdir");
        let obs = observe_script(
            r#"echo h > "$HOME/h.txt" && echo t > "$TMPDIR/t.txt" && test -f "$HOME/h.txt" && test -f "$TMPDIR/t.txt" && printf '%s|%s|%s|%s' "$LC_ALL" "$TZ" "$HOME" "$TMPDIR""#,
            dir.path(),
        )
        .expect("observe");
        assert_eq!(obs.exit_code, 0);
        assert_eq!(obs.stdout, "C|UTC|<RA2_HOME>|<RA2_TMP>");
        assert_eq!(
            obs.files,
            vec![
                ("//HOME/h.txt".to_string(), b"h\n".to_vec()),
                ("//TMPDIR/t.txt".to_string(), b"t\n".to_vec()),
            ]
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
