//! Shape tests for the glibc floor in `.github/workflows/binary-release.yml`
//! (#527). They read the workflow text; they cannot prove the tools exist on
//! the runners or the real symbols of a built binary (only a release run can).

const WF: &str = include_str!("../.github/workflows/binary-release.yml");

/// Text of the step whose `- name:` line starts with `prefix`.
fn step(prefix: &str) -> &'static str {
    let marker = format!("      - name: {prefix}");
    let start = WF
        .find(&marker)
        .unwrap_or_else(|| panic!("no step named `{prefix}...`"));
    let rest = &WF[start + 1..];
    let len = rest.find("\n      - name: ").map_or(rest.len(), |i| i + 1);
    &WF[start..start + 1 + len]
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no line containing `{needle}`"))
}

#[test]
fn gnu_build_uses_zigbuild_with_2_31_suffix() {
    let l = line_with(step("Build bashrs (gnu"), "cargo zigbuild");
    assert!(l.contains(".2.31"), "gnu build line lacks .2.31: {l}");
    assert!(l.contains("-p bashrs --bin bashrs"), "wrong package: {l}");
}

#[test]
fn gnu_build_is_locked() {
    let l = line_with(step("Build bashrs (gnu"), "cargo zigbuild");
    assert!(l.contains("--locked"), "gnu build line lacks --locked: {l}");
}

#[test]
fn floor_step_reads_symbols_and_is_gnu_gated() {
    let s = step("Glibc floor");
    assert!(
        line_with(s, "if:").contains("-gnu"),
        "floor step not gnu-gated"
    );
    assert!(
        s.contains("objdump -T -p"),
        "floor step must read version needs with objdump -T -p"
    );
    assert!(
        s.contains("GLIBC_"),
        "floor step does not read GLIBC_ symbols"
    );
    assert!(
        s.contains("sort -V"),
        "floor compare must be numeric (sort -V)"
    );
    assert!(
        s.contains("GLIBC_ABI_"),
        "floor step must refuse GLIBC_ABI_ needs"
    );
}

#[test]
fn floor_literal_is_exactly_2_31() {
    let floors: Vec<&str> = step("Glibc floor")
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("FLOOR="))
        .collect();
    assert_eq!(floors, ["FLOOR=2.31"]);
}

#[test]
fn floor_step_fails_closed_and_runs_binary() {
    let s = step("Glibc floor");
    assert!(s.contains("exit 1"), "floor step has no `exit 1`");
    assert!(s.contains("--version"), "floor step does not run --version");
}

#[test]
fn workflow_has_no_soft_failure() {
    assert!(
        !WF.contains("continue-on-error"),
        "continue-on-error present"
    );
    assert!(!WF.contains("|| true"), "`|| true` present");
}

#[test]
fn tool_step_names_each_required_tool_and_is_gnu_gated() {
    let s = step("Require build tools");
    assert!(
        line_with(s, "if:").contains("-gnu"),
        "tool step not gnu-gated"
    );
    for tool in ["zig", "cargo-zigbuild", "objdump"] {
        assert!(s.contains(tool), "tool step does not check {tool}");
    }
    assert!(s.contains("exit 1"), "tool step has no `exit 1`");
}

const RELEASE_WF: &str = include_str!("../.github/workflows/release.yml");

/// FS-1540 E: a tagged release is a FULL, published release marked Latest, and
/// no workflow publishes a rolling `nightly` release, a draft or any prerelease
/// (R298a). Every `.yml` AND `.yaml` workflow is scanned, comments excluded,
/// quotes dropped and `\`-continued lines joined, so spacing, quoting and flag
/// position cannot hide a variant.
fn workflow_code() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).expect("read .github/workflows") {
        let p = e.expect("dir entry").path();
        if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            let text = std::fs::read_to_string(&p).expect("read workflow");
            let code: Vec<&str> = text
                .lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .collect();
            out.push((p.display().to_string(), normalize(&code.join("\n"))));
        }
    }
    assert!(out.len() >= 8, "scanned only {} workflows", out.len());
    out
}

fn normalize(code: &str) -> String {
    code.replace("\\\n", " ").replace(['"', '\''], "")
}

/// The flags of every `gh release create|edit` command in `text`.
fn release_commands(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for l in text.lines() {
        for verb in ["gh release create", "gh release edit"] {
            if let Some(i) = l.find(verb) {
                out.push(
                    l[i..]
                        .split_whitespace()
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                );
            }
        }
    }
    out
}

fn has_flag(cmd: &[String], full: &str, short: &str) -> bool {
    cmd.iter().any(|t| {
        t == short
            || (t.starts_with(full)
                && t.as_str() != format!("{full}=false")
                && !t[full.len()..].starts_with(|c: char| c.is_alphanumeric()))
    })
}

#[test]
fn release_create_is_full_and_marked_latest() {
    let wf = normalize(RELEASE_WF);
    let create = release_commands(&wf)
        .into_iter()
        .find(|c| c[2] == "create")
        .expect("release.yml has no `gh release create`");
    assert!(
        create.iter().any(|t| t == "--latest"),
        "not Latest: {create:?}"
    );
    assert!(
        !has_flag(&create, "--draft", "-d"),
        "create is a draft: {create:?}"
    );
    assert!(
        !has_flag(&create, "--prerelease", "-p"),
        "create is a prerelease: {create:?}"
    );
    let edit = release_commands(&wf)
        .into_iter()
        .find(|c| c[2] == "edit")
        .expect("release.yml has no `gh release edit` for an existing release");
    for t in ["--draft=false", "--prerelease=false", "--latest"] {
        assert!(
            edit.iter().any(|x| x == t),
            "existing-release edit lacks {t}: {edit:?}"
        );
    }
}

#[test]
fn no_workflow_makes_a_prerelease_a_draft_or_a_nightly_release() {
    for (name, text) in workflow_code() {
        for cmd in release_commands(&text) {
            assert!(
                !has_flag(&cmd, "--prerelease", "-p"),
                "{name} prerelease: {cmd:?}"
            );
            assert!(
                !has_flag(&cmd, "--draft", "-d")
                    || cmd[2] == "edit" && cmd.iter().any(|t| t == "--draft=false"),
                "{name} draft: {cmd:?}"
            );
            assert!(
                !cmd.iter().any(|t| t == "nightly"),
                "{name} nightly release: {cmd:?}"
            );
        }
        let squashed: String = text.split_whitespace().collect();
        for bad in [
            "prerelease:true",
            "draft:true",
            "tag_name:nightly",
            "release_name:nightly",
        ] {
            assert!(!squashed.contains(bad), "{name} contains `{bad}`");
        }
    }
}
