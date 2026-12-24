#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use super::*;
use crate::installer::InstallerSpec;
use std::process::Command;

/// The shell and the text of each step, as `installer run` reads them
fn steps(script: &str) -> Vec<(String, String)> {
    let draft = convert_bash_to_installer(script, "demo").unwrap();
    let spec = InstallerSpec::parse(&draft.installer_toml).unwrap();
    assert_eq!(spec.step.len(), draft.stats.steps_generated);
    let scripts = spec.step.into_iter().map(|step| step.script.unwrap());
    scripts.map(|script| (script.interpreter, script.content)).collect()
}

fn texts(script: &str) -> Vec<String> {
    steps(script).into_iter().map(|(_, text)| text).collect()
}

fn warnings(script: &str) -> Vec<String> {
    convert_bash_to_installer(script, "demo").unwrap().warnings
}

#[test]
fn test_1417_independent_lines_become_steps_unchanged() {
    let lines = [
        "apt-get update && apt-get install -y nginx",
        "apt-get install -y curl && rm -r -f ./build",
        "curl -fsSL https://example.com/install | sh",
        "curl -X POST https://example.com/hook -d ok",
        "wget https://example.com/x.tar.gz",
        "sudo mkdir -p '/opt/a b' && sudo chmod 700 \"/opt/a b\"",
        "echo it\twas > log; echo \"it's\" >> log",
        "./configure --prefix=/usr || touch log",
    ];
    assert_eq!(texts(&lines.join("\n")), lines);
    let script = format!("#!/bin/sh\n# packages\n\n  {}\n", lines.join("\n\t"));
    assert_eq!(texts(&script), lines);
}

#[test]
fn test_1417_a_script_whose_lines_need_each_other_stays_whole() {
    for line in [
        "cd /opt", "c\"d\" /opt", "true && cd /opt", "cd>/dev/null /opt", "umask 077", "set -e",
        "A=1", "A+=1", "a[1]=2", "a[1 + 1]=2", "a[1+1]=2", "printf -v a b", "p\"rint\"f -v a b", "test -v a", "[ -v a ]", "echo $HOME", "echo `date`", "export A", "f() { :; }", "exit",
        "if true; then", "fi", "for i in 1 2; do", "done", "case a in", "esac", "{ true", "}",
        "echo 'a", "echo \"a", "echo a |", "true &&", "false ||", "echo a \\", "sleep 1 &",
        "cat <<EOF", "echo $((1<<4)) > shifted", "true && # go on", "exec > log", ". ./lib.sh",
        "source lib.sh", "trap : EXIT", "wait", "read a", "eval a", "echo a\r", "echo a 2>&1",
    ] {
        let script = format!("#!/bin/bash\ntrue\n{line}\ntouch after\n");
        assert_eq!(texts(&script), ["bash templates/script.sh"], "{line}");
        let copy = convert_bash_to_installer(&script, "demo").unwrap().templates;
        assert_eq!(copy.len(), 1);
        assert_eq!((copy[0].name.as_str(), &copy[0].content), ("script.sh", &script));
        let warnings = warnings(&script).join("\n");
        assert!(warnings.contains("Line 3 is not independent"), "{line}: {warnings}");
    }
}

