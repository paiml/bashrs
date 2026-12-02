#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
// Regression test for paiml/bashrs#847: `bashrs surface --format json` must list every
// command, verb and flag that `bashrs --help` shows. Uses assert_cmd (MANDATORY per CLAUDE.md).

/// Create a bashrs command (MANDATORY pattern per CLAUDE.md)
#[allow(deprecated)]
fn bashrs_cmd() -> assert_cmd::Command {
    assert_cmd::cargo_bin_cmd!("bashrs")
}

/// Stdout of `bashrs <args> --help`.
fn help_of(args: &[&str]) -> String {
    let out = bashrs_cmd()
        .args(args)
        .arg("--help")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    String::from_utf8(out).expect("help is utf8")
}

/// Lines of a clap section (`Commands:`, `Options:`) up to the next blank line.
fn section_body<'a>(help: &'a str, header: &str) -> Vec<&'a str> {
    help.lines()
        .skip_while(|l| l.trim_end() != header)
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .collect()
}

/// Names listed in a section: the first word of each entry line.
fn section_names(help: &str, header: &str) -> Vec<String> {
    section_body(help, header)
        .into_iter()
        .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

/// Whether `name` is a long flag name we check (`--help` and `--version` are excluded).
fn is_checked_long(name: &str) -> bool {
    !name.is_empty()
        && name != "help"
        && name != "version"
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Long flags in one option entry. The spec ends at the two-space gap before the
/// description, so flag names mentioned inside descriptions are not counted.
fn spec_flags(entry: &str) -> Vec<String> {
    entry
        .split("  ")
        .next()
        .unwrap_or_default()
        .split([' ', ','])
        .filter_map(|tok| tok.strip_prefix("--"))
        .filter(|name| is_checked_long(name))
        .map(|name| format!("--{name}"))
        .collect()
}

/// Long flags listed under `Options:`.
fn option_flags(help: &str) -> Vec<String> {
    section_body(help, "Options:")
        .into_iter()
        .map(str::trim_start)
        .filter(|l| l.starts_with('-'))
        .flat_map(spec_flags)
        .collect()
}

/// The surface JSON, parsed.
fn surface_json() -> serde_json::Value {
    let out = bashrs_cmd()
        .args(["surface", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice(&out).expect("surface output is JSON")
}

fn json_strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Every command in `bashrs --help` is listed by surface, with its verbs.
#[test]
fn test_847_surface_lists_every_top_level_command() {
    let top = section_names(&help_of(&[]), "Commands:");
    let v = surface_json();
    let listed: Vec<String> = v["commands"]
        .as_array()
        .expect("commands array")
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();
    let missing: Vec<&String> = top.iter().filter(|c| !listed.contains(c)).collect();
    assert!(missing.is_empty(), "missing from surface: {missing:?}");
}

/// Missing entries for one flag list: each `--flag` in `help` that `listed` lacks.
fn missing_flags(help: &str, listed: &[String], label: &str, problems: &mut Vec<String>) {
    for flag in option_flags(help) {
        if !listed.contains(&flag) {
            problems.push(format!("{label} flag {flag} not in surface"));
        }
    }
}

/// Checks one verb of `cmd` against its surface entry.
fn check_verb(cmd: &str, verb: &str, entry: &serde_json::Value, problems: &mut Vec<String>) {
    let label = format!("{cmd} {verb}");
    if !json_strings(&entry["verbs"]).iter().any(|v| v == verb) {
        problems.push(format!("{label} verb not in surface"));
        return;
    }
    let verb_flags = json_strings(&entry["verb_flags"][verb]);
    missing_flags(&help_of(&[cmd, verb]), &verb_flags, &label, problems);
}

/// Checks one top-level command, its flags and its verbs against the surface entry.
fn check_command(cmd: &str, entry: &serde_json::Value, problems: &mut Vec<String>) {
    let cmd_help = help_of(&[cmd]);
    missing_flags(&cmd_help, &json_strings(&entry["flags"]), cmd, problems);
    for verb in section_names(&cmd_help, "Commands:") {
        if verb != "help" {
            check_verb(cmd, &verb, entry, problems);
        }
    }
}

/// Walk `--help` at depth 1 and 2: every verb and every option is in surface.
#[test]
fn test_847_surface_lists_every_verb_and_flag_in_help() {
    let v = surface_json();
    let root_help = help_of(&[]);
    let mut problems: Vec<String> = Vec::new();
    missing_flags(
        &root_help,
        &json_strings(&v["global_flags"]),
        "global",
        &mut problems,
    );

    for cmd in section_names(&root_help, "Commands:") {
        if cmd == "help" {
            continue; // clap's own `help` subcommand takes no --help
        }
        let entry = v["commands"]
            .as_array()
            .and_then(|cs| cs.iter().find(|c| c["name"] == cmd.as_str()))
            .cloned();
        match entry {
            Some(entry) => check_command(&cmd, &entry, &mut problems),
            None => problems.push(format!("command {cmd} not in surface")),
        }
    }

    assert!(
        problems.is_empty(),
        "surface drifts from --help:\n{}",
        problems.join("\n")
    );
}
