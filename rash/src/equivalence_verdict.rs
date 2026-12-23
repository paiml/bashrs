//! RA-2 (#850, first slice): labels how an original script and its purified output differ.
//!
//! Each run is observed as stdout, exit code and files written. Any difference between the
//! original and the purified run is a finding, so an equivalence run that sees one fails.

/// What one run of a script produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub stdout: String,
    pub exit_code: i32,
    /// Files written, as (path, content), in any order. An empty directory is
    /// `//DIR/<label>/<path>`.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Labels for every way the purified run differs from the original, in the order
/// stdout, exit code, files written. An empty result means the runs are equivalent
/// with respect to stdout, exit code, and collected files (under `workdir` and `HOME`
/// when produced by `observe_script`; files left in disposable `$TMPDIR` scratch are
/// not collected into `Observed::files`, while random `mktemp` names printed to stdout
/// or written into collected files are not rewritten and still produce findings).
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
#[derive(Debug)]
struct ScratchGuard {
    root: std::path::PathBuf,
    home: std::path::PathBuf,
    tmp: std::path::PathBuf,
}

fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::DirBuilder::new().create(path)
    }
}

impl ScratchGuard {
    fn new() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let start = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self::new_in(&std::env::temp_dir(), start, 64)
    }

    fn new_in(base: &std::path::Path, start_seq: u64, max_attempts: u64) -> std::io::Result<Self> {
        let pid = std::process::id();
        for offset in 0..max_attempts {
            let seq = start_seq.wrapping_add(offset);
            let root = base.join(format!("bashrs-ra2-{pid}-{seq}"));
            match create_private_dir(&root) {
                Ok(()) => {
                    let home = root.join("home");
                    let tmp = root.join("tmp");
                    let guard = Self { root, home, tmp };
                    create_private_dir(&guard.home)?;
                    create_private_dir(&guard.tmp)?;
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

#[cfg(unix)]
fn make_removable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
        make_removable(&entry.path());
    }
}

#[cfg(not(unix))]
fn make_removable(path: &std::path::Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let mut perms = meta.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(path, perms);
    }
    if meta.is_dir() {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            make_removable(&entry.path());
        }
    }
}

/// Best-effort per-run cleanup: removes `self.root`, and on error relaxes permissions via
/// `make_removable` and retries once (Drop cannot propagate remaining OS errors).
impl Drop for ScratchGuard {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.root).is_err() {
            make_removable(&self.root);
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn is_path_delim(b: u8) -> bool {
    b <= b' '
        || matches!(
            b,
            b'|' | b':'
                | b';'
                | b','
                | b'"'
                | b'\''
                | b'`'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'<'
                | b'>'
                | b'='
        )
}

fn is_path_sep(b: u8) -> bool {
    #[cfg(windows)]
    {
        b == b'/' || b == b'\\'
    }
    #[cfg(not(windows))]
    {
        b == b'/'
    }
}

fn at_root_boundary(haystack: &[u8], start: usize, end: usize) -> bool {
    let left_ok = start == 0 || is_path_delim(haystack[start - 1]);
    let right_ok =
        end == haystack.len() || is_path_sep(haystack[end]) || is_path_delim(haystack[end]);
    left_ok && right_ok
}

fn replace_path_root(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.len() <= 1 {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) && at_root_boundary(haystack, i, i + needle.len()) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

fn os_bytes(s: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        s.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        s.to_string_lossy().into_owned().into_bytes()
    }
}

fn push_root_pair(
    roots: &mut Vec<(Vec<u8>, &'static [u8])>,
    path: &std::path::Path,
    tag: &'static [u8],
) {
    if !path.is_absolute() {
        return;
    }
    let mut bytes = os_bytes(path.as_os_str());
    while bytes.last().is_some_and(|&b| is_path_sep(b)) {
        bytes.pop();
    }
    if bytes.len() <= 1 {
        return;
    }
    if !roots.iter().any(|(existing, _)| existing == &bytes) {
        roots.push((bytes, tag));
    }
}

fn encode_component_key(s: &std::ffi::OsStr) -> String {
    if let Some(utf8) = s.to_str() {
        if !utf8.starts_with("raw:") {
            return utf8.to_owned();
        }
    }
    let mut hex = String::from("raw:");
    for b in os_bytes(s) {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn rel_path_string(root: &std::path::Path, path: &std::path::Path) -> std::io::Result<String> {
    Ok(path
        .strip_prefix(root)
        .map_err(std::io::Error::other)?
        .components()
        .map(|c| encode_component_key(c.as_os_str()))
        .collect::<Vec<_>>()
        .join("/"))
}

fn collect_observed_tree(
    root: &std::path::Path,
    dir: &std::path::Path,
    label: &str,
    prefix: &str,
    norm: &dyn Fn(Vec<u8>) -> Vec<u8>,
    out: &mut Vec<(String, Vec<u8>)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_symlink() {
            let rel = rel_path_string(root, &path)?;
            let target = os_bytes(std::fs::read_link(&path)?.as_os_str());
            out.push((format!("//SYMLINK/{label}/{rel}"), norm(target)));
        } else if file_type.is_dir() {
            let before = out.len();
            collect_observed_tree(root, &path, label, prefix, norm, out)?;
            if out.len() == before {
                let rel = rel_path_string(root, &path)?;
                out.push((format!("//DIR/{label}/{rel}"), Vec::new()));
            }
        } else if file_type.is_file() {
            let rel = rel_path_string(root, &path)?;
            out.push((format!("{prefix}{rel}"), norm(std::fs::read(&path)?)));
        } else {
            let rel = rel_path_string(root, &path)?;
            out.push((format!("//SPECIAL/{label}/{rel}"), Vec::new()));
        }
    }
    Ok(())
}

/// Inspect `root` without following symlinks (`symlink_metadata`) after the child exits:
/// - Missing root (`NotFound`): records a synthetic `//MISSING/<label>` entry so deleting
///   `workdir` or `$HOME` is observable and never collapses onto an empty directory.
/// - Symlink root: records `//SYMLINK/<label>` with normalized raw link target bytes and never
///   follows the symlink into outside directories.
/// - Regular-file root: records `//FILE/<label>` with normalized file bytes (post-exit
///   inspection assumes no external concurrent mutation between `symlink_metadata` and `read`).
/// - Other non-directory root (e.g. FIFO, socket, device): records `//SPECIAL/<label>` without
///   opening or reading it (preventing hangs on writerless FIFOs).
/// - Directory root: walks `collect_observed_tree`, recording regular files, nested symlinks
///   (`//SYMLINK/<label>/<rel>`, normalized raw target bytes, never followed), and nested
///   special files (`//SPECIAL/<label>/<rel>`, never opened), propagating any traversal error
///   (including `PermissionDenied` or a mid-walk vanishing entry).
fn collect_root_entries(
    root: &std::path::Path,
    label: &str,
    prefix: &str,
    norm: &dyn Fn(Vec<u8>) -> Vec<u8>,
    out: &mut Vec<(String, Vec<u8>)>,
) -> std::io::Result<()> {
    match std::fs::symlink_metadata(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out.push((format!("//MISSING/{label}"), Vec::new()));
            Ok(())
        }
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = os_bytes(std::fs::read_link(root)?.as_os_str());
            out.push((format!("//SYMLINK/{label}"), norm(target)));
            Ok(())
        }
        Ok(meta) if meta.is_file() => {
            out.push((format!("//FILE/{label}"), norm(std::fs::read(root)?)));
            Ok(())
        }
        Ok(meta) if !meta.is_dir() => {
            out.push((format!("//SPECIAL/{label}"), Vec::new()));
            Ok(())
        }
        Ok(_) => collect_observed_tree(root, root, label, prefix, norm, out),
    }
}

/// Isolation level enforced when executing scripts in RA-2 equivalence runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxIsolation {
    /// Cleared environment (`PATH=/usr/bin:/bin`, `LC_ALL=C`, `TZ=UTC`) and private `0o700`
    /// `HOME`/`TMPDIR` with disjoint workdirs. No OS/container namespace containment.
    EnvAndDirOnly,
    /// Linux user + network namespace isolation via `unshare -r -n`, layered on top of
    /// `EnvAndDirOnly`. Enters a fresh network namespace (exposing only an unconfigured `lo`
    /// interface and isolating host TCP/UDP interfaces and host loopback listeners) and fails
    /// closed (`Err`) if `unshare -r -n` is unavailable or denied (e.g. unprivileged container
    /// seccomp or non-Linux OS) — never silently falls back to `EnvAndDirOnly`. Does **not**
    /// provide mount/chroot filesystem containment, so host filesystem paths and
    /// filesystem-path sockets remain reachable; do not pass untrusted scripts.
    NetworkNamespace,
}

