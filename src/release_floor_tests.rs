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
/// no workflow publishes a rolling or `nightly*` release, a draft or any
/// prerelease (R298a). Every `.yml` AND `.yaml` workflow is scanned.
///
/// The helpers below are themselves tested with bad inputs
/// (`helpers_reject_bad_inputs`), so a weakened helper turns a test red.
fn workflow_code() -> Vec<(String, String)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows");
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).expect("read .github/workflows") {
        let p = e.expect("dir entry").path();
        if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            let text = std::fs::read_to_string(&p).expect("read workflow");
            out.push((p.display().to_string(), text));
        }
    }
    assert!(out.len() >= 8, "scanned only {} workflows", out.len());
    out
}

/// Comment lines dropped (before joining, so a comment cannot swallow a
/// continuation), `\`-continued lines joined, quotes dropped, whitespace
/// collapsed. One entry per logical line.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for raw in text.lines() {
        if raw.trim_start().starts_with('#') {
            continue;
        }
        let l = raw.replace(['"', '\''], "");
        let t = l.trim_end();
        if let Some(stripped) = t.strip_suffix('\\') {
            cur.push_str(stripped);
            cur.push(' ');
        } else {
            cur.push_str(t);
            out.push(cur.split_whitespace().collect::<Vec<_>>().join(" "));
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    out
}

/// Every `gh release create|edit` command on every logical line, as the verb
/// plus its tokens up to the next shell separator. A line may hold several.
fn release_commands(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for l in logical_lines(text) {
        let mut rest = l.as_str();
        while let Some(i) = rest.find("gh release ") {
            let after = &rest[i + "gh release ".len()..];
            let toks: Vec<String> = after
                .split_whitespace()
                .take_while(|t| !matches!(*t, "&&" | "||" | ";" | "|"))
                .map(str::to_string)
                .collect();
            if matches!(toks.first().map(String::as_str), Some("create" | "edit")) {
                out.push(toks);
            }
            rest = after;
        }
    }
    out
}

/// A boolean flag set to anything but false: `--f`, `--f=true`, `--f=1`, a
/// short flag bare (`-d`) or bundled (`-dp`).
fn flag_on(cmd: &[String], long: &str, short: char) -> bool {
    cmd.iter().any(|t| {
        if let Some(v) = t.strip_prefix(long) {
            return v.is_empty() || (v.starts_with('=') && !v[1..].eq_ignore_ascii_case("false"));
        }
        t.starts_with('-') && !t.starts_with("--") && t.contains(short)
    })
}

fn flag_off(cmd: &[String], long: &str) -> bool {
    cmd.iter().any(|t| t == &format!("{long}=false"))
}

/// Substrings that mean a prerelease, a draft, a non-Latest or a nightly
/// release in workflow/action/API syntax, on whitespace-free lowercase text.
const BAD_SQUASHED: [&str; 10] = [
    "prerelease:true",
    "draft:true",
    "prerelease=true",
    "draft=true",
    "make_latest:false",
    "make_latest=false",
    "tag_name:nightly",
    "release_name:nightly",
    "prerelease:yes",
    "draft:yes",
];

fn squashed_violation(text: &str) -> Option<&'static str> {
    let s: String = logical_lines(text)
        .join("\n")
        .to_lowercase()
        .split_whitespace()
        .collect();
    BAD_SQUASHED.into_iter().find(|b| s.contains(b))
}

fn command_violation(cmd: &[String]) -> Option<String> {
    if flag_on(cmd, "--prerelease", 'p') {
        return Some("prerelease".into());
    }
    if flag_on(cmd, "--draft", 'd') {
        return Some("draft".into());
    }
    if cmd.iter().any(|t| t.starts_with("nightly")) {
        return Some("nightly".into());
    }
    None
}

#[test]
fn release_create_is_full_and_marked_latest() {
    let cmds = release_commands(RELEASE_WF);
    let creates: Vec<_> = cmds.iter().filter(|c| c[0] == "create").collect();
    let edits: Vec<_> = cmds.iter().filter(|c| c[0] == "edit").collect();
    assert!(
        !creates.is_empty() && !edits.is_empty(),
        "no create/edit: {cmds:?}"
    );
    for c in creates {
        assert!(
            c.iter().any(|t| t == "--latest"),
            "create not Latest: {c:?}"
        );
    }
    for e in edits {
        for t in ["--draft=false", "--prerelease=false", "--latest"] {
            assert!(
                e.iter().any(|x| x == t),
                "existing-release edit lacks {t}: {e:?}"
            );
        }
    }
}

#[test]
fn no_workflow_makes_a_prerelease_a_draft_or_a_nightly_release() {
    for (name, text) in workflow_code() {
        for cmd in release_commands(&text) {
            assert_eq!(command_violation(&cmd), None, "{name}: {cmd:?}");
        }
        assert_eq!(squashed_violation(&text), None, "{name}");
    }
}

fn v(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

#[test]
fn helpers_reject_bad_inputs() {
    // flag_on: every spelling of "on", never a `=false`.
    for bad in [
        "--draft",
        "--draft=true",
        "--draft=1",
        "-d",
        "-dp",
        "-pd",
        "-xd",
    ] {
        assert!(
            flag_on(&v(&format!("create t {bad}")), "--draft", 'd'),
            "{bad}"
        );
    }
    for bad in ["--prerelease", "--prerelease=true", "-p", "-dp"] {
        assert!(
            flag_on(&v(&format!("create t {bad}")), "--prerelease", 'p'),
            "{bad}"
        );
    }
    assert!(!flag_on(
        &v("edit t --draft=false --prerelease=false"),
        "--draft",
        'd'
    ));
    assert!(!flag_on(
        &v("edit t --draft=false --prerelease=false"),
        "--prerelease",
        'p'
    ));
    // `--draft=false --draft` is still a draft (no `||` escape hatch).
    assert_eq!(
        command_violation(&v("edit t --draft=false --draft")),
        Some("draft".into())
    );
    assert_eq!(
        command_violation(&v("create nightly-2026 --latest")),
        Some("nightly".into())
    );
    assert_eq!(command_violation(&v("create v1 --latest")), None);
    // logical_lines: comments ignored (even mid-continuation), continuations
    // joined, quotes and spacing dropped.
    let t = "  # gh release create x --prerelease\n  run: gh   release \\\n    create \"nightly\" \\\n    --latest\n";
    let cmds = release_commands(t);
    assert_eq!(cmds, vec![v("create nightly --latest")]);
    // release_commands: a later command on the same line, after `&&`, is found.
    let two = release_commands("gh release view a && gh release edit a --draft");
    assert_eq!(two, vec![v("edit a --draft")]);
    // a commented command is not a command.
    assert!(release_commands("# gh release create v1 --prerelease\n").is_empty());
    // squashed syntax variants.
    for bad in [
        "prerelease:   True",
        "draft: true",
        "make_latest: false",
        "tag_name: 'nightly'",
        "gh api x -f draft=true",
        "gh api x -F prerelease=true",
        "release_name: Nightly",
    ] {
        assert!(squashed_violation(bad).is_some(), "{bad}");
    }
    assert_eq!(
        squashed_violation("# prerelease: true\nmake_latest: true"),
        None
    );
}
