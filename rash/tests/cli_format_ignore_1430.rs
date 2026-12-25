#![allow(clippy::unwrap_used)]
//! Integration tests for `bashrs format` `ignore_patterns` handling (paiml/bashrs#1430).

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const MESSY: &str = "#!/bin/sh\nif true; then\necho a\nfi\n";

fn bashrs(folder: &Path, arguments: &[&str]) -> assert_cmd::assert::Assert {
    Command::new(assert_cmd::cargo::cargo_bin!("bashrs"))
        .current_dir(folder)
        .env("HOME", folder)
        .args(arguments)
        .assert()
}

fn folder_with(files: &[(&str, &str)]) -> TempDir {
    let folder = TempDir::new().unwrap();
    for (name, text) in files {
        fs::write(folder.path().join(name), text).unwrap();
    }
    folder
}

#[test]
fn test_1430_format_leaves_ignored_files_and_rejects_bad_globs() {
    let folder = folder_with(&[
        ("a.sh", MESSY),
        ("b.sh", MESSY),
        (".bashrs-fmt.toml", "ignore_patterns = [\"a.*\"]\n"),
    ]);
    let read = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
    bashrs(folder.path(), &["format", "a.sh", "b.sh"])
        .success()
        .stderr(predicate::str::contains("a.sh is left as it is"));
    assert_eq!(read("a.sh"), MESSY);
    assert_ne!(read("b.sh"), MESSY);

    fs::write(
        folder.path().join(".bashrs-fmt.toml"),
        "ignore_patterns = [\"a[\"]\n",
    )
    .unwrap();
    bashrs(folder.path(), &["format", "a.sh"])
        .failure()
        .stderr(predicate::str::contains("ignore_patterns: `a[`"));
    assert_eq!(read("a.sh"), MESSY);
}

#[test]
fn test_1430_format_ignores_relative_absolute_parent_and_subdir_config() {
    let folder = folder_with(&[
        ("a.sh", MESSY),
        (
            ".bashrs-fmt.toml",
            "ignore_patterns = [\"vendor/**\", \"*.bats\"]\nquote_variables = true\n",
        ),
    ]);
    fs::create_dir_all(folder.path().join("vendor")).unwrap();
    let vendor_file = folder.path().join("vendor/x.sh");
    fs::write(&vendor_file, MESSY).unwrap();

    // Relative, absolute, and ../<dirname>/... paths to an ignored file stay untouched
    let abs = vendor_file.to_string_lossy().into_owned();
    let dir_name = folder.path().file_name().unwrap().to_string_lossy();
    let dotdot = format!("../{dir_name}/vendor/x.sh");
    for arg in ["vendor/x.sh", abs.as_str(), dotdot.as_str()] {
        bashrs(folder.path(), &["format", arg])
            .success()
            .stderr(predicate::str::contains("is left as it is"));
        assert_eq!(fs::read_to_string(&vendor_file).unwrap(), MESSY);
    }

    // Unused-setting note is printed once per formatted file, not twice
    bashrs(folder.path(), &["format", "a.sh"])
        .success()
        .stderr(predicate::str::contains("`quote_variables` has no effect").count(1));

    // Ancestor dir named `test` must not cause `**/test/**` to ignore project or sibling files
    let ancestor_root = TempDir::new().unwrap();
    let proj_in_test = ancestor_root.path().join("test/myproj");
    fs::create_dir_all(proj_in_test.join("src")).unwrap();
    fs::write(
        proj_in_test.join(".bashrs-fmt.toml"),
        "ignore_patterns = [\"**/test/**\"]\n",
    )
    .unwrap();
    let main_sh = proj_in_test.join("src/main.sh");
    fs::write(&main_sh, MESSY).unwrap();
    let abs_main = main_sh.to_string_lossy().into_owned();
    bashrs(&proj_in_test, &["format", &abs_main]).success();
    assert_ne!(fs::read_to_string(&main_sh).unwrap(), MESSY);

    let sibling_proj = ancestor_root.path().join("test/otherproj/src");
    fs::create_dir_all(&sibling_proj).unwrap();
    let sibling_sh = sibling_proj.join("main.sh");
    fs::write(&sibling_sh, MESSY).unwrap();
    let abs_sibling = sibling_sh.to_string_lossy().into_owned();
    bashrs(&proj_in_test, &["format", &abs_sibling]).success();
    assert_ne!(fs::read_to_string(&sibling_sh).unwrap(), MESSY);

    // Subdirectory config `sub/.bashrs-fmt.toml` with `sub/**` formats `sub/main.sh` and ignores `sub/skip.sh`
    let sub_root = TempDir::new().unwrap();
    fs::create_dir_all(sub_root.path().join("sub")).unwrap();
    fs::write(
        sub_root.path().join("sub/.bashrs-fmt.toml"),
        "ignore_patterns = [\"sub/**\", \"skip.sh\"]\n",
    )
    .unwrap();
    let sub_main = sub_root.path().join("sub/main.sh");
    let sub_skip = sub_root.path().join("sub/skip.sh");
    fs::write(&sub_main, MESSY).unwrap();
    fs::write(&sub_skip, MESSY).unwrap();
    bashrs(sub_root.path(), &["format", "sub/main.sh", "sub/skip.sh"])
        .success()
        .stderr(predicate::str::contains("sub/.bashrs-fmt.toml"));
    assert_ne!(fs::read_to_string(&sub_main).unwrap(), MESSY);
    assert_eq!(fs::read_to_string(&sub_skip).unwrap(), MESSY);

    // --check on an existing ignored messy file exits 0 without modifying it
    bashrs(sub_root.path(), &["format", "--check", "sub/skip.sh"]).success();
}

