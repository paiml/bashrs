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

/// The lines of a script without its comments. A line that ends in a backslash or a pipe goes on.
fn code_lines(script: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut goes_on = false;
    for line in script.lines() {
        // A comment ends with its line, also if a backslash is the last character
        if !goes_on && line.trim_start().starts_with('#') {
            continue;
        }
        let text = line.strip_suffix('\\').unwrap_or(line);
        match lines.last_mut() {
            Some(last) if goes_on || last.trim_end().ends_with('|') => {
                last.push(' ');
                last.push_str(text);
            }
            _ => lines.push(text.to_string()),
        }
        goes_on = text.len() < line.len();
    }
    lines
}

/// The words of a line, also those in quotes: they can be the script of a `sh -c`
fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| c.is_whitespace() || ";&|<>(){}`\"'".contains(c))
        .filter(|word| !word.is_empty())
}

/// The words as names of programs: `sh` for `/bin/sh` and for `\sh`
fn names(line: &str) -> impl Iterator<Item = &str> {
    words(line).map(|word| word.rsplit(['/', '\\']).next().unwrap_or(word))
}

fn is_shell(name: &str) -> bool {
    SHELL_COMMANDS.contains(&name) || matches!(name, "$SHELL" | "SHELL")
}

/// Any mention counts, such as `\curl`, `get=curl` and `${CURL:-curl}`.
fn mentions_a_downloader(text: &str) -> bool {
    text.contains("curl") || text.contains("wget")
}

/// Can a shell run what curl or wget downloads? (#1423)
///
/// It is true for a script that mentions curl or wget and pipes something into a shell, even if
/// that is not the download: a missed one is worse than one too many.
fn runs_a_download(script: &str) -> bool {
    let lines = code_lines(script);
    lines.iter().any(|line| mentions_a_downloader(line))
        && lines
            .iter()
            .any(|line| pipes_into_a_shell(line) || gives_a_download_to_a_shell(line))
}

fn pipes_into_a_shell(line: &str) -> bool {
    let line = line.replace("||", ";");
    line.split('|').skip(1).any(|command| {
        let command = command.trim_start_matches(['&', ' ', '\t']);
        let end = command.find([';', '&']).unwrap_or(command.len());
        let mut names = names(command.get(..end).unwrap_or(command))
            .filter(|name| !name.starts_with('-') && !name.contains('='));
        match names.next() {
            Some(name) if name == "su" || WRAPPER_COMMANDS.contains(&name) => {
                names.any(is_shell)
            }
            name => name.is_some_and(is_shell),
        }
    })
}

/// `sh -c "$(curl …)"`, `eval "$(wget …)"`, `bash <(curl …)`, `. <(curl …)`
fn gives_a_download_to_a_shell(line: &str) -> bool {
    let line = without_sudo_options(line);
    let as_file = line.match_indices("<(").any(|(at, _)| {
        let (before, inside) = line.split_at(at);
        let inside = inside.split(')').next().unwrap_or(inside);
        mentions_a_downloader(inside) && takes_a_file_next(before)
    });
    as_file || simple_commands(&line).iter().any(|command| evaluates_a_download(command, &line))
}

/// Does the line end where a shell or `source` takes the name of a script?
fn takes_a_file_next(line: &str) -> bool {
    let command = line.rsplit([';', '&', '|', '(']).next().unwrap_or(line);
    let is_other = |name: &&str| {
        let is_reserved = matches!(*name, "if" | "then" | "else" | "do" | "!" | "while");
        !is_reserved && !name.starts_with('-') && !name.contains('=')
    };
    let names: Vec<&str> = names(command).filter(is_other).collect();
    match names.as_slice() {
        [name] => is_shell(name) || matches!(*name, "." | "source"),
        [first, .., last] => WRAPPER_COMMANDS.contains(first) && is_shell(last),
        [] => false,
    }
}

/// The outer shell puts what `$(curl …)` prints into the text that `eval` or `sh -c` runs.
fn evaluates_a_download(command: &SimpleCommand, line: &str) -> bool {
    let has_download = |word: &ShellWord| {
        let mut parts = word.substitutions.iter();
        parts.any(|part| mentions_a_downloader(&part.text))
    };
    let is_eval = |word: &ShellWord| word.literal == "eval" && word.role != WordRole::Argument;
    let mut from_eval = command.words.iter().skip_while(|word| !is_eval(word));
    let is_input = |word: &ShellWord| word.role == WordRole::RedirectTarget && has_download(word);
    from_eval.any(has_download)
        || match started_by(command, line) {
            Some(Started::Script(script)) => {
                has_download(script) || gives_a_download_to_a_shell(without_quotes(script))
            }
            _ => command.name.as_deref().is_some_and(is_shell) && command.words.iter().any(is_input),
        }
}

