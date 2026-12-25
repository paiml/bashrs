/// QUAL003: Check for timeouts
fn audit_qual003_timeouts(steps: &[super::spec::Step], report: &mut AuditReport) {
    for step in steps {
        if step.timing.timeout.is_none() {
            report.add_finding(
                AuditFinding::new(
                    "QUAL003",
                    AuditSeverity::Suggestion,
                    AuditCategory::Quality,
                    "No timeout specified",
                    format!("Step '{}' has no timeout configuration.", step.id),
                )
                .with_location(&step.id)
                .with_suggestion("Limit the command in the script, for example with timeout 300"),
            );
        }
    }
}

/// QUAL004: Check for duplicate step IDs
fn audit_qual004_duplicate_ids(steps: &[super::spec::Step], report: &mut AuditReport) {
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for step in steps {
        if seen_ids.contains(step.id.as_str()) {
            report.add_finding(
                AuditFinding::new(
                    "QUAL004",
                    AuditSeverity::Error,
                    AuditCategory::Quality,
                    "Duplicate step ID",
                    format!("Step ID '{}' is used more than once.", step.id),
                )
                .with_location(&step.id),
            );
        }
        seen_ids.insert(&step.id);
    }
}

/// QUAL005: Check dependency references
fn audit_qual005_dependencies(steps: &[super::spec::Step], report: &mut AuditReport) {
    let step_ids: HashSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    for step in steps {
        for dep in &step.depends_on {
            if !step_ids.contains(dep.as_str()) {
                report.add_finding(
                    AuditFinding::new(
                        "QUAL005",
                        AuditSeverity::Error,
                        AuditCategory::Quality,
                        "Invalid dependency reference",
                        format!(
                            "Step '{}' depends on '{}' which does not exist.",
                            step.id, dep
                        ),
                    )
                    .with_location(&step.id),
                );
            }
        }
    }
}

/// SEC001: Check if signatures are required
fn audit_sec001_signatures(security: &super::spec::InstallerSecurity, report: &mut AuditReport) {
    if !security.require_signatures {
        report.add_finding(
            AuditFinding::new(
                "SEC001",
                AuditSeverity::Warning,
                AuditCategory::Security,
                "Signatures are not checked",
                "bashrs does not check signatures yet, so a changed download is not noticed.",
            )
            .with_suggestion("Compare a checksum in the script of the step, for example with sha256sum -c"),
        );
    }
}

/// SEC002: Check trust model
fn audit_sec002_trust_model(security: &super::spec::InstallerSecurity, report: &mut AuditReport) {
    if security.trust_model == "tofu" {
        report.add_finding(
            AuditFinding::new(
                "SEC002",
                AuditSeverity::Info,
                AuditCategory::Security,
                "Using Trust-On-First-Use model",
                "bashrs does not check signatures yet, so trust_model has no effect.",
            )
            .with_suggestion("Compare a checksum in the script of the step, for example with sha256sum -c"),
        );
    }
}

/// SEC004/SEC005: Check artifacts for signatures and hashes
fn audit_artifact_security(artifacts: &[super::spec::Artifact], report: &mut AuditReport) {
    for artifact in artifacts {
        if artifact.signature.is_none() && artifact.signed_by.is_none() {
            report.add_finding(
                AuditFinding::new(
                    "SEC004",
                    AuditSeverity::Warning,
                    AuditCategory::Security,
                    "Unsigned artifact",
                    format!(
                        "Artifact '{}' has no signature or signer specified.",
                        artifact.id
                    ),
                )
                .with_location(&artifact.id)
                .with_suggestion("bashrs does not check signatures yet: check it in the script of a step"),
            );
        }
        if artifact.sha256.is_none() {
            report.add_finding(
                AuditFinding::new(
                    "SEC005",
                    AuditSeverity::Error,
                    AuditCategory::Security,
                    "Missing artifact hash",
                    format!(
                        "Artifact '{}' has no SHA256 hash for integrity verification.",
                        artifact.id
                    ),
                )
                .with_location(&artifact.id)
                .with_suggestion("bashrs does not check artifacts yet: use sha256sum -c in the script of a step"),
            );
        }
    }
}

