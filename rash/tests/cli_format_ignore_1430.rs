#![allow(clippy::unwrap_used)]
//! Integration tests for `bashrs format` `ignore_patterns` handling (paiml/bashrs#1430).

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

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
fn test_1430_format_leaves_ignored_files() {
    let messy = "#!/bin/sh\nif true; then\necho a\nfi\n";
    let folder = folder_with(&[
        ("a.sh", messy),
        ("b.sh", messy),
        (".bashrs-fmt.toml", "ignore_patterns = [\"a.*\"]\n"),
    ]);
    let read = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
    bashrs(folder.path(), &["format", "a.sh", "b.sh"])
        .success()
        .stderr(predicate::str::contains("a.sh is left as it is"));
    assert_eq!(read("a.sh"), messy);
    assert_ne!(read("b.sh"), messy);

    fs::write(
        folder.path().join(".bashrs-fmt.toml"),
        "ignore_patterns = [\"a[\"]\n",
    )
    .unwrap();
    bashrs(folder.path(), &["format", "a.sh"])
        .failure()
        .stderr(predicate::str::contains("ignore_patterns: `a[`"));
    assert_eq!(read("a.sh"), messy);
}

#[test]
fn test_1430_format_ignores_absolute_parent_and_symlinks_and_fails_missing() {
    let messy = "#!/bin/sh\nif true; then\necho a\nfi\n";
    let folder = folder_with(&[
        ("a.sh", messy),
        ("real.sh", messy),
        (
            ".bashrs-fmt.toml",
            "ignore_patterns = [\"vendor/**\", \"*.bats\"]\nquote_variables = true\n",
        ),
    ]);
    fs::create_dir_all(folder.path().join("vendor")).unwrap();
    let vendor_file = folder.path().join("vendor/x.sh");
    fs::write(&vendor_file, messy).unwrap();

    // Absolute path to ignored file is left untouched
    let abs = vendor_file.to_string_lossy().into_owned();
    bashrs(folder.path(), &["format", &abs])
        .success()
        .stderr(predicate::str::contains("is left as it is"));
    assert_eq!(fs::read_to_string(&vendor_file).unwrap(), messy);

    // ../<dirname>/vendor/x.sh path to ignored file is left untouched
    let dir_name = folder.path().file_name().unwrap().to_string_lossy();
    let dotdot = format!("../{dir_name}/vendor/x.sh");
    bashrs(folder.path(), &["format", &dotdot])
        .success()
        .stderr(predicate::str::contains("is left as it is"));
    assert_eq!(fs::read_to_string(&vendor_file).unwrap(), messy);

    // Symlinked file matching *.bats and symlinked folder matching vendor/** stay untouched
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link_bats = folder.path().join("link.bats");
        symlink(folder.path().join("real.sh"), &link_bats).unwrap();
        let abs_link = link_bats.to_string_lossy().into_owned();
        for arg in ["link.bats", abs_link.as_str()] {
            bashrs(folder.path(), &["format", arg])
                .success()
                .stderr(predicate::str::contains("is left as it is"));
            assert_eq!(
                fs::read_to_string(folder.path().join("real.sh")).unwrap(),
                messy
            );
        }

        let ext = folder_with(&[("ext.sh", messy)]);
        fs::remove_dir_all(folder.path().join("vendor")).unwrap();
        symlink(ext.path(), folder.path().join("vendor")).unwrap();
        let abs_v = folder
            .path()
            .join("vendor/ext.sh")
            .to_string_lossy()
            .into_owned();
        for arg in ["vendor/ext.sh", abs_v.as_str()] {
            bashrs(folder.path(), &["format", arg])
                .success()
                .stderr(predicate::str::contains("is left as it is"));
            assert_eq!(
                fs::read_to_string(ext.path().join("ext.sh")).unwrap(),
                messy
            );
        }

        // Symlinked project root + symlinked ignored vendor dir (matches macOS /var -> /private/var)
        let alias_root = TempDir::new().unwrap();
        let proj_alias = alias_root.path().join("proj");
        symlink(folder.path(), &proj_alias).unwrap();
        let alias_v = proj_alias
            .join("vendor/ext.sh")
            .to_string_lossy()
            .into_owned();
        bashrs(folder.path(), &["format", &alias_v])
            .success()
            .stderr(predicate::str::contains("is left as it is"));
        assert_eq!(
            fs::read_to_string(ext.path().join("ext.sh")).unwrap(),
            messy
        );

        // Path-qualified pattern on symlinked file under symlinked project root
        fs::create_dir_all(folder.path().join("sub")).unwrap();
        fs::write(
            folder.path().join(".bashrs-fmt.toml"),
            "ignore_patterns = [\"vendor/**\", \"*.bats\", \"sub/*.sh\"]\nquote_variables = true\n",
        )
        .unwrap();
        let sub_link = folder.path().join("sub/link.sh");
        symlink(folder.path().join("real.sh"), &sub_link).unwrap();
        let alias_sub_link = proj_alias
            .join("sub/link.sh")
            .to_string_lossy()
            .into_owned();
        bashrs(folder.path(), &["format", &alias_sub_link])
            .success()
            .stderr(predicate::str::contains("is left as it is"));
        assert_eq!(
            fs::read_to_string(folder.path().join("real.sh")).unwrap(),
            messy
        );
    }

    // Ancestor dir named `test` must not cause `**/test/**` to ignore `$PWD/src/main.sh`
    let ancestor_root = TempDir::new().unwrap();
    let proj_in_test = ancestor_root.path().join("test/myproj");
    fs::create_dir_all(proj_in_test.join("src")).unwrap();
    fs::write(
        proj_in_test.join(".bashrs-fmt.toml"),
        "ignore_patterns = [\"**/test/**\"]\n",
    )
    .unwrap();
    let main_sh = proj_in_test.join("src/main.sh");
    fs::write(&main_sh, messy).unwrap();
    let abs_main = main_sh.to_string_lossy().into_owned();
    bashrs(&proj_in_test, &["format", &abs_main]).success();
    assert_ne!(fs::read_to_string(&main_sh).unwrap(), messy);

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
    fs::write(&sub_main, messy).unwrap();
    fs::write(&sub_skip, messy).unwrap();
    bashrs(sub_root.path(), &["format", "sub/main.sh", "sub/skip.sh"])
        .success()
        .stderr(predicate::str::contains("sub/.bashrs-fmt.toml"));
    assert_ne!(fs::read_to_string(&sub_main).unwrap(), messy);
    assert_eq!(fs::read_to_string(&sub_skip).unwrap(), messy);

    // Unused-setting note is printed once per formatted file, not twice
    bashrs(folder.path(), &["format", "a.sh"])
        .success()
        .stderr(predicate::str::contains("`quote_variables` has no effect").count(1));

    // Nonexistent file matching ignore_patterns still fails (both normal and --check)
    for args in [
        &["format", "nothere.bats"][..],
        &["format", "--check", "nothere.bats"][..],
        &["format", "vendor/nothere.sh"][..],
    ] {
        bashrs(folder.path(), args)
            .failure()
            .stderr(predicate::str::contains("Failed to read"));
    }
}