#[cfg(target_os = "linux")]
const UNSHARE_LAUNCHER: (&str, &[&str]) = ("unshare", &["-r", "-n", "--"]);

#[cfg(any(test, not(target_os = "linux")))]
fn unsupported_network_namespace_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "SandboxIsolation::NetworkNamespace requires Linux unshare -r -n",
    )
}

/// Probe whether Linux `unshare -r -n` network+user namespace isolation can be entered in the
/// current environment (returns `false` on non-Linux targets or when denied by seccomp/container
/// policy).
pub fn network_namespace_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        network_namespace_available_with(UNSHARE_LAUNCHER)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
fn network_namespace_available_with(launcher: (&str, &[&str])) -> bool {
    std::process::Command::new(launcher.0)
        .args(launcher.1)
        .arg("true")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(target_os = "linux")]
fn spawn_in_network_namespace(
    launcher: (&str, &[&str]),
    script: &str,
    cw: &std::path::Path,
    canon_home: &std::path::Path,
    canon_tmp: &std::path::Path,
    cs: &std::path::Path,
) -> std::io::Result<std::process::Output> {
    let entered_marker = cs.join(".ra2-ns-entered");
    // `unshare -r -n` only execs the inner shell after `unshare(2)` succeeds. Creating
    // `.ra2-ns-entered` before `exec sh -c "$1"` lets us distinguish sandbox-entry refusal
    // (marker absent -> fail closed `PermissionDenied`) from a script exiting non-zero.
    // A script that deletes `$HOME/../.ra2-ns-entered` also triggers fail-closed refusal rather
    // than a false pass.
    let out = std::process::Command::new(launcher.0)
        .args(launcher.1)
        .args(["sh", "-c", ": > \"$1\" && shift && exec sh -c \"$1\"", "_"])
        .arg(&entered_marker)
        .arg(script)
        .current_dir(cw)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .env("HOME", canon_home)
        .env("TMPDIR", canon_tmp)
        .output()?;
    let entered = std::fs::symlink_metadata(&entered_marker).is_ok_and(|m| m.is_file());
    if !entered {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let msg = if detail.is_empty() {
            format!(
                "network namespace sandbox marker missing (failed to enter or removed during run; status {:?})",
                out.status.code()
            )
        } else {
            format!(
                "network namespace sandbox marker missing (failed to enter or removed during run): {detail}"
            )
        };
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            msg,
        ));
    }
    Ok(out)
}

fn spawn_observed_script(
    script: &str,
    cw: &std::path::Path,
    canon_home: &std::path::Path,
    canon_tmp: &std::path::Path,
    cs: &std::path::Path,
    isolation: SandboxIsolation,
    launcher: (&str, &[&str]),
) -> std::io::Result<std::process::Output> {
    match isolation {
        SandboxIsolation::EnvAndDirOnly => {
            let _ = (cs, launcher);
            std::process::Command::new("sh")
                .arg("-c")
                .arg(script)
                .current_dir(cw)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("LC_ALL", "C")
                .env("TZ", "UTC")
                .env("HOME", canon_home)
                .env("TMPDIR", canon_tmp)
                .output()
        }
        SandboxIsolation::NetworkNamespace => {
            #[cfg(target_os = "linux")]
            {
                spawn_in_network_namespace(launcher, script, cw, canon_home, canon_tmp, cs)
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = (script, cw, canon_home, canon_tmp, cs, launcher);
                Err(unsupported_network_namespace_error())
            }
        }
    }
}

fn invalid_data(err: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string())
}

/// Run the original and the purified script, each in its own disjoint directory with redirected
/// per-run `HOME`/`TMPDIR` and cleared environment, and return the equivalence findings for the
/// pair. Refuses equal or nested canonical directories so run A cannot leak files into run B's
/// recursive collection. Files written solely inside disposable `$TMPDIR` scratch are not
/// collected into `Observed::files` and therefore do not produce a file finding (while random
/// `mktemp` paths printed to stdout or written into collected files are not rewritten and will
/// still report a finding).
///
/// # Trust Boundary
/// Do NOT pass untrusted scripts to `equivalence_run`: it executes `sh -c` with environment
/// and directory redirection only (no OS/container filesystem containment), so scripts still
/// have host filesystem access outside `workdir`, `HOME`, and `TMPDIR`. Use
/// [`equivalence_run_with_isolation`] with [`SandboxIsolation::NetworkNamespace`] on Linux to
/// additionally isolate the network stack (fail-closed).
pub fn equivalence_run(
    original: &str,
    purified: &str,
    dir_a: &std::path::Path,
    dir_b: &std::path::Path,
) -> std::io::Result<Vec<&'static str>> {
    equivalence_run_with_isolation(
        original,
        purified,
        dir_a,
        dir_b,
        SandboxIsolation::EnvAndDirOnly,
    )
}

/// Like [`equivalence_run`], enforcing the requested [`SandboxIsolation`] for both runs.
pub fn equivalence_run_with_isolation(
    original: &str,
    purified: &str,
    dir_a: &std::path::Path,
    dir_b: &std::path::Path,
    isolation: SandboxIsolation,
) -> std::io::Result<Vec<&'static str>> {
    let ca = std::fs::canonicalize(dir_a)?;
    let cb = std::fs::canonicalize(dir_b)?;
    if ca == cb || ca.starts_with(&cb) || cb.starts_with(&ca) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "equivalence_run requires two disjoint workdirs",
        ));
    }
    let a = observe_script_with_isolation(original, dir_a, isolation)?;
    let b = observe_script_with_isolation(purified, dir_b, isolation)?;
    Ok(equivalence_findings(&a, &b))
}

