use super::*;

#[test]
fn test_shell_set_in_and_is_a_shell() {
    assert_eq!(shell_set_in("SHELL := /bin/bash"), Some(" /bin/bash"));
    assert_eq!(
        shell_set_in("export SHELL = /usr/bin/python3"),
        Some(" /usr/bin/python3")
    );
    assert!(is_a_shell("/bin/bash"));
    assert!(is_a_shell("/usr/bin/env dash"));
    assert!(!is_a_shell("/usr/bin/python3"));
    assert!(!is_a_shell("pwsh"));
    assert!(is_a_shell("${shell which bash}"));
    assert!(is_a_shell("$(or $(findstring #,x),/bin/bash)"));
}

#[test]
fn test_shell_of_detects_oneshell_and_non_shell() {
    let lines = joined_lines(".ONESHELL:\nSHELL := /usr/bin/python3\nall:\n\tprint(1)\n");
    let shell = Shell::of(&lines);
    assert!(shell.one_script);
    assert!(shell.other_language);
}

#[test]
fn test_shell_heredoc_tracks_body_until_delimiter() {
    let lines = joined_lines(".ONESHELL:\nall:\n\tcat <<EOF\n");
    let mut shell = Shell::of(&lines);
    shell.read_command("cat <<EOF");
    assert_eq!(
        shell.state_after("body # not a comment"),
        State::Quoted('\'')
    );
    shell.read_command("EOF");
    assert_eq!(shell.state_after("echo hi # comment"), State::Comment);
}

#[test]
fn test_shell_joined_keeps_newline_after_comment_split() {
    let shell = Shell::default();
    let command = format!("echo hi # note{SPLIT}echo next");
    assert_eq!(shell.joined(&command, false), "echo hi # note\necho next");
}

#[test]
fn test_shell_read_command_and_joined_handle_multiline_heredoc() {
    let lines = joined_lines(".ONESHELL:\nall:\n\tcat <<EOF # note \\\n\tEOF\n\techo hi # c\n");
    let mut shell = Shell::of(&lines);
    let cmd = shell.joined(&format!("cat <<EOF # note {SPLIT}EOF"), true);
    assert_eq!(cmd, "cat <<EOF # note \nEOF");
    shell.read_command(&cmd);
    assert_eq!(shell.state_after("echo hi # c"), State::Comment);

    let shell2 = Shell::of(&lines);
    let cmd2 = shell2.joined(&format!("cat <<'EOF' # note {SPLIT}hello {SPLIT}EOF"), true);
    assert_eq!(cmd2, "cat <<'EOF' # note \nhello \\\nEOF");
}

#[test]
fn test_shell_of_ignores_conditions_and_oneshell_variable() {
    let lines = joined_lines(".ONESHELL := 0\nifeq (a, SHELL = python3)\nendif\nall:\n\t@true\n");
    let shell = Shell::of(&lines);
    assert!(!shell.one_script);
    assert!(!shell.other_language);
}

#[test]
fn test_shell_joined_does_not_panic_or_erase_newline_after_empty_comment_continuation() {
    let shell = Shell {
        one_script: true,
        ..Shell::default()
    };
    let cmd = format!("echo a # c{SPLIT}{SPLIT}echo b");
    assert_eq!(shell.joined(&cmd, false), "echo a # c\necho b");
    assert_eq!(shell.joined(&cmd, true), "echo a # c\necho b");

    let spaced = format!("echo a # c{SPLIT}   {SPLIT}echo b");
    assert_eq!(shell.joined(&spaced, false), "echo a # c\necho b");

    let non_oneshell = Shell::default();
    assert_eq!(non_oneshell.joined(&cmd, false), "echo a # c\necho b");
}

#[test]
fn test_shell_joined_tracks_multiline_heredoc_without_oneshell() {
    let shell = Shell::default();
    let cmd = format!("cat <<'EOF' # note {SPLIT}hello {SPLIT}EOF");
    assert_eq!(
        shell.joined(&cmd, true),
        "cat <<'EOF' # note \nhello \\\nEOF"
    );
}