/// SEC006: Check for privilege escalation
fn audit_sec006_privileges(spec: &super::spec::InstallerSpec, report: &mut AuditReport) {
    if spec.installer.requirements.privileges == "root" {
        report.add_finding(
            AuditFinding::new(
                "SEC006",
                AuditSeverity::Info,
                AuditCategory::Security,
                "Root privileges required",
                "This installer requires root privileges. Ensure this is necessary.",
            )
            .with_suggestion("Review if all steps truly require root access"),
        );
    }
}

/// The lines of a script without its comments. A line that ends in a backslash goes on.
fn code_lines(script: &str) -> Vec<String> {
    let joined = script.replace("\\\n", " ");
    let lines = joined.lines();
    lines
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(str::to_string)
        .collect()
}

const DOWNLOADERS: [&str; 4] = ["curl", "wget", "/usr/bin/curl", "/usr/bin/wget"];

/// Does a command send the output of curl or wget into a shell? (#1423)
fn pipes_download_into_shell(script: &str) -> bool {
    code_lines(script).iter().any(|line| {
        let commands = line.replace("||", ";").replace("&&", ";");
        commands.split(';').any(|command| {
            let mut parts = command.split('|');
            parts.any(|part| has_word(part, &DOWNLOADERS)) && parts.any(starts_a_shell)
        })
    })
}

fn uses_eval(script: &str) -> bool {
    code_lines(script).iter().any(|line| has_word(line, &["eval"]))
}

fn has_word(code: &str, wanted: &[&str]) -> bool {
    code.split(|c: char| c.is_whitespace() || ";&|(){}`".contains(c))
        .any(|word| wanted.contains(&word))
}

/// `bash`, `/bin/sh -s`, `sudo -E bash`, `env A=1 sh`: is a shell the program of this command?
fn starts_a_shell(command: &str) -> bool {
    let words = command.split(|c: char| c.is_whitespace() || "(){}&".contains(c));
    let program = words
        .filter(|word| !word.is_empty() && !word.starts_with('-') && !word.contains('='))
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .find(|word| !matches!(*word, "sudo" | "env" | "exec" | "command"));
    program.is_some_and(|name| SHELL_COMMANDS.contains(&name))
}

/// The files that a script runs with a shell, reads with `.`, or starts as `./file`
fn files_run_by(script: &str) -> Vec<String> {
    let lines = code_lines(script);
    let commands = lines.iter().flat_map(|line| simple_commands(line));
    commands
        .filter_map(|command| file_run_by(&command))
        .collect()
}

fn file_run_by(command: &SimpleCommand) -> Option<String> {
    let is_program = |word: &ShellWord| word.role == WordRole::CommandName;
    let at = command.words.iter().position(is_program)?;
    let (program, rest) = command.words[at..].split_first()?;
    let mut arguments = rest.iter().filter(|word| word.role == WordRole::Argument);
    let file = match command.name.as_deref() {
        Some("." | "source") => arguments.next()?,
        Some(name) if SHELL_COMMANDS.contains(&name) => script_argument(arguments)?,
        _ if program.raw.contains("./") || program.literal.ends_with(".sh") => program,
        _ => return None,
    };
    Some(file.raw.replace('"', "").replace('\'', ""))
}

/// The script in the arguments of a shell. There is none after `-c` and `-s`.
fn script_argument<'a>(arguments: impl Iterator<Item = &'a ShellWord>) -> Option<&'a ShellWord> {
    let mut takes_value = false;
    for word in arguments {
        let option = word.literal.strip_prefix(['-', '+']);
        match option {
            _ if takes_value => takes_value = false,
            None => return Some(word),
            Some(long) if long.starts_with('-') => {}
            Some(letters) if letters.contains(['c', 's']) => return None,
            Some(letters) => takes_value = letters.ends_with(['o', 'O']),
        }
    }
    None
}

/// The script of a step and each script file that it runs, with their places. The names of the
/// files that cannot be read go to `unread`: one outside the folder can differ from machine to
/// machine.
fn scripts_of(
    step: &super::spec::Step,
    folder: &Path,
    unread: &mut BTreeSet<String>,
) -> Vec<(String, String)> {
    let Some(ref script) = step.script else {
        return Vec::new();
    };
    let mut scripts = vec![(step.id.clone(), script.content.clone())];
    let mut seen = HashSet::new();
    let mut next = 0;
    while let Some((_, text)) = scripts.get(next) {
        next += 1;
        for file in files_run_by(text) {
            if !seen.insert(file.clone()) {
                continue;
            }
            let path = folder.join(&file);
            let is_readable = Path::new(&file).is_relative() && path.is_file();
            match std::fs::read_to_string(&path) {
                Ok(text) if is_readable => scripts.push((format!("{}: {file}", step.id), text)),
                _ => {
                    unread.insert(file);
                }
            }
        }
    }
    scripts
}

