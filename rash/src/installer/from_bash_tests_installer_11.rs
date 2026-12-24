#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use super::*;
use crate::installer::InstallerSpec;

/// The interpreter and the text of the only step, as `installer run` reads them
fn step(script: &str) -> (String, String) {
    let project = convert_bash_to_installer(script, "demo").unwrap();
    let mut spec = InstallerSpec::parse(&project.installer_toml).unwrap();
    assert_eq!((spec.step.len(), project.stats.steps_generated), (1, 1));
    assert_eq!(project.templates.len(), 1);
    assert_eq!(project.templates[0].name, "script.sh");
    assert_eq!(project.templates[0].content, script);
    let step = spec.step.remove(0).script.unwrap();
    (step.interpreter, step.content)
}

#[test]
fn test_1417_the_step_runs_a_copy_with_the_shell_of_the_first_line() {
    for (first, shell) in [
        ("#!/bin/bash", "bash"),
        ("#!/bin/sh", "sh"),
        ("#! /usr/bin/env bash", "bash"),
        ("#!/bin/dash", "dash"),
        ("# no shell", "bash"),
        ("", "bash"),
    ] {
        let script = format!("{first}\r\necho '\"\"\"' \\\n  \"$(date)\" # \t'''\n");
        let expected = (shell.to_string(), format!("{shell} script.sh"));
        assert_eq!(step(&script), expected, "{first}");
    }
    assert_eq!(step(""), ("bash".to_string(), "bash script.sh".to_string()));
}

#[test]
fn test_1417_another_shell_or_an_option_is_refused() {
    for (first, reason) in [
        ("#!/usr/bin/python3", "only converts scripts for bash, sh and dash"),
        ("#!/usr/bin/env zsh", "only converts scripts for bash, sh and dash"),
        ("#!", "only converts scripts for bash, sh and dash"),
        ("#!/bin/bash -e", "`-e` in the first line `#!/bin/bash -e` would get lost"),
    ] {
        let error = convert_bash_to_installer(&format!("{first}\ntrue\n"), "demo");
        let error = error.unwrap_err().to_string();
        assert!(error.contains(reason), "{first}: {error}");
    }
}

#[test]
fn test_INSTALLER_115_convert_generates_valid_toml() {
    let project = convert_bash_to_installer("apt-get update\n", "a \"b\" \\ c").unwrap();
    let spec = InstallerSpec::parse(&project.installer_toml).unwrap();
    assert_eq!(spec.installer.name, "a \"b\" \\ c");
}

#[test]
fn test_INSTALLER_115_warnings() {
    let warnings = |script: &str| convert_bash_to_installer(script, "demo").unwrap().warnings;
    let script = "sudo systemctl stop a\neval \"$command\"\necho $RANDOM\necho $$\nread -r a\n";
    let expected = [
        "Sudo command may need manual review: sudo systemctl stop a",
        "eval usage detected - potential security risk: eval \"$command\"",
        "Non-deterministic pattern detected: echo $RANDOM",
        "Non-deterministic pattern detected: echo $$",
        "`installer run` gives the script no input: read -r a",
    ];
    assert_eq!(warnings(script), expected);
    assert_eq!(warnings("# eval\napt-get install -y already\n"), [""; 0]);
}

#[test]
fn test_INSTALLER_115_stats() {
    let script = "sudo apt install -y a\napt-get install -y b\nsudo reboot\necho apt install\n";
    let stats = convert_bash_to_installer(script, "demo").unwrap().stats;
    assert_eq!((stats.apt_installs, stats.sudo_patterns), (2, 2));
}

#[test]
fn test_convert_file_to_project_creates_structure() {
    let folder = tempfile::tempdir().unwrap();
    let script = folder.path().join("deploy.sh");
    std::fs::write(&script, "#!/bin/bash\r\nmkdir -p /var/www").unwrap();
    let project = folder.path().join("my-installer");
    let result = convert_file_to_project(&script, &project).unwrap();
    assert!(project.join("templates").is_dir() && project.join("tests").is_dir());
    let read = |path| std::fs::read_to_string(path).unwrap();
    assert_eq!(read(project.join("script.sh")), read(script));
    assert_eq!(read(project.join("installer.toml")), result.installer_toml);
    assert!(result.installer_toml.contains("name = \"my-installer\""));
}

/// `from-bash deploy.sh -o .` replaced a helper of the user named `script.sh`
#[test]
fn test_1417_a_file_of_the_user_is_not_overwritten() {
    for name in ["script.sh", "installer.toml"] {
        let folder = tempfile::tempdir().unwrap();
        let (script, own) = (folder.path().join("deploy.sh"), folder.path().join(name));
        std::fs::write(&script, "./script.sh\n").unwrap();
        std::fs::write(&own, "of the user").unwrap();
        let error = convert_file_to_project(&script, folder.path()).unwrap_err();
        assert!(error.to_string().contains(&format!("{name} already exists")), "{error}");
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "of the user");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn test_1417_a_link_is_not_followed_and_a_repeated_run_is_fine() {
    let folder = tempfile::tempdir().unwrap();
    let (script, project) = (folder.path().join("deploy.sh"), folder.path().join("project"));
    std::fs::write(&script, "true\n").unwrap();
    convert_file_to_project(&script, &project).unwrap();
    convert_file_to_project(&script, &project).unwrap();

    let linked = folder.path().join("linked");
    std::fs::create_dir(&linked).unwrap();
    std::os::unix::fs::symlink("../elsewhere", linked.join("script.sh")).unwrap();
    convert_file_to_project(&script, &linked).unwrap_err();
    assert!(!folder.path().join("elsewhere").exists());
}

#[test]
fn test_convert_file_to_project_missing_input() {
    let folder = tempfile::tempdir().unwrap();
    let result = convert_file_to_project(Path::new("/nonexistent/file.sh"), folder.path());
    assert!(result.unwrap_err().to_string().contains("Failed to read"));
}