#[test]
fn test_1430_format_fails_missing_files_and_directories_before_ignore() {
    let folder = folder_with(&[(
        ".bashrs-fmt.toml",
        "ignore_patterns = [\"vendor/**\", \"*.bats\", \"*\"]\n",
    )]);
    for args in [
        &["format", "nothere.bats"][..],
        &["format", "--check", "nothere.bats"][..],
        &["format", "vendor/nothere.sh"][..],
    ] {
        bashrs(folder.path(), args)
            .failure()
            .stderr(predicate::str::contains("Failed to read"));
    }
    bashrs(folder.path(), &["format", "."])
        .failure()
        .stderr(predicate::str::contains("Is a directory"));
}

#[cfg(unix)]
#[test]
fn test_1430_format_canonical_symlink_resolution() {
    use std::os::unix::fs::symlink;

    let folder = folder_with(&[(
        ".bashrs-fmt.toml",
        "ignore_patterns = [\"vendor/**\", \"*.bats\"]\n",
    )]);
    fs::create_dir_all(folder.path().join("vendor")).unwrap();
    fs::create_dir_all(folder.path().join("src/sub")).unwrap();
    let vendor_file = folder.path().join("vendor/x.sh");
    fs::write(&vendor_file, MESSY).unwrap();

    // Symlinked project root, self-symlink, and symlink pointing into vendor/ are all ignored
    let alias_root = TempDir::new().unwrap();
    let proj_alias = alias_root.path().join("proj");
    symlink(folder.path(), &proj_alias).unwrap();
    symlink(".", folder.path().join("self_link")).unwrap();
    symlink("vendor/x.sh", folder.path().join("link_to_vendor.sh")).unwrap();

    let alias_v = proj_alias
        .join("vendor/x.sh")
        .to_string_lossy()
        .into_owned();
    for arg in [
        alias_v.as_str(),
        "self_link/vendor/x.sh",
        "link_to_vendor.sh",
    ] {
        bashrs(folder.path(), &["format", arg])
            .success()
            .stderr(predicate::str::contains("is left as it is"));
        assert_eq!(fs::read_to_string(&vendor_file).unwrap(), MESSY);
    }

    // Outside-project symlink whose target is a `.bats` file is ignored by basename pattern
    let ext = folder_with(&[("real.bats", MESSY)]);
    symlink(ext.path().join("real.bats"), folder.path().join("alias.sh")).unwrap();
    bashrs(folder.path(), &["format", "alias.sh"])
        .success()
        .stderr(predicate::str::contains("is left as it is"));
    assert_eq!(
        fs::read_to_string(ext.path().join("real.bats")).unwrap(),
        MESSY
    );

    // Symlinks escaping vendor/ via `..` resolve to src/main.sh and ARE formatted
    let src_main = folder.path().join("src/main.sh");
    fs::write(&src_main, MESSY).unwrap();
    symlink("../src/sub", folder.path().join("vendor/sub")).unwrap();
    bashrs(folder.path(), &["format", "vendor/sub/../main.sh"]).success();
    assert_ne!(fs::read_to_string(&src_main).unwrap(), MESSY);

    fs::write(&src_main, MESSY).unwrap();
    symlink("../src", folder.path().join("vendor/a")).unwrap();
    symlink("vendor/a/sub", folder.path().join("link")).unwrap();
    bashrs(folder.path(), &["format", "link/../main.sh"]).success();
    assert_ne!(fs::read_to_string(&src_main).unwrap(), MESSY);
}

#[test]
fn test_1430_should_ignore_backslashes_and_literal_separator() {
    use bashrs::bash_quality::FormatterConfig;
    let bs = FormatterConfig {
        ignore_patterns: vec![r"vendor\**".to_string(), "*.bats".to_string()],
        ..Default::default()
    };
    assert!(bs.should_ignore(r"vendor\x.sh"));
    assert!(bs.should_ignore(r"sub\link.bats"));
    assert!(!bs.should_ignore(r"src\main.sh"));

    let sep = FormatterConfig {
        ignore_patterns: vec!["scripts/*.sh".to_string(), "./*.sh".to_string()],
        ..Default::default()
    };
    assert!(sep.should_ignore("scripts/a.sh"));
    assert!(!sep.should_ignore("scripts/nested/a.sh"));
    assert!(sep.should_ignore("root.sh"));
    assert!(!sep.should_ignore("src/root.sh"));
}