/// Parse and purify `original` with `options`, emit purified POSIX sh, and execute both `original`
/// and the purified output with `sh -c` in disjoint per-run directories under `isolation`,
/// returning the [`equivalence_findings`] between the two runs.
///
/// Parse or purification errors fail closed with [`std::io::ErrorKind::InvalidData`] before
/// spawning any shell. Both runs execute under POSIX `sh -c` (not `bash`), matching
/// [`observe_script_with_isolation`].
pub fn purify_and_check_equivalence(
    original: &str,
    options: crate::bash_transpiler::PurificationOptions,
    isolation: SandboxIsolation,
) -> std::io::Result<Vec<&'static str>> {
    let mut parser = crate::bash_parser::BashParser::new(original).map_err(invalid_data)?;
    let ast = parser.parse().map_err(invalid_data)?;
    let mut purifier = crate::bash_transpiler::Purifier::new(options);
    let purified_ast = purifier.purify(&ast).map_err(invalid_data)?;
    let purified = crate::bash_parser::codegen::generate_purified_bash(&purified_ast);
    let orig_guard = ScratchGuard::new()?;
    let purified_guard = ScratchGuard::new()?;
    equivalence_run_with_isolation(
        original,
        &purified,
        &orig_guard.home,
        &purified_guard.home,
        isolation,
    )
}

/// Run `script` with `sh -c` in `workdir` using [`SandboxIsolation::EnvAndDirOnly`]. See
/// [`observe_script_with_isolation`] for full observation, normalization, and trust-boundary
/// guarantees.
pub fn observe_script(script: &str, workdir: &std::path::Path) -> std::io::Result<Observed> {
    observe_script_with_isolation(script, workdir, SandboxIsolation::EnvAndDirOnly)
}

/// Run `script` with `sh -c` in `workdir` under the requested [`SandboxIsolation`] (NOT
/// mount/chroot filesystem containment: even under [`SandboxIsolation::NetworkNamespace`], the
/// child still has host filesystem access if it references absolute paths outside `workdir`,
/// `HOME`, and `TMPDIR` — do NOT pass untrusted scripts). Clears inherited environment variables
/// apart from fixed `PATH=/usr/bin:/bin`, `LC_ALL=C`, `TZ=UTC`, and canonical per-run private
/// (`0o700` on Unix) `HOME`/`TMPDIR` directories cleaned up best-effort on return.
///
/// Observes stdout, exit code, and entries under `workdir` (relative paths) and `HOME`
/// (prefixed `//HOME/<rel>`, disjoint from any relative workdir path so literal `$HOME`
/// directories inside `workdir` never collide with env-redirected writes): regular files,
/// nested symlinks (`//SYMLINK/<ROOT>/<rel>` with normalized link target, never followed), and
/// nested special files (`//SPECIAL/<ROOT>/<rel>`, never opened). `TMPDIR` is treated as
/// disposable per-run scratch whose files are not collected into `Observed::files`, so
/// `mktemp` / `mktemp -d` temporaries left in `$TMPDIR` do not produce file findings (random
/// `mktemp` names printed to stdout or written into collected files are intentionally not
/// rewritten and will still report a difference). Refuses a `workdir` that contains or overlaps
/// the per-run scratch root (for example passing the host temp dir as `workdir`) so scratch
/// files can never leak into `workdir`.
///
/// Absolute `workdir`, `HOME`, `TMPDIR`, and scratch-parent roots (canonical, plus raw
/// `workdir` when absolute) are normalized at path-component boundaries (start/end, platform
/// path separator, whitespace/control, and `| : ; , " ' \` ( ) [ ] { } < > =`) to literal
/// sentinel tokens `<RA2_WORKDIR>`, `<RA2_HOME>`, `<RA2_TMP>`, and `<RA2_SCRATCH>` in observed
/// stdout, file contents, and symlink targets; roots attached directly to ordinary punctuation
/// or flags (e.g. `echo "$PWD."`, `-I$PWD/include`), path-length expressions (e.g. `${#HOME}`),
/// and random `mktemp` suffixes are intentionally left unnormalized rather than risking false
/// matches against sibling paths. Note: a script that literally emits `<RA2_WORKDIR>`,
/// `<RA2_HOME>`, `<RA2_TMP>`, or `<RA2_SCRATCH>` can compare equal to one printing the
/// corresponding path.
///
/// Both `workdir` and `$HOME` roots have their final path component inspected via
/// `symlink_metadata` before walking (replacing a parent directory above `$HOME` falls under
/// the non-containment trust boundary above): if a script removes or replaces a root with a
/// symlink, regular file, or special file (e.g. FIFO), a synthetic sentinel
/// (`//MISSING/<ROOT>`, `//SYMLINK/<ROOT>`, `//FILE/<ROOT>`, or `//SPECIAL/<ROOT>`) is
/// recorded so the change is observable without following symlinks, hanging on FIFOs, or
/// collapsing onto an empty directory. Other I/O errors during root inspection or traversal
/// (such as `ENOTDIR` if `$HOME/..` is replaced with a file, `PermissionDenied` on an
/// unreadable subdirectory, or a mid-walk vanishing entry) propagate as `Err`. A signal death
/// reports exit code -1.
pub fn observe_script_with_isolation(
    script: &str,
    workdir: &std::path::Path,
    isolation: SandboxIsolation,
) -> std::io::Result<Observed> {
    #[cfg(target_os = "linux")]
    let launcher = UNSHARE_LAUNCHER;
    #[cfg(not(target_os = "linux"))]
    let launcher: (&str, &[&str]) = ("unshare", &[]);
    observe_script_with_launcher(script, workdir, isolation, launcher)
}