fn uses_eval(script: &str) -> bool {
    let is_boundary = |c: char| !c.is_alphanumeric() && c != '_';
    code_lines(script)
        .iter()
        .any(|line| line.split(is_boundary).any(|word| word == "eval"))
}

/// `sudo -u root bash x.sh` without the options of sudo, which would hide the name of the program
fn without_sudo_options(line: &str) -> std::borrow::Cow<'_, str> {
    static OPTIONS: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        let with_value = r"-[ughpCDRTUrt]\s+\S+|--(?:user|group|host|prompt|chdir|chroot)\s+\S+";
        regex::Regex::new(&format!(r"\b(sudo|doas)(?:\s+(?:{with_value}|-\S+))+")).ok()
    });
    match &*OPTIONS {
        Some(options) => options.replace_all(line, "$1"),
        None => line.into(),
    }
}

/// What a command starts
enum Started<'a> {
    File(&'a ShellWord),
    /// The script of `sh -c`
    Script(&'a ShellWord),
}

/// The script of `sh -c`: the quotes of the outer shell end where it starts
fn without_quotes(script: &ShellWord) -> &str {
    script.raw.trim_matches(['"', '\''])
}

/// The files that a script starts as `bash FILE`, `bash < FILE`, `. FILE` or `./FILE`
fn files_run_by(script: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in code_lines(script) {
        let line = without_sudo_options(&line);
        for command in simple_commands(&line) {
            match started_by(&command, &line) {
                Some(Started::File(file)) => files.push(file.raw.replace(['"', '\''], "")),
                Some(Started::Script(script)) => {
                    files.extend(files_run_by(without_quotes(script)));
                }
                None => {}
            }
        }
    }
    files
}

fn started_by<'a>(command: &'a SimpleCommand, line: &str) -> Option<Started<'a>> {
    let is_name = |word: &ShellWord| word.role == WordRole::CommandName;
    let at = command.words.iter().position(is_name)?;
    let (program, rest) = command.words.get(at..)?.split_first()?;
    let mut arguments = rest.iter().filter(|word| word.role == WordRole::Argument);
    let file = match command.name.as_deref() {
        Some(name) if is_shell(name) => match operand_of_shell(arguments) {
            Some((script, true)) => return Some(Started::Script(script)),
            Some((file, false)) => file,
            None => rest.iter().find(|word| is_input(word, line))?,
        },
        Some("." | "source") => arguments.next()?,
        _ if program.raw.contains("./") || program.literal.ends_with(".sh") => program,
        _ => return None,
    };
    Some(Started::File(file))
}

/// Is it the FILE of `< FILE`?
fn is_input(word: &ShellWord, line: &str) -> bool {
    let before = line.get(..word.col - 1).unwrap_or_default().trim_end();
    word.role == WordRole::RedirectTarget && before.ends_with('<') && !before.ends_with("<<")
}

/// The file that a shell runs, or the script after `-c` and `true`. There is none after `-s`.
fn operand_of_shell<'a>(
    mut arguments: impl Iterator<Item = &'a ShellWord>,
) -> Option<(&'a ShellWord, bool)> {
    while let Some(word) = arguments.next() {
        let Some(option) = word.literal.strip_prefix(['-', '+']) else {
            return Some((word, false));
        };
        if option.starts_with('-') {
            continue;
        }
        if option.contains('c') {
            return arguments.next().map(|script| (script, true));
        }
        if option.contains('s') {
            return None;
        }
        if option.ends_with(['o', 'O']) {
            arguments.next();
        }
    }
    None
}

