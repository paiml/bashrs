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
/// no workflow publishes a `nightly*` release, a draft or any prerelease
/// (R298a). Every `.yml` AND `.yaml` workflow is scanned. The invariant is
/// written first as `CASES`, a table of (command text, expected verdict) that
/// the parser must classify; the workflow scan then applies the same parser.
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

/// Logical lines: full-line comments dropped before joining `\` continuations,
/// quotes dropped, inline ` #` comments cut, whitespace collapsed.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for raw in text.lines() {
        if raw.trim_start().starts_with('#') {
            continue;
        }
        let mut l = raw.replace(['"', '\''], "");
        if let Some(i) = l.find(" #") {
            l.truncate(i);
        }
        let t = l.trim_end();
        if let Some(stripped) = t.strip_suffix('\\') {
            cur.push_str(stripped);
            cur.push(' ');
        } else {
            cur.push_str(t);
            out.push(cur.clone());
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Shell separators and substitution characters become their own token, so
/// `--draft;` and `$(gh release create x --prerelease)` cannot hide a flag.
fn shell_tokens(line: &str) -> Vec<String> {
    let spaced: String = line
        .chars()
        .flat_map(|c| match c {
            ';' | '&' | '|' | '(' | ')' | '`' | '{' | '}' => vec![' ', ';', ' '],
            c => vec![c],
        })
        .collect();
    spaced.split_whitespace().map(str::to_string).collect()
}

/// Split a token stream into commands at `;` (the separator token).
fn commands(toks: &[String]) -> Vec<&[String]> {
    toks.split(|t| t == ";").filter(|c| !c.is_empty()).collect()
}

/// For one command starting at `gh`: skip options (`-R/--repo/--hostname`
/// consume a value) and the word `release`, returning the verb position if the
/// command is a `release` command.
fn verb_position(cmd: &[String]) -> Option<usize> {
    let mut saw_release = false;
    let mut j = 1;
    while j < cmd.len() {
        let t = cmd[j].as_str();
        match t {
            "release" if !saw_release => saw_release = true,
            "-R" | "--repo" | "--hostname" => j += 1,
            _ if t.starts_with('-') => {}
            _ => break,
        }
        j += 1;
    }
    (saw_release && j < cmd.len()).then_some(j)
}

/// Every `gh ... release ... create|edit ...` command: the verb, then its
/// tokens. Options may sit anywhere (`gh -R x release create`,
/// `gh release -R x create`).
fn release_commands(text: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for l in logical_lines(text) {
        let toks = shell_tokens(&l);
        for cmd in commands(&toks) {
            for (i, _) in cmd.iter().enumerate().filter(|(_, t)| *t == "gh") {
                let sub = &cmd[i..];
                if let Some(j) =
                    verb_position(sub).filter(|j| matches!(sub[*j].as_str(), "create" | "edit"))
                {
                    out.push(sub[j..].to_vec());
                }
            }
        }
    }
    out
}

/// A boolean flag set to anything but false: bare, `=true`, `=1`, or a short
/// flag bare or bundled (`-d`, `-dp`).
fn flag_on(cmd: &[String], long: &str, short: char) -> bool {
    cmd.iter().any(|t| {
        if let Some(v) = t.strip_prefix(long) {
            return v.is_empty() || (v.starts_with('=') && !v[1..].eq_ignore_ascii_case("false"));
        }
        t.starts_with('-') && !t.starts_with("--") && t.contains(short)
    })
}

/// `--latest=false` / `=0` / `=no`: the release is explicitly NOT Latest.
fn latest_off(cmd: &[String]) -> bool {
    cmd.iter().any(|t| {
        t.strip_prefix("--latest=")
            .is_some_and(|v| matches!(v.to_lowercase().as_str(), "false" | "0" | "no"))
    })
}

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

/// What is wrong with one release command, if anything.
fn command_violation(cmd: &[String]) -> Option<&'static str> {
    if flag_on(cmd, "--prerelease", 'p') {
        return Some("prerelease");
    }
    if flag_on(cmd, "--draft", 'd') {
        return Some("draft");
    }
    if latest_off(cmd) {
        return Some("latest-off");
    }
    if cmd.iter().any(|t| t.to_lowercase().starts_with("nightly")) {
        return Some("nightly");
    }
    None
}

/// (shell text, expected: the verdict of every release command found, `None` =
/// clean). `no-command` means the parser must find no release command at all.
const CASES: [(&str, &str); 22] = [
    ("gh release create v1 --latest", "ok"),
    (
        "gh release edit v1 --draft=false --prerelease=false --latest",
        "ok",
    ),
    ("gh release create v1 --draft", "draft"),
    ("gh release create v1 --draft;", "draft"),
    ("gh release create v1 --draft=true", "draft"),
    ("gh release create v1 -d", "draft"),
    ("gh release create v1 -dp", "prerelease"),
    ("gh release create v1 --prerelease", "prerelease"),
    ("gh release create v1 --prerelease=1", "prerelease"),
    ("x=$(gh release create v1 --prerelease)", "prerelease"),
    ("gh -R o/r release create v1 --prerelease", "prerelease"),
    ("gh release -R o/r create v1 --draft", "draft"),
    ("gh --repo o/r release create v1 --draft", "draft"),
    ("gh release view a && gh release edit a --draft", "draft"),
    ("gh release create v1 --latest=false", "latest-off"),
    ("gh release create v1 --latest=0", "latest-off"),
    ("gh release create NIGHTLY-1", "nightly"),
    ("gh release create nightly", "nightly"),
    ("gh release create v1 --draft=false --draft", "draft"),
    ("# gh release create v1 --prerelease", "no-command"),
    ("gh release create v1 --latest # --prerelease", "ok"),
    ("gh release view v1", "no-command"),
];

fn verdict(text: &str) -> String {
    let cmds = release_commands(text);
    if cmds.is_empty() {
        return "no-command".into();
    }
    cmds.iter()
        .map(|c| command_violation(c).unwrap_or("ok"))
        .find(|v| *v != "ok")
        .unwrap_or("ok")
        .to_string()
}

#[test]
fn invariant_table() {
    for (text, want) in CASES {
        assert_eq!(verdict(text), want, "{text}");
    }
    // continuation + comment-in-continuation, and the squashed syntax variants.
    let multi = "run: gh   release \\\n  -R o/r \\\n  create \"nightly\" \\\n  --latest\n";
    assert_eq!(verdict(multi), "nightly");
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