fn observe_script_with_launcher(
    script: &str,
    workdir: &std::path::Path,
    isolation: SandboxIsolation,
    launcher: (&str, &[&str]),
) -> std::io::Result<Observed> {
    let scratch = ScratchGuard::new()?;
    let cw = std::fs::canonicalize(workdir)?;
    let cs = std::fs::canonicalize(&scratch.root)?;
    if cw == cs || cs.starts_with(&cw) || cw.starts_with(&cs) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "observe_script workdir must not overlap per-run scratch root",
        ));
    }
    let canon_home = cs.join("home");
    let canon_tmp = cs.join("tmp");
    let out = spawn_observed_script(
        script,
        &cw,
        &canon_home,
        &canon_tmp,
        &cs,
        isolation,
        launcher,
    )?;
    let mut roots: Vec<(Vec<u8>, &'static [u8])> = Vec::new();
    push_root_pair(&mut roots, &canon_home, b"<RA2_HOME>");
    push_root_pair(&mut roots, &scratch.home, b"<RA2_HOME>");
    push_root_pair(&mut roots, &canon_tmp, b"<RA2_TMP>");
    push_root_pair(&mut roots, &scratch.tmp, b"<RA2_TMP>");
    push_root_pair(&mut roots, &cs, b"<RA2_SCRATCH>");
    push_root_pair(&mut roots, &scratch.root, b"<RA2_SCRATCH>");
    push_root_pair(&mut roots, &cw, b"<RA2_WORKDIR>");
    push_root_pair(&mut roots, workdir, b"<RA2_WORKDIR>");
    roots.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    let norm_roots = |mut b: Vec<u8>| -> Vec<u8> {
        for (needle, tag) in &roots {
            b = replace_path_root(&b, needle, tag);
        }
        b
    };
    let stdout = String::from_utf8_lossy(&norm_roots(out.stdout)).into_owned();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    collect_root_entries(&cw, "WORKDIR", "", &norm_roots, &mut files)?;
    collect_root_entries(&canon_home, "HOME", "//HOME/", &norm_roots, &mut files)?;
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
        let dotdot = sub.join("..");

        for (a, b) in [
            (dir.path(), dir.path()),
            (dir.path(), dotdot.as_path()),
            (dir.path(), sub.as_path()),
            (sub.as_path(), dir.path()),
        ] {
            let err = equivalence_run("echo x", "echo x", a, b)
                .expect_err("equal, aliased, or nested workdirs must be refused");
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }

        // Passing the host temp dir as workdir overlaps the per-run scratch root and is refused.
        let err = observe_script("true", &std::env::temp_dir())
            .expect_err("workdir overlapping scratch root must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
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
    fn test_ra2_run_identical_home_tmpdir_and_pwd_scripts_have_no_findings() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let script = r#"printf '%s|%s|%s\n' "$(pwd)" "$HOME" "$TMPDIR"; printf '%s|%s\n' "$PWD" "$HOME" > path.txt; echo a > "$HOME/.rc"; echo b > "$TMPDIR/t.txt""#;
        let findings = equivalence_run(script, script, a.path(), b.path()).expect("run");
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn test_ra2_run_planted_home_write_is_a_finding() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(r#"echo x > "$HOME/.rc""#, "true", a.path(), b.path()).expect("run"),
            vec!["files written differ"]
        );
    }

    #[test]
    fn test_ra2_scratch_guard_cleans_up_on_drop_and_covers_edge_paths() {
        let guard = ScratchGuard::new().expect("scratch");
        let root = guard.root.clone();
        assert!(guard.home.is_dir());
        assert!(guard.tmp.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for (label, p) in [
                ("root", root.as_path()),
                ("home", guard.home.as_path()),
                ("tmp", guard.tmp.as_path()),
            ] {
                let mode = std::fs::metadata(p).expect("stat").permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "scratch {label} must be 0700");
            }

            // Symlink and hard-link skip: make_removable must never chmod outside files.
            let outside = tempfile::tempdir().expect("outside tempdir");
            let outside_file = outside.path().join("protected");
            std::fs::write(&outside_file, b"keep").expect("write outside");
            std::fs::set_permissions(&outside_file, std::fs::Permissions::from_mode(0o400))
                .expect("chmod 400 outside");
            let sym = guard.home.join("sym");
            std::os::unix::fs::symlink(&outside_file, &sym).expect("symlink");
            let hard = guard.home.join("hard");
            std::fs::hard_link(&outside_file, &hard).expect("hard_link");
            make_removable(&guard.home.join("no-such-entry"));
            make_removable(&sym);
            make_removable(&hard);
            make_removable(&guard.home);
            let outside_mode = std::fs::metadata(&outside_file)
                .expect("stat outside")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                outside_mode, 0o400,
                "symlink and hard-link target mode must stay 0400"
            );

            // Direct make_removable mode check (works even under root where remove_dir_all
            // succeeds without hitting the Drop retry path).
            let locked_direct = guard.home.join("locked_direct");
            std::fs::create_dir(&locked_direct).expect("mkdir locked_direct");
            std::fs::write(locked_direct.join("f"), b"x").expect("write locked_direct");
            std::fs::set_permissions(&locked_direct, std::fs::Permissions::from_mode(0o000))
                .expect("chmod 000 direct");
            make_removable(&locked_direct);
            let unlocked_mode = std::fs::metadata(&locked_direct)
                .expect("stat unlocked")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(unlocked_mode, 0o700, "make_removable must restore 0700");

            // Also keep a chmod 000 subdir in place to exercise Drop's retry path on non-root.
            let locked = guard.home.join("locked");
            std::fs::create_dir(&locked).expect("mkdir locked");
            std::fs::write(locked.join("f"), b"x").expect("write locked");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
                .expect("chmod 000");
        }
        drop(guard);
        assert!(!root.exists(), "scratch dir leaked: {}", root.display());

        let base = tempfile::tempdir().expect("tempdir");
        let missing = base.path().join("no-such-parent");
        assert!(ScratchGuard::new_in(&missing, 0, 2).is_err());

        // AlreadyExists retry succeeds on offset 1, and exhaustion returns AlreadyExists.
        let pid = std::process::id();
        std::fs::create_dir(base.path().join(format!("bashrs-ra2-{pid}-9000")))
            .expect("plant collision");
        let retried = ScratchGuard::new_in(base.path(), 9000, 2).expect("retry on collision");
        assert!(retried.root.ends_with(format!("bashrs-ra2-{pid}-9001")));
        let exhausted =
            ScratchGuard::new_in(base.path(), 9000, 2).expect_err("both slots occupied");
        assert_eq!(exhausted.kind(), std::io::ErrorKind::AlreadyExists);
        drop(retried);

        assert_eq!(replace_path_root(b"abc", b"/", b"x"), b"abc");
        assert_eq!(replace_path_root(b"abc", b"", b"x"), b"abc");
    }

    fn relative_from_cwd(target: &std::path::Path) -> std::path::PathBuf {
        let cwd = std::fs::canonicalize(std::env::current_dir().expect("cwd")).expect("canon cwd");
        let tgt = std::fs::canonicalize(target).expect("canon target");
        let cwd_c: Vec<_> = cwd.components().collect();
        let tgt_c: Vec<_> = tgt.components().collect();
        let common = cwd_c
            .iter()
            .zip(tgt_c.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let mut rel = std::path::PathBuf::new();
        for _ in common..cwd_c.len() {
            rel.push("..");
        }
        for c in &tgt_c[common..] {
            rel.push(c.as_os_str());
        }
        rel
    }

    #[test]
    fn test_ra2_norm_roots_respects_boundaries_and_ignores_relative_paths() {
        let mut roots = Vec::new();
        push_root_pair(&mut roots, std::path::Path::new("."), b"<RA2_WORKDIR>");
        push_root_pair(&mut roots, std::path::Path::new("a"), b"<RA2_WORKDIR>");
        push_root_pair(&mut roots, std::path::Path::new("/"), b"<RA2_WORKDIR>");
        assert!(roots.is_empty(), "relative/root paths must not be added");

        push_root_pair(
            &mut roots,
            std::path::Path::new("/tmp/x/"),
            b"<RA2_WORKDIR>",
        );
        push_root_pair(&mut roots, std::path::Path::new("/tmp/x"), b"<RA2_WORKDIR>");
        assert_eq!(roots.len(), 1, "trailing slash should deduplicate");

        let norm = |s: &str| {
            String::from_utf8(replace_path_root(s.as_bytes(), &roots[0].0, roots[0].1))
                .expect("utf8")
        };
        assert_eq!(norm("/tmp/x"), "<RA2_WORKDIR>");
        assert_eq!(norm("/tmp/x/sub/f"), "<RA2_WORKDIR>/sub/f");
        assert_eq!(
            norm("PWD=/tmp/x|/tmp/x:end"),
            "PWD=<RA2_WORKDIR>|<RA2_WORKDIR>:end"
        );
        assert_eq!(norm("/tmp/xy/file"), "/tmp/xy/file");
        assert_eq!(norm("/tmp/x.bak"), "/tmp/x.bak");
        assert_eq!(norm("/tmp/x."), "/tmp/x.");
        assert_eq!(norm("-I/tmp/x/include"), "-I/tmp/x/include");
        #[cfg(not(windows))]
        assert_eq!(norm(r"/tmp/x\foo"), r"/tmp/x\foo");
        assert_eq!(norm("/prefix/tmp/x"), "/prefix/tmp/x");
        assert_eq!(norm("foo/tmp/x"), "foo/tmp/x");
    }

    #[test]
    fn test_ra2_run_deleted_or_replaced_roots_are_observable_findings() {
        // Deleting $HOME differs from leaving it empty ("true") and never aborts.
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run("true", r#"rm -rf "$HOME""#, a.path(), b.path())
                .expect("deleting $HOME vs true must not error"),
            vec!["files written differ"]
        );
        // Deleting workdir itself differs from leaving it empty ("true").
        let c = tempfile::tempdir().expect("tempdir");
        let d = tempfile::tempdir().expect("tempdir");
        let sub_c = c.path().join("w");
        let sub_d = d.path().join("w");
        std::fs::create_dir(&sub_c).expect("mkdir sub_c");
        std::fs::create_dir(&sub_d).expect("mkdir sub_d");
        assert_eq!(
            equivalence_run("true", r#"rm -rf "$PWD""#, &sub_c, &sub_d)
                .expect("deleting workdir vs true must not error"),
            vec!["files written differ"]
        );
        // Replacing $HOME with a regular file records //FILE/HOME with normalized file bytes.
        let e = tempfile::tempdir().expect("tempdir");
        let obs_file = observe_script(
            r#"rmdir "$HOME" && printf '%s\n' "$PWD" > "$HOME""#,
            e.path(),
        )
        .expect("replacing $HOME with file must not error");
        assert_eq!(
            obs_file.files,
            vec![("//FILE/HOME".to_string(), b"<RA2_WORKDIR>\n".to_vec())]
        );
        let f = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(
                r#"rmdir "$HOME" && echo one > "$HOME""#,
                r#"rmdir "$HOME" && echo two > "$HOME""#,
                e.path(),
                f.path()
            )
            .expect("different //FILE/HOME contents must differ"),
            vec!["files written differ"]
        );
        // Identical root deletion produces no findings.
        let g = tempfile::tempdir().expect("tempdir");
        let h = tempfile::tempdir().expect("tempdir");
        assert!(
            equivalence_run(r#"rm -rf "$HOME""#, r#"rm -rf "$HOME""#, g.path(), h.path())
                .expect("identical rm -rf $HOME must not error")
                .is_empty()
        );
        // Non-NotFound symlink_metadata errors (e.g. ENOTDIR through a regular file) propagate.
        let reg = g.path().join("not_a_dir");
        std::fs::write(&reg, b"x").expect("write reg");
        let mut out = Vec::new();
        let err = collect_root_entries(&reg.join("child"), "TEST", "", &|b| b, &mut out)
            .expect_err("non-NotFound metadata error must propagate");
        assert_ne!(err.kind(), std::io::ErrorKind::NotFound);

        // Replacing workdir itself with a regular file records //FILE/WORKDIR.
        let wbase = tempfile::tempdir().expect("wbase tempdir");
        let wfile_dir = wbase.path().join("wfile");
        std::fs::create_dir(&wfile_dir).expect("mkdir wfile");
        let wfile_obs = observe_script(
            &format!(r#"rmdir "$PWD" && echo wf > '{}'"#, wfile_dir.display()),
            &wfile_dir,
        )
        .expect("replacing workdir with file must not error");
        assert_eq!(
            wfile_obs.files,
            vec![("//FILE/WORKDIR".to_string(), b"wf\n".to_vec())]
        );
        // Traversal error propagation in collect_observed_tree runs on every UID (incl. uid 0).
        let walk_missing = collect_observed_tree(
            g.path(),
            &g.path().join("no_such_subdir"),
            "WORKDIR",
            "",
            &|b| b,
            &mut out,
        )
        .expect_err("collect_observed_tree must propagate read_dir errors on any UID");
        assert_eq!(walk_missing.kind(), std::io::ErrorKind::NotFound);

        // Traversal error inside a directory root propagates PermissionDenied on non-root hosts
        // (under uid 0, chmod 000 remains readable so can_read is true).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perm_root = tempfile::tempdir().expect("perm tempdir");
            let unreadable = perm_root.path().join("unreadable");
            std::fs::create_dir(&unreadable).expect("mkdir unreadable");
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000))
                .expect("chmod 000");
            let can_read = std::fs::read_dir(&unreadable).is_ok();
            let walk_res = collect_root_entries(perm_root.path(), "WORKDIR", "", &|b| b, &mut out);
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o700))
                .expect("restore 700");
            assert!(
                can_read
                    || matches!(
                        walk_res,
                        Err(ref e) if e.kind() == std::io::ErrorKind::PermissionDenied
                    ),
                "unreadable subdir must propagate PermissionDenied on non-root: {walk_res:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_ra2_run_fifo_root_and_nested_fifo_do_not_hang() {
        // Replacing $HOME or workdir with a FIFO records //SPECIAL/<ROOT>, and a nested FIFO
        // records //SPECIAL/WORKDIR/nested.fifo without opening/blocking; collect_files skips it.
        let work = tempfile::tempdir().expect("work tempdir");
        let obs = observe_script(
            r#"mkfifo nested.fifo && rmdir "$HOME" && mkfifo "$HOME""#,
            work.path(),
        )
        .expect("FIFO root and nested FIFO must not hang or error");
        assert_eq!(
            obs.files,
            vec![
                ("//SPECIAL/HOME".to_string(), Vec::new()),
                ("//SPECIAL/WORKDIR/nested.fifo".to_string(), Vec::new()),
            ]
        );
        assert!(collect_files(work.path())
            .expect("collect_files skips FIFO")
            .is_empty());

        let wbase = tempfile::tempdir().expect("wbase tempdir");
        let wfifo = wbase.path().join("wfifo");
        std::fs::create_dir(&wfifo).expect("mkdir wfifo");
        let wobs = observe_script(
            &format!(r#"rmdir "$PWD" && mkfifo '{}'"#, wfifo.display()),
            &wfifo,
        )
        .expect("FIFO workdir root must not hang or error");
        assert_eq!(
            wobs.files,
            vec![("//SPECIAL/WORKDIR".to_string(), Vec::new())]
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_ra2_non_utf8_names_and_symlink_targets_do_not_collide() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let k_ff = encode_component_key(OsStr::from_bytes(b"a\xff"));
        let k_fe = encode_component_key(OsStr::from_bytes(b"a\xfe"));
        let k_lit = encode_component_key(OsStr::new("raw:61ff"));
        assert_ne!(
            k_ff, k_fe,
            "distinct non-UTF-8 bytes must produce distinct keys"
        );
        assert_ne!(
            k_ff, k_lit,
            "literal raw: prefix must not collide with non-UTF-8 key"
        );

        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        std::fs::write(a.path().join(OsStr::from_bytes(b"a\xff")), b"same").expect("write ff");
        std::fs::write(b.path().join(OsStr::from_bytes(b"a\xfe")), b"same").expect("write fe");
        assert_eq!(
            equivalence_run("true", "true", a.path(), b.path()).expect("non-utf8 filenames"),
            vec!["files written differ"]
        );

        let c = tempfile::tempdir().expect("tempdir");
        let d = tempfile::tempdir().expect("tempdir");
        std::os::unix::fs::symlink(OsStr::from_bytes(b"/t\xff"), c.path().join("s"))
            .expect("symlink ff");
        std::os::unix::fs::symlink(OsStr::from_bytes(b"/t\xfe"), d.path().join("s"))
            .expect("symlink fe");
        assert_eq!(
            equivalence_run("true", "true", c.path(), d.path()).expect("non-utf8 symlink targets"),
            vec!["files written differ"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_ra2_run_nested_symlink_and_special_files_are_observed_without_following() {
        // Nested symlinks are recorded with normalized targets and never followed.
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run("ln -s /etc/passwd out", "true", a.path(), b.path())
                .expect("nested symlink vs true"),
            vec!["files written differ"]
        );
        let c = tempfile::tempdir().expect("tempdir");
        let d = tempfile::tempdir().expect("tempdir");
        assert!(equivalence_run(
            r#"ln -s "$PWD/target" out && dirname "$HOME""#,
            r#"ln -s "$PWD/target" out && dirname "$HOME""#,
            c.path(),
            d.path()
        )
        .expect("identical normalized nested symlink + dirname $HOME")
        .is_empty());
        let e = tempfile::tempdir().expect("tempdir");
        let obs = observe_script(r#"ln -s "$PWD/t" out"#, e.path()).expect("observe symlink");
        assert_eq!(
            obs.files,
            vec![(
                "//SYMLINK/WORKDIR/out".to_string(),
                b"<RA2_WORKDIR>/t".to_vec()
            )]
        );
    }

    #[test]
    fn test_1362_empty_directories_are_observed() {
        let differs = |original: &str, purified: &str| {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            let findings = equivalence_run(original, purified, a.path(), b.path());
            !findings.expect("both run").is_empty()
        };
        assert!(differs("mkdir a", "mkdir b"));
        assert!(differs("mkdir a", "true"));
        assert!(differs("mkdir -p a/b", "mkdir a"));
        assert!(!differs("mkdir a a/b", "mkdir -p a/b"));
        let dir = tempfile::tempdir().expect("tempdir");
        let seen = observe_script("mkdir -p a/b; mkdir c; echo x >c/f", dir.path());
        let files = seen.expect("it runs").files;
        let names: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(names, ["//DIR/WORKDIR/a/b", "c/f"]);
    }

    #[cfg(unix)]
    #[test]
    fn test_ra2_run_symlinked_home_root_is_not_followed() {
        let outside = tempfile::tempdir().expect("outside tempdir");
        std::fs::write(outside.path().join("secret.txt"), b"secret").expect("write secret");
        let work = tempfile::tempdir().expect("work tempdir");
        let script = format!(
            r#"rmdir "$HOME" && ln -s '{}' "$HOME""#,
            outside.path().display()
        );
        let obs = observe_script(&script, work.path()).expect("symlinked $HOME must not error");
        assert!(
            obs.files.iter().all(|(p, _)| !p.contains("secret.txt")),
            "must never follow symlinked $HOME into outside dir: {:?}",
            obs.files
        );
        assert_eq!(
            obs.files,
            vec![(
                "//SYMLINK/HOME".to_string(),
                outside.path().to_string_lossy().as_bytes().to_vec()
            )]
        );

        // Pin target normalization on //SYMLINK/HOME and //SYMLINK/WORKDIR.
        let norm_obs = observe_script(r#"rmdir "$HOME" && ln -s "$PWD" "$HOME""#, work.path())
            .expect("symlinked $HOME to $PWD");
        assert_eq!(
            norm_obs.files,
            vec![("//SYMLINK/HOME".to_string(), b"<RA2_WORKDIR>".to_vec())]
        );
        let base = tempfile::tempdir().expect("base tempdir");
        let wsub = base.path().join("wsub");
        std::fs::create_dir(&wsub).expect("mkdir wsub");
        let wobs = observe_script(
            &format!(
                r#"rmdir "$PWD" && ln -s '{}' '{}'"#,
                outside.path().display(),
                wsub.display()
            ),
            &wsub,
        )
        .expect("symlinked workdir");
        assert_eq!(
            wobs.files,
            vec![(
                "//SYMLINK/WORKDIR".to_string(),
                outside.path().to_string_lossy().as_bytes().to_vec()
            )]
        );
    }

    #[test]
    fn test_ra2_run_printed_mktemp_name_is_not_rewritten() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings = equivalence_run("mktemp", "mktemp", a.path(), b.path()).expect("run");
        assert_eq!(findings, vec!["stdout differs"]);
    }

    #[test]
    fn test_ra2_run_tmpdir_only_file_diff_is_ignored() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        let findings = equivalence_run(
            r#"echo scratch > "$TMPDIR/only_a.txt""#,
            "true",
            a.path(),
            b.path(),
        )
        .expect("run");
        assert!(
            findings.is_empty(),
            "TMPDIR-only file differences are intentionally excluded: {findings:?}"
        );
    }

    #[test]
    fn test_ra2_run_relative_and_sibling_prefix_divergences_are_findings() {
        let base = tempfile::tempdir().expect("tempdir");
        let dir_x = base.path().join("x");
        let dir_y = base.path().join("y");
        std::fs::create_dir(&dir_x).expect("mkdir x");
        std::fs::create_dir(&dir_y).expect("mkdir y");

        // Relative workdirs: raw relative strings must NOT be rewritten to <RA2_WORKDIR>.
        let rel_x = relative_from_cwd(&dir_x);
        let rel_y = relative_from_cwd(&dir_y);
        assert!(!rel_x.is_absolute() && !rel_y.is_absolute());
        let s_rel_x = format!("printf '%s\\n' '{}'", rel_x.display());
        let s_rel_y = format!("printf '%s\\n' '{}'", rel_y.display());
        assert_eq!(
            equivalence_run(&s_rel_x, &s_rel_y, &rel_x, &rel_y).expect("run relative"),
            vec!["stdout differs"]
        );
        // Identical pwd in relative workdirs still normalizes via canonical root.
        assert!(equivalence_run("pwd", "pwd", &rel_x, &rel_y)
            .expect("run relative pwd")
            .is_empty());

        // Sibling prefix collision: <base>/x must NOT rewrite <base>/xy/f to <RA2_WORKDIR>y/f.
        let s_sib_x = format!("printf '%s\\n' '{}y/f'", dir_x.display());
        let s_sib_y = format!("printf '%s\\n' '{}y/f'", dir_y.display());
        assert_eq!(
            equivalence_run(&s_sib_x, &s_sib_y, &dir_x, &dir_y).expect("run sibling"),
            vec!["stdout differs"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_ra2_run_symlinked_absolute_workdirs_normalize_raw_and_canonical() {
        let base = tempfile::tempdir().expect("tempdir");
        let real_a = base.path().join("real_a");
        let real_b = base.path().join("real_b");
        let link_a = base.path().join("link_a");
        let link_b = base.path().join("link_b");
        std::fs::create_dir(&real_a).expect("mkdir real_a");
        std::fs::create_dir(&real_b).expect("mkdir real_b");
        std::os::unix::fs::symlink(&real_a, &link_a).expect("symlink a");
        std::os::unix::fs::symlink(&real_b, &link_b).expect("symlink b");

        let s_a = format!(
            "printf '%s|%s/f\\n' \"$(pwd)\" '{}'; printf '%s\\n' '{}' > p.txt",
            link_a.display(),
            link_a.display()
        );
        let s_b = format!(
            "printf '%s|%s/f\\n' \"$(pwd)\" '{}'; printf '%s\\n' '{}' > p.txt",
            link_b.display(),
            link_b.display()
        );
        let obs = observe_script(&s_a, &link_a).expect("observe symlink");
        assert_eq!(obs.stdout, "<RA2_WORKDIR>|<RA2_WORKDIR>/f\n");
        assert_eq!(
            obs.files,
            vec![("p.txt".to_string(), b"<RA2_WORKDIR>\n".to_vec())]
        );
        let findings = equivalence_run(&s_a, &s_b, &link_a, &link_b).expect("run symlink");
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn test_ra2_run_workdir_literal_home_dir_differs_from_real_home() {
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(
                r#"mkdir '$HOME'; echo x > '$HOME/f'"#,
                r#"echo x > "$HOME/f""#,
                a.path(),
                b.path()
            )
            .expect("run"),
            vec!["files written differ"]
        );
    }

    #[test]
    fn test_ra2_run_tmpdir_mktemp_scratch_is_deterministic() {
        for script in [
            r#"f=$(mktemp); echo x > "$f"; cp "$f" "$f.bak"; cat "$f.bak""#,
            r#"d=$(mktemp -d); echo x > "$d/f"; cat "$d/f""#,
            r#"f=$(mktemp); g=$(mktemp); h=$(mktemp); echo "$g" > "$f"; echo "$h" > "$g"; echo z > "$h"; cat "$h""#,
        ] {
            let a = tempfile::tempdir().expect("tempdir");
            let b = tempfile::tempdir().expect("tempdir");
            let findings = equivalence_run(script, script, a.path(), b.path()).expect("run");
            assert!(findings.is_empty(), "unexpected findings: {findings:?}");
        }
    }

    #[test]
    fn test_ra2_observe_isolates_home_tmpdir_and_pins_locale_tz() {
        // Pick an env var present in the parent process so the empty check proves env_clear() ran.
        let inherited_var = ["CARGO_MANIFEST_DIR", "CARGO_PKG_NAME", "USER", "SHELL"]
            .into_iter()
            .find(|k| std::env::var_os(k).is_some())
            .expect("parent process sets at least one standard env var");
        let dir = tempfile::tempdir().expect("tempdir");
        let script = format!(
            r#"test -z "${{{inherited_var}:-}}" && echo h > "$HOME/h.txt" && echo t > "$TMPDIR/t.txt" && test -f "$HOME/h.txt" && test -f "$TMPDIR/t.txt" && printf '%s|%s|%s|%s' "$LC_ALL" "$TZ" "$HOME" "$TMPDIR""#
        );
        let obs = observe_script(&script, dir.path()).expect("observe");
        assert_eq!(obs.exit_code, 0);
        assert_eq!(obs.stdout, "C|UTC|<RA2_HOME>|<RA2_TMP>");
        assert_eq!(
            obs.files,
            vec![("//HOME/h.txt".to_string(), b"h\n".to_vec())]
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

    #[test]
    fn test_ra2_purify_and_check_equivalence_passes_on_equivalent_script() {
        let script = "mkdir out\necho hello > out/msg.txt\necho done\n";
        let findings = purify_and_check_equivalence(
            script,
            crate::bash_transpiler::PurificationOptions::default(),
            SandboxIsolation::EnvAndDirOnly,
        )
        .expect("purify equivalence run");
        assert!(findings.is_empty(), "unexpected findings: {findings:?}");
    }

    #[test]
    fn test_ra2_purify_and_check_equivalence_catches_planted_mutations() {
        let original = "mkdir out\necho hello > out/msg.txt\necho done\n";
        let ast = crate::bash_parser::BashParser::new(original)
            .expect("parser")
            .parse()
            .expect("parse");
        let purified_ast = crate::bash_transpiler::Purifier::new(
            crate::bash_transpiler::PurificationOptions::default(),
        )
        .purify(&ast)
        .expect("purify");
        let purified = crate::bash_parser::codegen::generate_purified_bash(&purified_ast);

        // Positive control on real generated purified output.
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert!(equivalence_run(original, &purified, a.path(), b.path())
            .expect("run")
            .is_empty());

        // Planted stdout mutation on purified output.
        let mutated_stdout = purified.replace("done", "mutated");
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(original, &mutated_stdout, a.path(), b.path()).expect("run"),
            vec!["stdout differs"]
        );

        // Planted exit-code mutation on purified output.
        let mutated_exit = format!("{purified}\nexit 7\n");
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(original, &mutated_exit, a.path(), b.path()).expect("run"),
            vec!["exit code differs"]
        );

        // Planted file-content mutation on purified output.
        let mutated_file = purified.replace("hello", "tampered");
        let a = tempfile::tempdir().expect("tempdir");
        let b = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            equivalence_run(original, &mutated_file, a.path(), b.path()).expect("run"),
            vec!["files written differ"]
        );
    }

    #[test]
    fn test_ra2_purify_and_check_equivalence_refuses_parse_and_purify_errors() {
        let opts = crate::bash_transpiler::PurificationOptions::default();

        // Lexer error (unterminated quote) -> InvalidData.
        let lex_err = purify_and_check_equivalence(
            "echo 'unterminated",
            opts.clone(),
            SandboxIsolation::EnvAndDirOnly,
        )
        .expect_err("unterminated quote must fail closed");
        assert_eq!(lex_err.kind(), std::io::ErrorKind::InvalidData);

        // Syntax error -> InvalidData.
        let syntax_err = purify_and_check_equivalence(
            "if then fi",
            opts.clone(),
            SandboxIsolation::EnvAndDirOnly,
        )
        .expect_err("invalid syntax must fail closed");
        assert_eq!(syntax_err.kind(), std::io::ErrorKind::InvalidData);

        // Non-deterministic construct refused when remove_non_deterministic=false & strict=true.
        let strict_opts = crate::bash_transpiler::PurificationOptions {
            remove_non_deterministic: false,
            strict_idempotency: true,
            ..opts
        };
        let nd_err = purify_and_check_equivalence(
            "x=$RANDOM\necho \"$x\"\n",
            strict_opts,
            SandboxIsolation::EnvAndDirOnly,
        )
        .expect_err("non-deterministic $RANDOM must fail closed");
        assert_eq!(nd_err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn test_ra2_network_namespace_unsupported_error_kind() {
        let err = unsupported_network_namespace_error();
        assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
        assert!(err.to_string().contains("Linux unshare -r -n"));
    }

    #[cfg(target_os = "linux")]
    fn expected_unshare_denial_kind(has_binary: bool) -> std::io::ErrorKind {
        if has_binary {
            std::io::ErrorKind::PermissionDenied
        } else {
            std::io::ErrorKind::NotFound
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_ra2_unshare_launcher_pins_user_and_network_flags() {
        assert_eq!(UNSHARE_LAUNCHER, ("unshare", &["-r", "-n", "--"][..]));
        assert_eq!(
            expected_unshare_denial_kind(true),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            expected_unshare_denial_kind(false),
            std::io::ErrorKind::NotFound
        );
    }

    #[cfg(target_os = "linux")]
    fn verify_network_namespace_mode(
        available: bool,
        launcher: (&str, &[&str]),
        expected_err: std::io::ErrorKind,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        if available {
            let host_listener =
                std::net::TcpListener::bind("127.0.0.1:0").expect("bind host loopback listener");
            let port = host_listener.local_addr().expect("local_addr").port();
            let host_tcp_entry = format!("{:08X}:{port:04X}", u32::from_ne_bytes([127, 0, 0, 1]));
            let host_proc_tcp = std::fs::read_to_string("/proc/net/tcp").expect("read host tcp");
            assert!(
                host_proc_tcp.contains(&host_tcp_entry),
                "host /proc/net/tcp must show bound loopback listener {host_tcp_entry}"
            );

            let obs = observe_script_with_launcher(
                "cat /proc/net/dev; echo ---TCP---; cat /proc/net/tcp",
                dir.path(),
                SandboxIsolation::NetworkNamespace,
                launcher,
            )
            .expect("network namespace observe");
            assert_eq!(obs.exit_code, 0);
            assert!(
                obs.files.is_empty(),
                "internal entered marker must never leak into Observed::files: {:?}",
                obs.files
            );
            if launcher == UNSHARE_LAUNCHER {
                let (dev_part, tcp_part) = obs
                    .stdout
                    .split_once("---TCP---\n")
                    .expect("expected ---TCP--- separator");
                let ifaces: Vec<&str> = dev_part
                    .lines()
                    .skip(2)
                    .filter_map(|line| line.split(':').next())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                assert_eq!(
                    ifaces,
                    vec!["lo"],
                    "isolated network namespace must expose only lo, got: {ifaces:?}"
                );
                assert!(
                    !tcp_part.contains(&host_tcp_entry),
                    "host loopback TCP listener {host_tcp_entry} must not be visible inside NetworkNamespace"
                );
                let findings = purify_and_check_equivalence(
                    "mkdir d\necho ok > d/f.txt\necho hi\n",
                    crate::bash_transpiler::PurificationOptions::default(),
                    SandboxIsolation::NetworkNamespace,
                )
                .expect("purify equivalence under NetworkNamespace");
                assert!(findings.is_empty(), "unexpected findings: {findings:?}");

                let a = tempfile::tempdir().expect("tempdir");
                let b = tempfile::tempdir().expect("tempdir");
                let diff = equivalence_run_with_isolation(
                    "echo a > f; echo 1; exit 0",
                    "echo b > f; echo 2; exit 3",
                    a.path(),
                    b.path(),
                    SandboxIsolation::NetworkNamespace,
                )
                .expect("planted diff under NetworkNamespace");
                assert_eq!(
                    diff,
                    vec![
                        "stdout differs",
                        "exit code differs",
                        "files written differ"
                    ]
                );
            }
            drop(host_listener);
        } else {
            let err = observe_script_with_launcher(
                "echo leaked > leaked.txt",
                dir.path(),
                SandboxIsolation::NetworkNamespace,
                launcher,
            )
            .expect_err("unavailable NetworkNamespace must fail closed");
            assert_eq!(
                err.kind(),
                expected_err,
                "expected {expected_err:?} on unshare denial, got: {err:?}"
            );
            assert!(
                !dir.path().join("leaked.txt").exists(),
                "script must not execute when NetworkNamespace fails to enter"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_ra2_network_namespace_fail_closed_and_entered_launcher_paths() {
        let dir = tempfile::tempdir().expect("tempdir");

        // Missing launcher binary -> NotFound, script never runs.
        assert!(!network_namespace_available_with((
            "/nonexistent-ra2-unshare-bin",
            &["-r", "-n", "--"],
        )));
        let err = observe_script_with_launcher(
            "echo leaked > leaked.txt",
            dir.path(),
            SandboxIsolation::NetworkNamespace,
            ("/nonexistent-ra2-unshare-bin", &["-r", "-n", "--"]),
        )
        .expect_err("missing unshare must fail closed");
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
        assert!(!dir.path().join("leaked.txt").exists());

        // Launcher exiting non-zero with empty stderr without entering namespace -> PermissionDenied.
        let err_empty = observe_script_with_launcher(
            "echo leaked > leaked.txt",
            dir.path(),
            SandboxIsolation::NetworkNamespace,
            ("false", &[]),
        )
        .expect_err("refused unshare without marker must fail closed");
        assert_eq!(err_empty.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(err_empty.to_string().contains("status Some(1)"));
        assert!(!dir.path().join("leaked.txt").exists());

        // Launcher exiting non-zero with stderr detail via system `sh` (no freshly written
        // executable file, avoiding any multithreaded Linux ETXTBSY race) -> PermissionDenied.
        let err_detail = observe_script_with_launcher(
            "echo leaked > leaked.txt",
            dir.path(),
            SandboxIsolation::NetworkNamespace,
            (
                "sh",
                &[
                    "-c",
                    "echo 'unshare: Operation not permitted' >&2; exit 1",
                    "_",
                ],
            ),
        )
        .expect_err("refused unshare with stderr must fail closed");
        assert_eq!(err_detail.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(err_detail
            .to_string()
            .contains("unshare: Operation not permitted"));
        assert!(!dir.path().join("leaked.txt").exists());

        // Deterministic pass-through launcher (`env`) exercises marker creation, inner
        // `exec sh -c "$1"`, non-leakage of `.ra2-ns-entered`, and non-zero script exit
        // preservation even inside unprivileged Docker CI where `unshare(2)` returns EPERM.
        verify_network_namespace_mode(true, ("env", &[]), std::io::ErrorKind::PermissionDenied);
        verify_network_namespace_mode(false, ("false", &[]), std::io::ErrorKind::PermissionDenied);

        let nonzero = observe_script_with_launcher(
            "echo out > f.txt; echo hi; exit 9",
            dir.path(),
            SandboxIsolation::NetworkNamespace,
            ("env", &[]),
        )
        .expect("entered script exiting non-zero returns Observed, not Err");
        assert_eq!(nonzero.exit_code, 9);
        assert_eq!(nonzero.stdout, "hi\n");
        assert_eq!(nonzero.files, vec![("f.txt".to_owned(), b"out\n".to_vec())]);

        // Script deleting the internal marker fails closed with PermissionDenied (never false PASS).
        let deleted_marker_dir = tempfile::tempdir().expect("tempdir");
        let deleted_err = observe_script_with_launcher(
            "rm -f \"$HOME/../.ra2-ns-entered\"",
            deleted_marker_dir.path(),
            SandboxIsolation::NetworkNamespace,
            ("env", &[]),
        )
        .expect_err("deleting entered marker must fail closed");
        assert_eq!(deleted_err.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_ra2_network_namespace_live_isolation_or_fail_closed() {
        let has_unshare = ["/usr/bin/unshare", "/bin/unshare"]
            .into_iter()
            .any(|p| std::path::Path::new(p).exists());
        verify_network_namespace_mode(
            network_namespace_available(),
            UNSHARE_LAUNCHER,
            expected_unshare_denial_kind(has_unshare),
        );
    }
}