/// SEC007/SEC008/SEC009: Check for unsafe script patterns in steps
fn audit_step_script_security(
    steps: &[super::spec::Step],
    folder: &Path,
    report: &mut AuditReport,
) {
    let mut unread = BTreeSet::new();
    for step in steps {
        for (place, script) in scripts_of(step, folder, &mut unread) {
            audit_script(&place, &script, report);
        }
    }
    if !unread.is_empty() {
        let files = Vec::from_iter(unread).join("`, `");
        report.add_finding(
            AuditFinding::new(
                "SEC009",
                AuditSeverity::Warning,
                AuditCategory::Security,
                "Scripts that were not read",
                format!("The steps run `{files}`, and this report says nothing about it."),
            )
            .with_suggestion("Check each of them with bashrs lint"),
        );
    }
}

fn audit_script(place: &str, script: &str, report: &mut AuditReport) {
    if pipes_download_into_shell(script) {
        report.add_finding(
            AuditFinding::new(
                "SEC007",
                AuditSeverity::Critical,
                AuditCategory::Security,
                "Unsafe curl pipe to bash",
                "Step runs what curl or wget downloads, without a check of what it got.",
            )
            .with_location(place)
            .with_suggestion("Download artifact first, verify signature, then execute"),
        );
    }
    if uses_eval(script) {
        report.add_finding(
            AuditFinding::new(
                "SEC008",
                AuditSeverity::Warning,
                AuditCategory::Security,
                "Use of eval",
                "Step contains 'eval' which can execute arbitrary code.",
            )
            .with_location(place)
            .with_suggestion("Avoid eval; use direct commands or safe alternatives"),
        );
    }
}

/// The current time in ISO-8601 (UTC)
fn chrono_timestamp() -> String {
    crate::comply::config::chrono_now()
}

#[cfg(test)]
mod tests_1423 {
    use super::{files_run_by, pipes_download_into_shell, uses_eval};

    #[test]
    fn test_1424_finds_the_files_that_a_script_runs() {
        for (script, files) in [
            ("bash script.sh", vec!["script.sh"]),
            ("sudo -E bash -eu -o pipefail \"a b.sh\" x.sh", vec!["a b.sh"]),
            ("if ! sh lib/a.sh; then . ./b.sh; fi", vec!["lib/a.sh", "./b.sh"]),
            ("x=$(./c --all) && source 'd' | /opt/e.sh", vec!["d", "/opt/e.sh", "./c"]),
            (". \"$HOME/.cargo/env\"", vec!["$HOME/.cargo/env"]),
            ("bash -c 'echo a.sh'; curl x | sh -s -- a.sh", vec![]),
            ("# bash a.sh\necho bash a.sh; cp a.sh b.sh; bash --version", vec![]),
        ] {
            assert_eq!(files_run_by(script), files, "{script}");
        }
    }

    #[test]
    fn test_1423_audit_finds_each_download_that_a_shell_runs() {
        for script in [
            "curl -sSL https://e.org/i.sh | bash",
            "curl https://e.org/i.sh | sh",
            "curl https://e.org/i.sh |bash -s -- -y",
            "wget -qO- https://e.org/i.sh | sudo -E /bin/sh",
            "curl https://e.org/i.sh \\\n  | tee log | env A=1 bash",
            "(curl https://e.org/i.sh | sh)",
        ] {
            assert!(pipes_download_into_shell(script), "{script}");
        }
        for script in [
            "curl https://e.org/f | shasum -a 256",
            "curl https://e.org/f || bash fallback.sh",
            "curl -o f https://e.org/f; cat other | bash",
            "# curl https://e.org/i.sh | bash",
            "echo ls | bash",
        ] {
            assert!(!pipes_download_into_shell(script), "{script}");
        }
    }

    #[test]
    fn test_1423_audit_finds_eval_only_as_a_word() {
        assert!(uses_eval("eval \"$command\""));
        assert!(uses_eval("x=$(eval echo hi)"));
        assert!(!uses_eval("echo medieval"));
        assert!(!uses_eval("# eval is not used"));
    }
}

#[cfg(test)]
#[path = "audit_tests_testspec_2.rs"]
mod tests_extracted;
