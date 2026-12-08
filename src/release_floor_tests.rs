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

fn split_case_arm<'a>(block: &'a str, arm: &str) -> &'a str {
    let start = block
        .find(arm)
        .unwrap_or_else(|| panic!("missing case arm `{arm}`"));
    let rest = &block[start..];
    let end = rest.find(";;").unwrap_or(rest.len());
    &rest[..end]
}

fn assert_download_verify_extract_order(
    block: &str,
    url_part: &str,
    sha_var: &str,
    name_var: &str,
    install_cmd: &str,
) {
    let curl_needle =
        format!("curl -fsSL --retry 3 -o \"${{TOOLS_DIR}}/${{{name_var}}}.tar.xz\" \"{url_part}");
    let sha_needle = format!("printf '%s  %s\\n' \"${sha_var}\" \"${{TOOLS_DIR}}/${{{name_var}}}.tar.xz\" | sha256sum -c -");
    let tar_needle =
        format!("tar -xJf \"${{TOOLS_DIR}}/${{{name_var}}}.tar.xz\" -C \"$TOOLS_DIR\"");

    let curl_pos = block
        .find(&curl_needle)
        .unwrap_or_else(|| panic!("missing curl: {curl_needle}"));
    let sha_pos = block
        .find(&sha_needle)
        .unwrap_or_else(|| panic!("missing exact sha256 verify: {sha_needle}"));
    let tar_pos = block
        .find(&tar_needle)
        .unwrap_or_else(|| panic!("missing tar extract: {tar_needle}"));
    let inst_pos = block
        .find(install_cmd)
        .unwrap_or_else(|| panic!("missing install cmd: {install_cmd}"));

    assert!(
        curl_pos < sha_pos,
        "curl must precede sha256sum -c - for {name_var}"
    );
    assert!(
        sha_pos < tar_pos,
        "sha256sum -c - must precede tar -xJf for {name_var}"
    );
    assert!(
        tar_pos < inst_pos,
        "tar -xJf must precede {install_cmd} for {name_var}"
    );
}

#[test]
fn gnu_install_step_is_pinned_verified_and_precedes_require_step() {
    let install_pos = WF
        .find("      - name: Install gnu build tools")
        .expect("missing Install gnu build tools step");
    let require_pos = WF
        .find("      - name: Require build tools")
        .expect("missing Require build tools step");
    assert!(
        install_pos < require_pos,
        "Install gnu build tools must run before Require build tools"
    );

    let s = step("Install gnu build tools");
    assert!(
        line_with(s, "if:").contains("-gnu"),
        "install step not gnu-gated"
    );
    assert!(
        s.contains("RUNNER_TEMP"),
        "install step must stage tools in RUNNER_TEMP"
    );
    assert!(
        s.contains("GITHUB_PATH"),
        "install step must export staged bin dir via GITHUB_PATH"
    );

    // Split the two tool blocks at the second `case "$ARCH" in` (cargo-zigbuild).
    let first_case = s.find("case \"$ARCH\" in").expect("missing zig arch case");
    let second_case = s[first_case + 1..]
        .find("case \"$ARCH\" in")
        .map(|o| first_case + 1 + o)
        .expect("missing cargo-zigbuild arch case");
    let zig_block = &s[first_case..second_case];
    let zb_block = &s[second_case..];

    // Assert exact per-arch (name, digest) pairing and unknown-arch exit 1 inside EACH block.
    let zig_x64 = split_case_arm(zig_block, "X64)");
    assert!(zig_x64.contains("ZIG_NAME='zig-x86_64-linux-0.15.2'"));
    assert!(zig_x64
        .contains("ZIG_SHA='02aa270f183da276e5b5920b1dac44a63f1a49e55050ebde3aecc9eb82f93239'"));
    let zig_arm = split_case_arm(zig_block, "ARM64)");
    assert!(zig_arm.contains("ZIG_NAME='zig-aarch64-linux-0.15.2'"));
    assert!(zig_arm
        .contains("ZIG_SHA='958ed7d1e00d0ea76590d27666efbf7a932281b3d7ba0c6b01b0ff26498f667f'"));
    assert!(
        split_case_arm(zig_block, "*)").contains("exit 1"),
        "zig unknown arch must exit 1"
    );

    let zb_x64 = split_case_arm(zb_block, "X64)");
    assert!(zb_x64.contains("ZB_NAME='cargo-zigbuild-x86_64-unknown-linux-musl'"));
    assert!(zb_x64
        .contains("ZB_SHA='f09b180a517af0e4dd4bffc921bb88e5ab705452a9dd948c61e489b3020c68c2'"));
    let zb_arm = split_case_arm(zb_block, "ARM64)");
    assert!(zb_arm.contains("ZB_NAME='cargo-zigbuild-aarch64-unknown-linux-gnu'"));
    assert!(zb_arm
        .contains("ZB_SHA='70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601'"));
    assert!(
        split_case_arm(zb_block, "*)").contains("exit 1"),
        "cargo-zigbuild unknown arch must exit 1"
    );

    // Assert exact curl -> sha256sum -c - -> tar -xJf -> install/ln ordering for BOTH tools.
    assert_download_verify_extract_order(
        zig_block,
        "https://ziglang.org/download/0.15.2/",
        "ZIG_SHA",
        "ZIG_NAME",
        "ln -sfn \"${TOOLS_DIR}/${ZIG_NAME}/zig\" \"${BIN_DIR}/zig\"",
    );
    assert_download_verify_extract_order(
        zb_block,
        "https://github.com/rust-cross/cargo-zigbuild/releases/download/v0.24.1/",
        "ZB_SHA",
        "ZB_NAME",
        "install -m 0755 \"${TOOLS_DIR}/${ZB_NAME}/cargo-zigbuild\" \"${BIN_DIR}/cargo-zigbuild\"",
    );

    // Assert staged binaries are version-verified against exact pins.
    assert!(
        zb_block.contains("test \"$(\"${BIN_DIR}/zig\" version)\" = '0.15.2'"),
        "install step must verify staged zig version 0.15.2"
    );
    assert!(
        zb_block.contains(
            "test \"$(\"${BIN_DIR}/cargo-zigbuild\" --version)\" = 'cargo-zigbuild 0.24.1'"
        ),
        "install step must verify staged cargo-zigbuild version 0.24.1"
    );
}