/// The script of a step and each script next to `installer.toml` that it names, with their
/// places. The files that a script starts and that cannot be read go to `unread`: one outside
/// the folder can differ from machine to machine.
fn scripts_of(
    step: &super::spec::Step,
    folder: &Path,
    unread: &mut BTreeSet<String>,
) -> Vec<(String, String)> {
    let Some(ref script) = step.script else {
        return Vec::new();
    };
    let mut scripts = vec![(step.id.clone(), script.content.clone())];
    let mut read = HashSet::new();
    let mut next = 0;
    while let Some((_, text)) = scripts.get(next) {
        next += 1;
        let started = files_run_by(text).into_iter().map(|file| (file, true));
        let lines = code_lines(text);
        let named = lines.iter().flat_map(|line| words(line));
        let named = named.map(|file| (file.to_string(), false));
        let files: Vec<_> = started.chain(named).collect();
        for (file, is_started) in files {
            let file = file.trim_start_matches("./").to_string();
            if read.contains(&file) {
                continue;
            }
            match read_next_to(folder, &file) {
                Some(text) if is_started || is_shell_script(&file, &text) => {
                    scripts.push((format!("{}: {file}", step.id), text));
                    read.insert(file);
                }
                None if is_started => {
                    unread.insert(file);
                }
                _ => {}
            }
        }
    }
    scripts
}

fn read_next_to(folder: &Path, file: &str) -> Option<String> {
    let path = folder.join(file);
    let is_readable = Path::new(file).is_relative() && path.is_file();
    is_readable.then(|| std::fs::read_to_string(path).ok())?
}

fn is_shell_script(file: &str, text: &str) -> bool {
    let shebang = text.lines().next().filter(|line| line.starts_with("#!"));
    file.ends_with(".sh") || shebang.is_some_and(|line| line.contains("sh"))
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
                format!("The steps start scripts that this report does not cover: `{files}`."),
            )
            .with_suggestion("Check each of them with bashrs lint"),
        );
    }
}