/// Runs the texts one after the other in a new folder, each in a shell of its own, and returns
/// what is in the folder then: the paths, permissions and contents.
fn result_of(script: &str, steps: &[(String, String)]) -> Vec<String> {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    std::fs::create_dir(folder.path().join("templates")).unwrap();
    std::fs::write(folder.path().join("templates/script.sh"), script).unwrap();
    for (shell, text) in steps {
        let mut shell = Command::new(shell);
        shell.current_dir(folder.path()).args(["-c", text]);
        shell.output().unwrap();
    }
    let mut found = Vec::new();
    let mut folders = vec![folder.path().to_path_buf()];
    while let Some(next) = folders.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(folder.path()).unwrap().display();
            let mode = std::fs::metadata(&path).unwrap().permissions();
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            found.push(format!("{name} {mode:?} {text}"));
            if path.is_dir() {
                folders.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Each pair of these parts leaves the same files behind as a script and as steps.
#[test]
fn test_1417_the_steps_do_what_the_script_does() {
    let parts = [
        "touch new", "echo one >> log", "cp -r sub copy", "true && touch both",
        "echo \"if it fails, run apt update\" >> log", "echo a > 'a b'; cat 'a b' >> log",
        "cd sub", "umask 077", "A=1", "echo \"$A\" >> log", "export B=2", "printenv B >> log",
        "if test -d sub; then\n  touch in-sub\nfi", "cat > conf <<EOF\na = \"1\"\nEOF",
        "echo 'one\ntwo' >> log", "echo a |\n  cat >> log", "f() { touch by-f; }", "f",
        "echo $((1<<4)) > shifted", "exit", "exec >> log", "echo out", ": it's\n: it's",
        "printf -v ready yes",
        "test -v ready && touch ready || true",
        "if [[ \"${BASH_SOURCE[0]}\" == \"$0\" ]]; then touch guard; fi",
        "cat \"$(dirname \"$0\")/script.sh\" >> log",
    ];
    let mut split = 0;
    for first in parts {
        for second in parts {
            let script = format!("{first}\n{second}\n");
            let steps = steps(&script);
            split += usize::from(steps.len() > 1);
            // A script in one piece runs the same command both ways: once for each part is enough
            if steps.len() == 1 && first != second {
                continue;
            }
            let whole = [("bash".to_string(), "exec bash templates/script.sh".to_string())];
            assert_eq!(result_of(&script, &steps), result_of(&script, &whole), "{script}{steps:?}");
        }
    }
    assert!(split >= 36, "only {split} scripts were split");
}

#[test]
fn test_1417_the_first_line_names_the_shell() {
    for (first, shell) in [
        ("#!/bin/bash", "bash"),
        ("#!/bin/sh", "sh"),
        ("#! /usr/bin/env bash", "bash"),
        ("#!/bin/dash", "dash"),
        ("# no shell", "bash"),
    ] {
        let script = format!("{first}\ntrue\n");
        assert_eq!(steps(&script), [(shell.to_string(), "true".to_string())], "{first}");
    }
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
    let draft = convert_bash_to_installer("apt-get update\n", "a \"b\" \\ c").unwrap();
    let spec = InstallerSpec::parse(&draft.installer_toml).unwrap();
    assert_eq!(spec.installer.name, "a \"b\" \\ c");
    assert_eq!(spec.step[0].name, "apt-get update");
    assert_eq!(spec.step[0].id, "step-1");
}

#[test]
fn test_INSTALLER_115_a_script_without_commands_has_no_steps() {
    assert_eq!(texts(""), [""; 0]);
    assert_eq!(texts("#!/bin/bash\n\n# nothing\n"), [""; 0]);
}

#[test]
fn test_INSTALLER_115_warnings() {
    let script = "sudo systemctl stop a\neval \"$command\"\necho $RANDOM\necho $$\nread -r a\n";
    let warnings = warnings(script);
    let expected = [
        "The script became one step, which runs templates/script.sh. Line 2 is not independent of the other lines: eval",
        "Sudo command may need manual review: sudo systemctl stop a",
        "eval usage detected",
        "Non-deterministic pattern detected: echo $RANDOM",
        "Non-deterministic pattern detected: echo $$",
        "`installer run` gives a step no input: read -r a",
    ];
    assert_eq!(warnings.len(), expected.len(), "{warnings:?}");
    for (warning, expected) in warnings.iter().zip(expected) {
        assert!(warning.starts_with(expected), "{warning}");
    }
    assert!(self::warnings("apt-get update\napt-get install -y curl\n").is_empty());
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
    std::fs::write(&script, "#!/bin/bash\napt-get update\nmkdir -p /var/www\n").unwrap();
    let project = folder.path().join("my-installer");
    let draft = convert_file_to_project(&script, &project).unwrap();
    assert!(project.join("templates").is_dir() && project.join("tests").is_dir());
    let on_disk = std::fs::read_to_string(project.join("installer.toml")).unwrap();
    assert_eq!(on_disk, draft.installer_toml);
    assert!(on_disk.contains("name = \"my-installer\""));
}

#[test]
fn test_convert_file_to_project_missing_input() {
    let folder = tempfile::tempdir().unwrap();
    let result = convert_file_to_project(Path::new("/nonexistent/file.sh"), folder.path());
    assert!(result.unwrap_err().to_string().contains("Failed to read"));
}

/// Each keyword and builtin that bash has is in `SHARED`, but for those that no other line can see
#[test]
fn test_1417_the_list_of_builtins_is_complete() {
    let names = Command::new("bash").args(["-c", "compgen -b; compgen -k"]).output().unwrap();
    let names = String::from_utf8(names.stdout).unwrap();
    assert!(names.lines().count() > 60, "{names}");
    let harmless = [":", "echo", "false", "pwd", "true", "in", "!", "{", "}", "]]"];
    for name in names.lines().filter(|name| !harmless.contains(name)) {
        assert!(!stands_alone(&format!("{name} a")), "{name}");
    }
}
