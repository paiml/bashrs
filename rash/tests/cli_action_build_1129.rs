//! paiml/bashrs#1129: `bashrs action build` applies the same allowlist
//! (`contracts/gates/allowlist.yaml`, relative to the current directory) that
//! `gate build` applies to measure steps, before it writes anything.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use tempfile::TempDir;

#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

const ALLOWLIST: &str = "schema: gate-allowlist/v1\nbins:\n  m: {flags: [\"-x\"]}\n  git:\n    subcommands:\n      rev-parse: {flags: [\"--short\"]}\n";

fn root(allowlist: Option<&str>) -> TempDir {
    let r = TempDir::new().unwrap();
    if let Some(text) = allowlist {
        let dir = r.path().join("contracts").join("gates");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("allowlist.yaml"), text).unwrap();
    }
    r
}

/// An action contract whose steps are given as YAML flow sequences: (bin, args).
fn contract(dir: &Path, steps: &[(&str, &str)]) -> std::path::PathBuf {
    let mut text = String::from("schema: action-contract/v1\ndoes: build the bundle\nsteps:\n");
    for (i, (bin, args)) in steps.iter().enumerate() {
        text.push_str(&format!(
            "  - {{id: s{i}, bin: {bin}, args: {args}, timeout_s: 10}}\n"
        ));
    }
    text.push_str("guarded_by: [ship-gate]\n");
    let p = dir.join("bundle.yaml");
    std::fs::write(&p, text).unwrap();
    p
}

fn build(cwd: &Path, c: &Path, out: &Path) -> assert_cmd::assert::Assert {
    bashrs_cmd()
        .current_dir(cwd)
        .args(["action", "build"])
        .arg(c)
        .arg("-o")
        .arg(out)
        .assert()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn test_1129_rm_step_refused_names_binary_and_writes_nothing() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), &[("rm", "[-rf, x]")]);
    let out = d.path().join("bundle.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("error: "))
        .stderr(predicates::str::contains("rm"));
    assert!(!out.exists());
    assert_eq!(entries(d.path()), ["bundle.yaml"]);
}

#[test]
fn test_1129_refusal_leaves_existing_output_byte_identical() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), &[("rm", "[-rf, x]")]);
    let out = d.path().join("bundle.sh");
    std::fs::write(&out, "keep\n").unwrap();
    build(r.path(), &c, &out).failure();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "keep\n");
    assert_eq!(entries(d.path()), ["bundle.sh", "bundle.yaml"]);
}

#[test]
fn test_1129_bad_step_refused_at_every_position() {
    let good = ("m", "[-x, a]");
    let bad = ("rm", "[-rf, x]");
    for pos in 0..3 {
        let steps: Vec<(&str, &str)> = (0..3).map(|i| if i == pos { bad } else { good }).collect();
        let r = root(Some(ALLOWLIST));
        let d = TempDir::new().unwrap();
        let c = contract(d.path(), &steps);
        let out = d.path().join("bundle.sh");
        build(r.path(), &c, &out)
            .failure()
            .stderr(predicates::str::contains(format!("step `s{pos}`")))
            .stderr(predicates::str::contains("rm"));
        assert!(!out.exists(), "position {pos} must not write a file");
    }
}

#[test]
fn test_1129_listed_bin_with_unlisted_flag_refused() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), &[("m", "[--evil, a]")]);
    let out = d.path().join("bundle.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("--evil"));
    assert!(!out.exists());
}

#[test]
fn test_1129_listed_steps_still_build() {
    let r = root(Some(ALLOWLIST));
    let d = TempDir::new().unwrap();
    let c = contract(
        d.path(),
        &[("m", "[-x, a]"), ("git", "[rev-parse, --short, HEAD]")],
    );
    let out = d.path().join("bundle.sh");
    build(r.path(), &c, &out).success();
    assert!(out.exists());
}

#[test]
fn test_1129_missing_allowlist_refused_with_no_file() {
    let r = root(None);
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), &[("m", "[-x, a]")]);
    let out = d.path().join("bundle.sh");
    build(r.path(), &c, &out)
        .failure()
        .stderr(predicates::str::contains("allowlist.yaml"));
    assert!(!out.exists());
}

const MARKED: &str = "schema: gate-allowlist/v1\nbins:\n  cp: {flags: [], writes: {operands: last}}\n  dd: {flags: [], writes: {prefixes: [\"of=\"]}}\n  touch: {flags: []}\n  grep: {flags: [\"-oE\"]}\n";

/// Build one step with `side_effects.paths: [out/file]`; the script is written or stderr is returned.
fn build_declared(step: (&str, &str)) -> Result<(), String> {
    let r = root(Some(MARKED));
    let d = TempDir::new().unwrap();
    let c = contract(d.path(), &[step]);
    let text = std::fs::read_to_string(&c).unwrap();
    std::fs::write(&c, text + "side_effects: {paths: [out/file]}\n").unwrap();
    let out = d.path().join("bundle.sh");
    let done = build(r.path(), &c, &out);
    let done = done.get_output();
    assert_eq!(done.status.success(), out.exists());
    if done.status.success() {
        return Ok(());
    }
    assert_eq!(done.status.code(), Some(1));
    assert_eq!(entries(d.path()), ["bundle.yaml"]);
    Err(String::from_utf8_lossy(&done.stderr).into_owned())
}

#[test]
fn test_1129_marked_write_builds_only_when_declared() {
    for (bin, args) in [("cp", "[a, OUT]"), ("dd", "[if=a, of=OUT]")] {
        assert_eq!(
            build_declared((bin, &args.replace("OUT", "out/file"))),
            Ok(())
        );
        let refusal = build_declared((bin, &args.replace("OUT", "out/other"))).unwrap_err();
        assert!(
            refusal.contains("`out/other`, which is not declared"),
            "{refusal}"
        );
    }
}

#[test]
fn test_1129_unmarked_writer_refused_and_writes_nothing() {
    let refusal = build_declared(("touch", "[out/file]")).unwrap_err();
    assert!(refusal.contains("`touch` writes files"), "{refusal}");
}

/// #1099: `-o` of `grep` prints the match; it does not name an output file.
#[test]
fn test_1099_grep_only_matching_is_not_an_output() {
    assert_eq!(build_declared(("grep", "[\"-oE\", x, out/other]")), Ok(()));
}