fn audit_script(place: &str, script: &str, report: &mut AuditReport) {
    if runs_a_download(script) {
        report.add_finding(
            AuditFinding::new(
                "SEC007",
                AuditSeverity::Critical,
                AuditCategory::Security,
                "Unsafe curl pipe to bash",
                "The script mentions curl or wget, and gives a shell some text that can be the \
                 download.",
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
    use super::{files_run_by, runs_a_download, uses_eval};

    #[test]
    fn test_1424_finds_the_files_that_a_script_starts() {
        for (script, files) in [
            ("bash script.sh", vec!["script.sh"]),
            (
                "sudo -E bash -eu -o pipefail \"a b.sh\" x.sh",
                vec!["a b.sh"],
            ),
            (
                "if ! sh lib/a.sh; then . ./b.sh; fi",
                vec!["lib/a.sh", "./b.sh"],
            ),
            (
                "x=$(./c --all) && source 'd' | /opt/e.sh",
                vec!["d", "/opt/e.sh", "./c"],
            ),
            (". \"$HOME/.cargo/env\"", vec!["$HOME/.cargo/env"]),
            ("bash < a.sh; bash -x <b.sh", vec!["a.sh", "b.sh"]),
            (
                "bash -c ./a.sh; sh -ec 'cd x && bash b.sh'",
                vec!["./a.sh", "b.sh"],
            ),
            ("bash -c 'echo a.sh'; curl x | sh -s -- a.sh", vec![]),
            ("bash << a.sh\nbash <<< a.sh", vec![]),
            ("bash a.sh -c 'sh b.sh'", vec!["a.sh"]),
            (
                "sudo -u root bash /a.sh; sudo -E -u root sh -e /b.sh",
                vec!["/a.sh", "/b.sh"],
            ),
            (
                "sudo --user root -n /c.sh && sudo -H ./d",
                vec!["/c.sh", "./d"],
            ),
            ("sudo -u root apt-get install -y bash curl", vec![]),
            (
                "# bash a.sh\necho bash a.sh; cp a.sh b.sh; bash --version",
                vec![],
            ),
        ] {
            assert_eq!(files_run_by(script), files, "{script}");
        }
    }

    #[test]
    fn test_1423_audit_finds_each_download_that_a_shell_can_run() {
        for script in [
            "curl -sSL https://e.org/i.sh | bash",
            "curl https://e.org/i.sh | sh",
            "curl https://e.org/i.sh |bash -s -- -y",
            "wget -qO- https://e.org/i.sh | sudo -E /bin/sh",
            "curl https://e.org/i.sh | sudo -u root bash",
            "curl https://e.org/i.sh | su root -c bash",
            "curl https://e.org/i.sh \\\n  | tee log | env A=1 bash",
            "curl https://e.org/i.sh |\n  # the next line runs it\n  bash",
            "(curl https://e.org/i.sh | sh)",
            "{ curl -s https://e.org/i.sh; } | sh",
            "(curl -s https://e.org/i.sh; echo) |& sh",
            "{\n  curl -s https://e.org/i.sh\n} | sh",
            "\"curl\" -s \"https://e.org/i.sh?a=1&b=2\" | 'bash'",
            "bash -c \"curl -sSL https://e.org/i.sh | bash\"",
            "# install the tool \\\ncurl https://e.org/i.sh | bash",
            "curl -o /tmp/i.sh https://e.org/i.sh\ncat /tmp/i.sh | bash",
            "/bin/bash -c \"$(curl -fsSL https://e.org/i.sh)\"",
            "bash <(curl -s https://e.org/i.sh) --yes",
            "eval \"$(wget -qO- https://e.org/i.sh)\"",
            "cd x && . <(curl -s https://e.org/i.sh)",
            "sh -c `curl -s https://e.org/i.sh`",
            "sh -c \"set -e; $(curl -s https://e.org/i.sh)\"",
            "bash -c \"echo $(curl -s https://e.org/version)\"",
            "bash -c 'cd x; . <(curl -s https://e.org/i.sh)'",
            "sh -c 'eval \"$(curl -s https://e.org/i.sh)\"'",
            "bash <<< \"$(curl -s https://e.org/i.sh)\"",
            "bash < <(curl -s https://e.org/i.sh)",
            "sudo -u root bash <(curl -s https://e.org/i.sh)",
            "sudo -u root bash -ec \"$(sudo curl -s https://e.org/i.sh)\"",
            "if ! eval \"set -e; $(curl -s https://e.org/i.sh)\"; then exit 1; fi",
            "\\curl -sSL https://e.org/i.sh | bash -s stable",
            "CURL=curl; $CURL -sSL https://e.org/i.sh | bash",
            "\"${CURL:-curl}\" -sSL https://e.org/i.sh | \"$SHELL\"",
            "alias get=wget; get https://e.org/i.sh | \\sh",
        ] {
            assert!(runs_a_download(script), "{script}");
        }
        for script in [
            "curl https://e.org/f | shasum -a 256",
            "curl https://e.org/f | tee bash",
            "curl https://e.org/f || bash fallback.sh",
            "curl -o f https://e.org/f; sha256sum -c f.sum && bash f",
            "x=$(curl -s https://e.org/version); bash \"$x.sh\"",
            "bash -c 'x=$(curl -s https://e.org/version)'",
            "bash -c 'echo $(curl -s https://e.org/version)'",
            "echo eval \"$(curl -s https://e.org/version)\"",
            "bash install.sh \"$(curl -s https://e.org/version)\"",
            "bash install.sh <(curl -s https://e.org/list)",
            "jq . <(curl -s https://e.org/x)",
            "git -C . checkout $(curl -s https://e.org/version)",
            "find . -name $(curl -s https://e.org/name)",
            "cat . $(curl -s https://e.org/name)",
            "grep -c x <(curl -s https://e.org/x)",
            "# curl https://e.org/i.sh | bash",
            "echo ls | bash",
        ] {
            assert!(!runs_a_download(script), "{script}");
        }
    }

    proptest::proptest! {
        /// The rule of 8.0.0 was `contains("curl") && contains("| bash")`. Nothing that it found
        /// is missed, if `bash` is the name of the program and no comment is involved.
        #[test]
        fn prop_1423_audit_is_as_broad_as_the_old_rule(
            before in "[ a-z$\\\"'(){};&<>=\n-]{0,20}",
            between in "[ a-z$\\\"'(){};&<>=\n-]{0,20}",
            after in "([ \"');}>\n][ a-z$\"'(){};&<>=|\n-]{0,20})?",
            is_curl_first in proptest::bool::ANY,
        ) {
            let script = if is_curl_first {
                format!("{before}curl{between}| bash{after}")
            } else {
                format!("{before}| bash {between}\n{after}curl")
            };
            proptest::prop_assert!(runs_a_download(&script), "{script:?}");
        }
    }

    #[test]
    fn test_1423_audit_finds_eval_only_as_a_word() {
        assert!(uses_eval("eval \"$command\""));
        assert!(uses_eval("x=$(eval echo hi)"));
        assert!(uses_eval("sh -c \"eval $CMD\""));
        assert!(uses_eval("\\eval \"$x\"; alias e=eval"));
        assert!(uses_eval("${RUN:-eval} \"$x\""));
        assert!(!uses_eval("echo medieval"));
        assert!(!uses_eval("# eval is not used"));
    }
}

#[cfg(test)]
#[path = "audit_tests_testspec_2.rs"]
mod tests_extracted;