#[test]
fn test_shell_of_handles_append_self_ref_tab_indent_define_and_python_oneshell() {
    let lines = joined_lines("SHELL := /bin/bash\nSHELL += -e\nSHELL := $(SHELL)\nall:\n\t@true\n");
    let shell = Shell::of(&lines);
    assert!(!shell.other_language);

    let tab_py =
        joined_lines("ifeq ($(USE_PY),1)\n\tSHELL := /usr/bin/python3\nendif\nall:\n\t@true\n");
    assert!(Shell::of(&tab_py).other_language);

    let def = joined_lines(
        "define SHELL =\n.ONESHELL:\nSHELL := /usr/bin/python3\nendef\n.ONESHELL: FOO := bar\n",
    );
    let def_shell = Shell::of(&def);
    assert!(!def_shell.one_script);
    assert!(!def_shell.other_language);

    let mut py = Shell {
        one_script: true,
        other_language: true,
        ..Shell::default()
    };
    py.read_command("s = \"\"\"");
    assert_eq!(
        py.joined(&format!("# not a comment {SPLIT}world\"\"\""), true),
        "# not a comment \\\nworld\"\"\""
    );

    let sh = Shell::default();
    assert_eq!(
        sh.joined(&format!("echo a\\  {SPLIT}b"), true),
        "echo a\\  b"
    );
    assert_eq!(
        sh.joined(
            &format!("echo a\\  {SPLIT}# comment {SPLIT}echo next"),
            true
        ),
        "echo a\\  # comment \necho next"
    );
    assert_eq!(
        sh.joined(&format!("echo {SPLIT}\u{00A0}hi"), true),
        "echo \u{00A0}hi"
    );
    assert_eq!(
        sh.joined(&format!("echo a{SPLIT}{SPLIT}b"), true),
        "echo ab"
    );
    assert_eq!(
        sh.joined(&format!("true &{SPLIT}{SPLIT}& echo ok"), true),
        "true && echo ok"
    );
    assert_eq!(
        sh.joined(&format!("echo a\\ {SPLIT}{SPLIT}b"), true),
        "echo a\\ b"
    );
    assert_eq!(sh.joined(&format!("echo a{SPLIT}"), false), "echo a");
    assert_eq!(sh.joined(&format!("{SPLIT}echo a"), false), "echo a");
    assert_eq!(sh.joined(&format!("{SPLIT}@echo a"), false), " @echo a");
    let sed_def = joined_lines(
        "define SED_INSERT\n1i\\\nendef\n.ONESHELL:\nSHELL := /usr/bin/python3\nall:\n\tprint(1)\n",
    );
    let sed_sh = Shell::of(&sed_def);
    assert!(sed_sh.one_script);
    assert!(sed_sh.other_language);
    let post_def =
        joined_lines("all:\n\t@true\ndefine M\nbody\nendef\n\tSHELL := /usr/bin/python3\n");
    assert!(Shell::of(&post_def).other_language);

    // Heredoc body must not start while a quote on the opening line is still open.
    let mut hd = Shell {
        one_script: true,
        ..Shell::default()
    };
    hd.read_command("cat <<EOF && echo \"hello");
    hd.read_command("world\"");
    hd.read_command("body");
    hd.read_command("EOF");
    assert_eq!(
        hd.joined(&format!("echo ok # note {SPLIT}echo next"), false),
        "echo ok # note \necho next"
    );
    let sq_hd = format!("cat <<EOF && echo 'hello {SPLIT}world' # note {SPLIT}echo next");
    assert_eq!(
        Shell::default().joined(&sq_hd, true),
        "cat <<EOF && echo 'hello \\\nworld' # note \necho next"
    );
    let mut prem = Shell {
        one_script: true,
        ..Shell::default()
    };
    prem.read_command("cat <<EOF && echo '");
    prem.read_command("EOF");
    prem.read_command("'");
    assert_eq!(
        prem.state_after("body # not a comment "),
        State::Quoted('\'')
    );
    prem.read_command("EOF");
    assert_eq!(prem.state_after("echo ok # c"), State::Comment);
}
