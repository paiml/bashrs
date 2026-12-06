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
/// no workflow publishes a nightly, a draft or a prerelease (R298a).
///
/// Fail-closed by construction: this does not parse shell. Every logical line
/// (full-line comments dropped, `\` continuations joined, whitespace collapsed,
/// NOTHING else rewritten) that could create or edit a release must EQUAL one
/// of `ALLOWED`; anything else fails, whatever it spells (`${TAG}`, `-R x`,
/// `/usr/bin/gh`, `--latest=f`, a quoted `#`, `--title=nightly`...). `CASES`
/// proves the matcher rejects each such spelling.
const ALLOWED: [&str; 2] = [
    "gh release edit \"$TAG\" --draft=false --prerelease=false --latest",
    "gh release create \"$TAG\" --title \"$TAG\" --generate-notes --latest",
];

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

fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut flush = |cur: &mut String, out: &mut Vec<String>| {
        out.push(cur.split_whitespace().collect::<Vec<_>>().join(" "));
        cur.clear();
    };
    for raw in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let t = raw.trim_end();
        match t.strip_suffix('\\') {
            Some(head) => {
                cur.push_str(head);
                cur.push(' ');
            }
            None => {
                cur.push_str(t);
                flush(&mut cur, &mut out);
            }
        }
    }
    if !cur.trim().is_empty() {
        flush(&mut cur, &mut out); // an unterminated trailing `\` is still a line
    }
    out
}

/// Read-only release commands that never change a release's state.
fn is_read_only(l: &str) -> bool {
    let l = l.strip_prefix("if ").unwrap_or(l);
    let l = l.strip_suffix("; then").unwrap_or(l);
    let one_gh = l.matches("gh ").count() == 1;
    let verbs = [
        "gh release view ",
        "gh release download ",
        "gh release list ",
        "gh release upload ",
    ];
    let write_words = [
        "create", "edit", "delete", "-x", "--method", "--input", "-f",
    ];
    let gh_read = one_gh
        && verbs.iter().any(|v| l.starts_with(v))
        && !l.split_whitespace().any(|t| write_words.contains(&t));
    let curl_read = l.starts_with("curl ")
        && ![
            "-x",
            "--request",
            " -d",
            "--data",
            " -f ",
            "--form",
            "--json",
            " -t ",
            "--upload",
        ]
        .iter()
        .any(|w| l.contains(w));
    gh_read || curl_read
}

/// Could this line create, edit or publish a release? Fail-closed and broad:
/// any line that names a release AND runs gh, curl, an API call or an action
/// touches it, unless it is a plain read; it must then equal an `ALLOWED` line.
fn touches_release(line: &str) -> bool {
    let l = line.to_lowercase();
    if !l.contains("release") || is_read_only(&l) {
        return false;
    }
    let runs_gh = l
        .split(|c: char| c.is_whitespace() || "();&|`{}=".contains(c))
        .any(|t| t == "gh" || t.ends_with("/gh"));
    let api = l.contains("api") || l.contains("curl") || l.contains("github-script");
    let action = l.contains("uses:") && !l.contains("uses: ./") && !l.contains("actions/checkout");
    runs_gh || api || action
}

/// `None` = fine; `Some(why)` = violation.
fn line_violation(line: &str) -> Option<&'static str> {
    if touches_release(line) && !ALLOWED.contains(&line) {
        return Some("release command is not one of the two allowed lines");
    }
    // Quotes carry no meaning here: `"draft": true`, `prerelease: 'true'`.
    let squashed: String = line
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
        .collect();
    for bad in [
        "prerelease:true",
        "prerelease=true",
        "draft:true",
        "draft=true",
    ] {
        if squashed.contains(bad) {
            return Some("prerelease/draft setting");
        }
    }
    if squashed.contains("make_latest")
        && !squashed.contains("make_latest:true")
        && !squashed.contains("make_latest=true")
    {
        return Some("make_latest is not true");
    }
    let key = squashed.trim_start_matches('-');
    if ["tag_name", "release_name", "tag"]
        .iter()
        .any(|k| key.starts_with(&format!("{k}:")) || key.starts_with(&format!("{k}=")))
        && squashed.contains("nightly")
    {
        return Some("nightly release name");
    }
    None
}

/// Whole-file pass over the comment-free text: quotes and line breaks are
/// folded away, so a flag split across YAML folded-scalar lines still counts.
fn file_violation(text: &str) -> Option<&'static str> {
    let body: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['"', '\''], "");
    let toks: Vec<&str> = body.split_whitespace().collect();
    let boundary = |t: &str| {
        t.ends_with(';') || matches!(t, "&&" | "||" | "|" | "then" | "do" | "fi" | "else")
    };
    for (i, t) in toks.iter().enumerate() {
        let t = t.trim_end_matches(';');
        let bad_flag = [
            "--draft",
            "--prerelease",
            "--draft=true",
            "--prerelease=true",
            "-d",
            "-p",
            "-dp",
            "-pd",
            "--latest=false",
            "--latest=f",
        ]
        .contains(&t);
        // Walk back to the start of this command: it is a release write when it
        // reads `release create|edit` before reaching a command boundary.
        let mut in_release_write = false;
        for j in (1..i).rev() {
            if boundary(toks[j]) {
                break;
            }
            if toks[j - 1] == "release" && matches!(toks[j], "create" | "edit") {
                in_release_write = true;
                break;
            }
        }
        if bad_flag && in_release_write {
            return Some("draft/prerelease/non-latest flag on a release command");
        }
    }
    None
}

/// (logical line, is it a violation). Every row is a spelling that once passed
/// a weaker matcher, or a valid line that must keep passing.
const CASES: [(&str, bool); 36] = [
    ("gh -R o/r api -X POST repos/o/r/releases", true),
    (
        "gh api repos/o/r/releases -ftag_name=v1 -Fmake_latest=legacy",
        true,
    ),
    ("prerelease: 'true'", true),
    ("\"draft\": true", true),
    ("tag_name: v1-nightly", true),
    ("tag_name=nightly", true),
    (
        "curl -X POST https://api.github.com/repos/o/r/releases -d x",
        true,
    ),
    ("uses: actions/github-script # release", true),
    ("if curl -fsS -A bashrs-release-workflow https://x", false),
    ("gh release view \"$TAG\" >/dev/null 2>&1", false),
    ("prerelease: true", true),
    ("make_latest: false", true),
    (
        "gh release create \"$TAG\" --title \"$TAG\" --generate-notes --latest",
        false,
    ),
    (
        "gh release edit \"$TAG\" --draft=false --prerelease=false --latest",
        false,
    ),
    ("gh release view \"$TAG\" >/dev/null 2>&1", false),
    ("echo \"Created GitHub Release $TAG\"", false),
    (
        "gh release create \"$TAG\" --title \"$TAG\" --generate-notes",
        true,
    ),
    ("gh release create \"$TAG\" --latest --draft", true),
    ("gh release create \"$TAG\" --latest --draft;", true),
    ("gh release create \"$TAG\" --latest -dp", true),
    (
        "gh release create \"$TAG\" --latest --prerelease=true",
        true,
    ),
    ("gh release create \"${TAG}\" --latest --draft", true),
    (
        "gh release create \"${{ github.ref_name }}\" --latest --draft",
        true,
    ),
    (
        "x=$(gh release create \"$TAG\" --latest --prerelease)",
        true,
    ),
    (
        "gh release create \"$TAG\" --notes \"Fix #1\" --draft",
        true,
    ),
    ("gh release create \"$TAG\" --latest=f", true),
    ("gh release create \"$TAG\" --latest=false", true),
    ("gh release create \"$TAG\" --title=nightly --latest", true),
    ("gh release create v1-nightly --latest", true),
    ("/usr/bin/gh release create \"$TAG\" --draft", true),
    ("gh -R o/r release create \"$TAG\" --draft", true),
    ("gh release -R o/r create \"$TAG\" --prerelease", true),
    ("gh api repos/o/r/releases -f draft=true", true),
    ("gh api -X POST repos/o/r/releases", true),
    ("- uses: softprops/action-gh-release@v2", true),
    ("gh release create \"$TAG\" --latest # --prerelease", true),
];

#[test]
fn invariant_table() {
    for (line, bad) in CASES {
        assert_eq!(line_violation(line).is_some(), bad, "{line}");
    }
    // continuation + comment handling on raw text.
    let raw = "  # gh release create v1 --draft\ngh release \\\n  edit \"$TAG\" \\\n  --draft=false --prerelease=false --latest\n";
    let lines = logical_lines(raw);
    assert!(
        lines.iter().all(|l| line_violation(l).is_none()),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("gh release edit")),
        "{lines:?}"
    );
}

#[test]
fn release_create_is_full_and_marked_latest() {
    let lines = logical_lines(RELEASE_WF);
    for want in ALLOWED {
        assert!(
            lines.iter().any(
                |l| l.trim_start_matches(|c| c == ' ' || c == '-').trim() == want
                    || l.trim() == want
            ),
            "release.yml no longer has the exact line: {want}"
        );
    }
}

#[test]
fn no_workflow_makes_a_prerelease_a_draft_or_a_nightly_release() {
    for (name, text) in workflow_code() {
        for l in logical_lines(&text) {
            let l = l.trim();
            assert_eq!(line_violation(l), None, "{name}: {l}");
        }
        assert_eq!(file_violation(&text), None, "{name}");
    }
}

#[test]
fn file_level_folds_scalars_and_quotes() {
    assert!(
        file_violation("run: >-\n  gh release\n  create \"$TAG\" --latest\n  --draft\n").is_some()
    );
    assert!(file_violation("run: |\n  gh release create v1 --latest -p \\\n").is_some());
    assert!(file_violation("run: |\n  gh release create v1 \\\n").is_none());
    assert!(file_violation("run: |\n  gh release create v1 --latest -d\n").is_some());
    assert!(file_violation("run: |\n  gh release edit v1 --latest --latest=false\n").is_some());
    assert!(
        file_violation("run: |\n  cargo build -p x\n  gh release create v1 --latest\n").is_none()
    );
    assert_eq!(logical_lines("gh release create v1 \\").len(), 1);
}
