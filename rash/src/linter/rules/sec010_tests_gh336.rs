//! GH-336: SEC010 must key on the taint of the path variable, not on which
//! command follows the `cd`. `cargo` used to fire only because the name
//! heuristic matched `ARG` inside the word "cargo".

use super::*;
use crate::linter::Severity;

fn script_with(x: &str) -> String {
    format!(
        "#!/usr/bin/env bash\nREPO=\"\"\nwhile [ $# -gt 0 ]; do case \"$1\" in --repo) REPO=\"$2\"; shift;; esac; shift; done\n( cd \"$REPO\" && {x} ) > out.log 2>&1\n"
    )
}

#[test]
fn test_GH336_verdict_independent_of_command_after_cd() {
    let fires = |x: &str| {
        check(&script_with(x))
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error)
    };
    for x in [
        "cargo build",
        "cargo test --no-run",
        "ls",
        "timeout 60 ls",
        "make",
        "rm -rf out",
        "./run.sh",
    ] {
        assert!(fires(x), "SEC010 must fire for `cd \"$REPO\" && {x}`");
    }
}

#[test]
fn test_GH336_cargo_in_a_literal_path_line_does_not_fire() {
    let s = "#!/usr/bin/env bash\ncd /opt/build && cargo build\n";
    assert!(check(s).diagnostics.is_empty());
}

#[test]
fn test_GH336_validated_repo_stays_clear() {
    let s = "#!/usr/bin/env bash\nREPO=\"$2\"\ncase \"$REPO\" in /*) ;; *) exit 2;; esac\ncase \"$REPO\" in *..*) exit 2;; esac\n( cd \"$REPO\" && rm -rf out )\n";
    assert!(check(s)
        .diagnostics
        .iter()
        .all(|d| d.severity != Severity::Error));
}

#[test]
fn test_GH528_positional_inside_child_shell_script_does_not_fire() {
    for line in [
        "bash -c 'cd \"$1\" && ls' _ /opt/build",
        "sh -c 'rm -rf \"$1\"' sh /tmp/x",
        "bash -lc 'cat \"$1\"' _ /etc/hostname",
    ] {
        let s = format!("#!/usr/bin/env bash\n{line}\n");
        assert!(
            check(&s).diagnostics.iter().all(|d| d.code != "SEC010"),
            "{line}"
        );
    }
}

#[test]
fn test_GH528_parent_shell_positional_still_fires() {
    let s = "#!/usr/bin/env bash\nREPO=\"$1\"\ncd \"$REPO\" && ls\n";
    assert!(check(s).diagnostics.iter().any(|d| d.code == "SEC010"));
}

#[test]
fn test_GH528_child_shell_script_with_inner_command_after_space() {
    for line in [
        "bash -c 'set -e; cd \"$1\" && make' _ /fixed",
        "sh -c 'echo hi; cat \"$1\"' _ /etc/hosts",
        "bash -c 'test -d \"$1\" || mkdir -p \"$1\"' _ out",
    ] {
        let s = format!("#!/usr/bin/env bash\n{line}\n");
        assert!(
            check(&s).diagnostics.iter().all(|d| d.code != "SEC010"),
            "{line}"
        );
    }
}

#[test]
fn test_GH528_arg_after_child_shell_script_still_checked() {
    let s = "#!/usr/bin/env bash\nREPO=\"$1\"\nbash -c 'echo x' _ && cd \"$REPO\"\n";
    assert!(check(s).diagnostics.iter().any(|d| d.code == "SEC010"));
}

#[test]
fn test_GH336_direct_positional_cd_fires() {
    let s = "#!/usr/bin/env bash\ncd \"$1\" && rm -rf out\n";
    assert!(
        check(s)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "cd \"$1\" is external input"
    );
}

#[test]
fn test_GH336_read_r_validated_stays_clear() {
    let s = "#!/usr/bin/env bash\nset -euo pipefail\ntd=$(mktemp -d)\nread -r r < \"$td/f\"\nif [[ \"$r\" == *..* ]] || [[ \"$r\" != /* ]]; then exit 2; fi\nout=$(cd \"$r\" && cargo build 2>&1); echo \"$out\"\n";
    assert!(check(s).diagnostics.iter().all(|d| d.code != "SEC010"));
}

fn sec010_fires(s: &str) -> bool {
    check(s).diagnostics.iter().any(|d| d.code == "SEC010")
}

#[test]
fn test_GH336_stdin_cat_substitution_is_external() {
    for src in [
        "r=$(cat)",
        "r=$(cat -)",
        "r=$(cat /dev/stdin)",
        "r=$(cat <&0)",
        "r=`cat`",
        "r=$(cat 2>/dev/null)",
    ] {
        for sink in ["cd \"$r\"", "rm -rf \"$r\""] {
            let s = format!("#!/usr/bin/env bash\n{src}\n{sink}\n");
            assert!(
                sec010_fires(&s),
                "SEC010 must fire for `{src}` then `{sink}`"
            );
        }
    }
}

#[test]
fn test_GH336_file_cat_substitution_stays_clean() {
    for src in [
        "r=$(cat \"$ROOT/VERSION\")",
        "r=$(cat VERSION)",
        "r=$(cat < VERSION)",
        "r=$(cat <<EOF)",
    ] {
        let s = format!("#!/usr/bin/env bash\nROOT=/opt/app\n{src}\ncd \"$r\"\n");
        assert!(!sec010_fires(&s), "SEC010 must stay silent for `{src}`");
    }
}

#[test]
fn test_GH336_cat_args_end_at_control_operators() {
    for src in [
        "r=$(cat && echo ok)",
        "r=$(cat; echo ok)",
        "r=$(cat | tr a b)",
        "r=`cat && echo ok`",
        "r=$(cat || echo ok)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\ncd \"$r\"\n");
        assert!(sec010_fires(&s), "SEC010 must fire for `{src}`");
    }
}

#[test]
fn test_GH336_cat_redirect_target_is_not_a_file_operand() {
    for src in [
        "r=$(cat 2> /dev/null)",
        "r=$(cat > /dev/null)",
        "r=$(cat 2>/dev/null)",
        "r=$(cat >/dev/null)",
        "r=$(cat >> log.txt)",
        "r=$(cat 2>&1)",
        "r=$(cat &>/dev/null)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\nrm -rf \"$r\"\n");
        assert!(sec010_fires(&s), "SEC010 must fire for `{src}`");
    }
}

#[test]
fn test_GH336_cat_unspaced_and_quoted_stdin_forms() {
    for src in [
        "r=$(cat </dev/stdin)",
        "r=$(cat 0</dev/stdin)",
        "r=$(cat \"/dev/stdin\")",
        "r=$(cat < \"/dev/stdin\")",
        "r=$(cat <&0)",
        "r=$(cat 0<&0)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\ncd \"$r\"\n");
        assert!(sec010_fires(&s), "SEC010 must fire for `{src}`");
    }
}

#[test]
fn test_GH336_cat_outside_command_position_is_not_stdin() {
    for src in [
        "r=$(dirname /opt/cat)",
        "r=$(basename cat)",
        "r=$(cat \"$ROOT/VERSION\" && echo ok)",
        "r=$(cat 2>/dev/null VERSION)",
        "r=$(cat <VERSION)",
    ] {
        let s = format!("#!/usr/bin/env bash\nROOT=/opt/app\n{src}\ncd \"$r\"\n");
        assert!(!sec010_fires(&s), "SEC010 must stay silent for `{src}`");
    }
}

#[test]
fn test_GH336_cat_nonzero_fd_input_redirect_still_reads_stdin() {
    for src in [
        "r=$(cat 3</dev/null)",
        "r=$(cat 3<file.txt)",
        "r=$(cat 3< file.txt)",
        "r=$(cat 3<&0)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\ncd \"$r\"\n");
        assert!(sec010_fires(&s), "SEC010 must fire for `{src}`");
    }
}

#[test]
fn test_GH336_cat_stdin_in_extended_command_positions() {
    for src in [
        "r=$(! cat)",
        "r=$(if true; then cat; fi)",
        "r=$(if false; then echo x; else cat; fi)",
        "r=$(if false; then echo x; elif true; then cat; fi)",
        "r=$(while true; do cat; done)",
        "r=$(until false; do cat; done)",
        "r=$(IFS= cat)",
        "r=$(A=1 B=2 cat)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\ncd \"$r\"\n");
        assert!(sec010_fires(&s), "SEC010 must fire for `{src}`");
    }
}

#[test]
fn test_GH336_cat_after_non_command_words_stays_silent() {
    for src in [
        "r=$(echo then cat)",
        "r=$(echo FOO=1 cat)",
        "r=$(echo ! cat)",
    ] {
        let s = format!("#!/usr/bin/env bash\n{src}\ncd \"$r\"\n");
        assert!(!sec010_fires(&s), "SEC010 must stay silent for `{src}`");
    }
}

// GH-336 (bashrs#336, multi-line): an unvalidated `cd "$VAR"` moves the working
// directory for every later line. A later literal `rm -rf` on its own line
// must be flagged; the old line-keyed check said nothing about it.
fn sec010_lines(src: &str) -> Vec<usize> {
    check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SEC010")
        .map(|d| d.span.start_line)
        .collect()
}

#[test]
fn test_GH336_rm_after_tainted_cd_on_later_line_fires() {
    let lines = sec010_lines("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf build\n");
    assert!(
        lines.contains(&3),
        "rm -rf on line 3 not flagged after tainted cd: {lines:?}"
    );
}

#[test]
fn test_GH336_cargo_after_tainted_cd_on_later_line_is_not_flagged() {
    let lines = sec010_lines("#!/bin/sh\ncd \"$1\" || exit 1\ncargo build\n");
    assert!(
        !lines.contains(&3),
        "cargo on line 3 is a false positive: {lines:?}"
    );
}

#[test]
fn test_GH336_literal_absolute_cd_resets_carried_taint() {
    let lines =
        sec010_lines("#!/bin/sh\ncd \"$1\" || exit 1\ncd /opt/app || exit 1\nrm -rf build\n");
    assert!(
        !lines.contains(&4),
        "rm after literal cd still flagged: {lines:?}"
    );
}

#[test]
fn test_GH336_quoted_absolute_rm_after_tainted_cd_is_not_relative() {
    let lines = sec010_lines("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"/tmp/build\"\n");
    assert!(
        !lines.contains(&3),
        "quoted absolute rm misread as relative: {lines:?}"
    );
}

#[test]
fn test_multiline_child_shell_with_clean_arg_stays_clear() {
    let src = "#!/bin/sh\nt=$(mktemp -d)\nsudo -u appuser sh -c '\n  cd \"$1\" && git init -q r && cd r\n  [ -d .git ]' _ \"$t\"\n";
    let errs: Vec<_> = check(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .collect();
    assert!(errs.is_empty(), "expected 0 SEC010 errors, got: {errs:?}");
}

#[test]
fn test_multiline_child_shell_with_external_forwarded_arg_fires() {
    let src = "#!/bin/sh\nsh -c '\n  cd \"$1\" && rm -rf out\n' _ \"$1\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "external forwarded arg must still fire SEC010"
    );
}

#[test]
fn test_multiline_child_shell_continued_external_arg_fires() {
    let src = "#!/bin/sh\nsh -c '\n  cd \"$1\"\n' _ \\\n  \"$1\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "line-continued external forwarded arg must still fire SEC010"
    );
}

#[test]
fn test_unclosed_multiline_child_shell_fails_closed() {
    let src = "#!/bin/sh\nsh -c '\n  cd \"$1\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "unclosed child shell quote must fail closed"
    );
}

#[test]
fn test_multiline_child_shell_cmd_subst_forwarded_arg_fires() {
    let src = "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"$(curl -s https://example.com/p)\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "command substitution forwarded arg must fail closed"
    );
}

#[test]
fn test_multiline_child_shell_nested_sh_c_with_external_arg_fires() {
    let src = "#!/bin/sh\nsh -c '\n  sh -c \"echo nested\"\n  rm -rf \"$1\"\n' _ \"$1\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "nested sh -c inside tainted child shell must still fire SEC010"
    );
}

#[test]
fn test_inline_comment_sh_c_does_not_mask_following_line() {
    let src = "#!/bin/sh\necho ok # sh -c 'fake\nrm -rf \"$1\"\n# '\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "inline comment sh -c must not mask following code"
    );
}

#[test]
fn test_escaped_single_quote_child_shell_fails_closed() {
    let src = "#!/bin/sh\nsh -c 'echo '\\''hi'\\''; rm -rf \"$1\"' _ \"$1\"\n";
    assert!(
        check(src)
            .diagnostics
            .iter()
            .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
        "adjacent escaped single-quote child shell must fail closed"
    );
}

#[test]
fn test_child_shell_redirections_and_hash_args_still_fire() {
    for src in [
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' 2>&1 _ \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' >|/dev/null _ \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' &>/dev/null _ \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ ${1#prefix}\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$2\"\n' _ $# \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' foo#0 \"$1\"\n",
        "#!/bin/bash\nbash -c '\n  rm -rf \"$1\"\n' <(true) \"$1\"\n",
        "#!/bin/bash\nbash -c '\n  cat \"$1\"\n' _ <(curl -s https://example.com)\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_adjacent_concat_and_multiline_quoted_args_fire() {
    for src in [
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n  echo \"it'\"'\"'s\"\n' _ \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"prefix\n$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' 'prog\nname' \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${@}\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${*}\"\n",
        "#!/bin/sh\nt=/safe\nt=\"$1\"; sh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nt=\"$1\"; sh -c ' rm -rf \"$1\"' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_non_code_sh_c_in_quotes_heredoc_and_comments_never_masks_top_level() {
    for src in [
        "#!/bin/sh\nfoo=\"\n  sh -c '\n\"\nrm -rf \"$1\"\nbar=\"'\"\n",
        "#!/bin/sh\ncat <<EOF\nsh -c '\nEOF\nrm -rf \"$1\"\necho \"'\"\n",
        "#!/bin/sh\necho ok;# sh -c 'fake\nrm -rf \"$1\"\necho \"'\"\n",
        "#!/bin/bash\necho $'\\' sh -c '\nrm -rf \"$1\"\necho \"'\"\n",
        "#!/bin/sh\n(true)# sh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\nx=1\necho \"${x:-sh -c '}\"\nrm -rf \"$1\"\n# ' ; }\"\n",
        "#!/bin/sh\ncat <<123 >/dev/null\nsh -c '\n123\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<E\\OF >/dev/null\nE\nsh -c '\nEOF\nrm -rf \"$1\"\necho ' # '\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "non-code sh -c must not mask top-level rm for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_braced_expansions_taint_poisoning_and_env_sources_fire() {
    for src in [
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' ${x:-;} \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' ${PWD:+)} \"$1\"\n",
        "#!/bin/bash\nshopt -s extglob\nsh -c '\n  rm -rf \"$2\"\n' _ @(a) \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${PWD:+$1}\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${0:+$1}\"\n",
        "#!/bin/sh\nx=\"\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"${x:-$1}\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${!@}\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"${!*}\"\n",
        "#!/bin/sh\nt=\"$1\"\nsh -c '\n  t=/safe\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\" t=safe\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  rm -rf \"$T\"\n'\n",
        "#!/bin/sh\nT=\"$1\" sh -c '\n  rm -rf \"$T\"\n'\n",
        "#!/bin/sh\necho \"$1\" | sh -c '\n  read -r p\n  rm -rf \"$p\"\n'\n",
        "#!/bin/sh\nsh -c '\n  p=$(curl -s https://example.com/p)\n  rm -rf \"$p\"\n'\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_set_xargs_splicing_heredoc_and_backtick_fire() {
    for src in [
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  set -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\necho \"$1\" | sh -c '\n  read -r p\n  set -- \"$p\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nsh -c '\n  p=$(curl -s https://example.com/p)\n  set -- \"$p\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\necho \"$1\" | xargs sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nprintf '%s\\n' \"$1\" | xargs -I{} sh -c '\n  rm -rf \"$1\"\n' _ {}\n",
        "#!/bin/sh\nd=$1\nfind $d -exec sh -c '\n  rm -rf \"$1\"\n' _ {} \\;\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' foo\\\n#bar \"$1\"\n",
        "#!/bin/sh\nt=/safe\nt1=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ $t\\\n1\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' 2>\\\n&1 _ \"$1\"\n",
        "#!/bin/sh\nx=1\necho \"${x:-a; sh -c '}\"\nrm -rf \"$1\"\n# ' ; }\"\n",
        "#!/bin/sh\nx=1\necho \"${x:-\nsh -c '}\"\nrm -rf \"$1\"\n# ' ; }\"\n",
        "#!/bin/sh\ncat <<'E'OF >/dev/null\nE\nsh -c '\nEOF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<.EOF >/dev/null\nsh -c '\n.EOF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<\\123 >/dev/null\nsh -c '\n123\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<@ >/dev/null\nsh -c '\n@\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<E:OF >/dev/null\nE\nsh -c '\nE:OF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\necho \"((\"; cat <<123 >/dev/null\nsh -c '\n123\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\n(( true ) )\ncat <<EOF >/dev/null\nsh -c '\nEOF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\necho `# sh -c '\n`\nrm -rf \"$1\"\necho ' # '\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_chained_wrappers_escapes_heredocs_and_ambient_fire() {
    for src in [
        "#!/bin/sh\necho $(true)#'\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\necho `true`#'\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\necho \\ # \"\n  sh -c '\n\"\nrm -rf \"$1\"\n# '\n",
        "#!/bin/sh\nprintf '%s\\n' \"$1\" | env xargs sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\necho \"$1\" | sudo xargs sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\necho \"$1\" | timeout 10 xargs sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nprintf '%s\\n' \"$1\" | xargs -I \\; sh -c '\n  rm -rf \"$1\"\n' _ \\;\n",
        "#!/bin/sh\necho \"$1\" | xargs -d \\; sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _\\ # \"$1\"\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$2\"\n' _ \\;#foo \"$1\"\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  { set -- \"$T\"; }\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\necho \"$1\" | sh -c '\n  while read -r p; do set -- \"$p\"\n    rm -rf \"$1\"\n  done\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  \\set -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  eval \"set -- \\$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  set -o \\\n  errexit -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\ncat <<\"E\\\\OF\" >/dev/null\nE\\\\OF\nsh -c '\nE\\OF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\ncat <<EOF >/dev/null\nEOF \nsh -c '\nEOF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\n((cat <<EOF >/dev/null))\nsh -c '\nEOF\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\necho $(( ((1) ) )); cat <<123 >/dev/null\nsh -c '\n123\nrm -rf \"$1\"\n# '\n",
        "#!/bin/sh\nx=1\necho \"${x:-'}\"\necho '}\"\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\nx=1\necho \"${x:-\"}\"$(echo '\"' \\') ; sh -c '}\"\nrm -rf \"$1\"\n# ' ; }\"\n",
        "#!/bin/sh\nx=1; t=\"$1\"; sh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_ambient_forwarded_arg_not_silenced() {
    let src = "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' _ \"$USER_FILE\"\n";
    assert!(
        check(src).diagnostics.iter().any(|d| d.code == "SEC010"),
        "ambient forwarded arg must not be silenced"
    );
}

#[test]
fn test_child_shell_cd_does_not_reset_parent_cwd_taint() {
    let src = "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n'\nrm -rf build\n";
    let errs: Vec<usize> = check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .map(|d| d.span.start_line)
        .collect();
    assert!(
        errs.contains(&6),
        "rm -rf build on line 6 must still fire SEC010 Error after child cd /safe, got: {errs:?}"
    );
}

#[test]
fn test_child_shell_set_euo_pipefail_and_timeout_stay_clear() {
    let src = "#!/bin/sh\nt=$(mktemp -d)\ntimeout 30 bash -c '\n  set -euo pipefail\n  cd \"$1\" && ls\n' _ \"$t\"\n";
    let errs: Vec<_> = check(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .collect();
    assert!(errs.is_empty(), "expected 0 SEC010 errors, got: {errs:?}");
}

#[test]
fn test_child_shell_brace_formfeed_case_func_and_multi_assign_fire() {
    for src in [
        "#!/bin/sh\nprintf '%s\\n' \"$1\" | xargs -I { sh -c '\n  rm -rf \"$1\"\n' _ {\n",
        "#!/bin/sh\necho \"$1\" | xargs -d { sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' \x0c# \"$1\"\n",
        "#!/bin/sh\ncat <<EOF >/dev/null\nEOF\x0c\nsh -c '\nEOF\nrm -rf \"$1\"\necho \\'\n",
        "#!/bin/sh\necho \x0c# \"\nsh -c '\n\"\nrm -rf \"$1\"\n# '\n",
        "#!/bin/sh\nx=\"$(\n  case foo in\n    esac ) echo \"\nsh -c '\n\" ;;\n  esac\n)\"\nrm -rf \"$1\"\necho \\'\n",
        "#!/bin/sh\nx=\"$(if true; then case b in\na) echo '\"\nsh -c ' ;; esac; fi)\"\nrm -rf \"$1\"\n# '\n",
        "#!/bin/sh\nx=$(cat <<EOF; (\n\"\nEOF\necho ok))\necho \"))\nEOF\nsh -c '\n\"\nrm -rf \"$1\"\necho \\'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  set>/dev/null -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  s\\\net -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  ${u}set -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  c=set; \"$c\" -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  $(echo set) -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  : && f() {\n    rm -rf \"$1\"\n  }\n  f \"$T\"\n'\n",
        "#!/bin/sh\necho $'\\' '\nsh -c '\nrm -rf \"$1\"\n# '\n",
        "#!/bin/sh\nt=/safe\nx=1; t=\"$1\"; sh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nx=1; t=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nprintf -v t '%s' \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_clobber_redirect_multiline_hash_regex_and_var_writes_fire() {
    for src in [
        "#!/bin/sh\necho \"$1\" | xargs >|nohup sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nfind \"$1\" -exec >|nohup sh -c '\n  rm -rf \"$1\"\n' _ {} \\;\n",
        "#!/bin/sh\ny=\"\n# `echo \\\"'\\\"`\n# \"'`\"\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/bash\n[[ a =~ (#) ]] && echo '\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/bash\n[[ a =~ a|# ]] && echo '\nsh -c '\nrm -rf \"$1\"\necho ' # '\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  f( ) {\n    rm -rf \"$1\"\n  }\n  f \"$T\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  c=set\n  </dev/null \"$c\" -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  c=set\n  command -- \"$c\" -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  alias x=set\n  x -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/bash\nexport T=\"$1\"\nbash -c '\n  s{e..e}t -- \"$T\"\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\nexport T=\"$1\"\nsh -c '\n  c=set\n  trap \"\\\"$c\\\" -- \\\"$T\\\"\n  rm -rf \\\"\\$1\\\"\" EXIT\n'\n",
        "#!/bin/sh\nt=/safe; t=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nx=1 t=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nexport x=1 t=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=\"\"\n: \"${t:=$1}\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nfor t; do\n  sh -c '\n    rm -rf \"$1\"\n  ' _ \"$t\"\ndone\n",
        "#!/bin/bash\nt=/safe/\nt+=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/bash\nt=/safe\nt[0]=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_internal_ambient_cd_still_warns() {
    let src = "#!/bin/sh\nsh -c '\n  cd \"$FOO\" || exit 1\n  rm -rf build\n'\n";
    let lines: Vec<usize> = check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SEC010")
        .map(|d| d.span.start_line)
        .collect();
    assert!(
        lines.contains(&4),
        "rm -rf build on line 4 must still fire SEC010 Warning after child cd \"$FOO\", got: {lines:?}"
    );
}

#[test]
fn test_child_shell_redir_hash_tilde_shadowing_loops_and_env_hijack_fire() {
    for src in [
        "#!/bin/sh\nsh -c '\n  rm -rf \"$1\"\n' >|# _ \"$1\"\n",
        "#!/bin/bash\nbash -c '\n  rm -rf \"$1\"\n' >&# _ \"$1\"\n",
        "#!/bin/sh\nHOME=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ ~\n",
        "#!/bin/sh\nHOME=\"$1\"\nt=~\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nexport 't'=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\nreadonly 't'=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nA=\"$1\"\nsh() { command sh \"$@\" \"$A\"; }\nsh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\np=\"$1\"\nsudo() { \"$@\" _ \"$p\"; }\nsudo sh -c '\n  rm -rf \"$1\"\n'\n",
        "#!/bin/sh\np=\"$1\"\nmktemp() {\n  echo \"$p\"\n}\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nalias env='xargs'\nenv sh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nt=/safe\ni=\"\"\nwhile [ \"$i\" != \"xx\" ]; do\n  sh -c '\n    rm -rf \"$1\"\n  ' _ \"$t\"\n  t=\"$1\"\n  i=\"${i}x\"\ndone\n",
        "#!/bin/bash\npushd \"$1\" >/dev/null\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/sh\nexport TMPDIR=\"$1\"\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_conditional_clean_assign_does_not_silence_ambient() {
    for src in [
        "#!/bin/sh\nif false; then\n  t=/safe\nfi\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\n: && cleanup() {\n  sh -c '\n    rm -rf \"$1\"\n  ' _ \"$t\"\n}\nt=\"$1\"\ncleanup\n",
    ] {
        assert!(
            check(src).diagnostics.iter().any(|d| d.code == "SEC010"),
            "SEC010 must not be silenced for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_inherits_tainted_parent_cwd_for_relative_rm() {
    let src = "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf build\n' _\n";
    let errs: Vec<usize> = check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .map(|d| d.span.start_line)
        .collect();
    assert!(
        errs.contains(&4),
        "rm -rf build on line 4 must fire SEC010 Error under inherited tainted parent cwd, got: {errs:?}"
    );
}

#[test]
fn test_child_shell_loop_continuations_quoted_cmds_conditionals_and_startup_env_fire() {
    for src in [
        "#!/bin/sh\nt=/safe\nwhile true; do\n  sh -c '\n    rm -rf \"$1\"\n  ' _ \"$t\"\n  t\\\n=\"$1\"\ndone\n",
        "#!/bin/sh\nA=\"$1\"\ni=\"\"\nwhile [ \"$i\" != \"xx\" ]; do\n  sh -c '\n    rm -rf \"$1\"\n  ' _\n  sh() { command sh \"$@\" \"$A\"; }\n  i=\"${i}x\"\ndone\n",
        "#!/bin/sh\np=\"$1\"\nt=/safe\ni=\"\"\nwhile [ \"$i\" != \"xxx\" ]; do\n  sh -c '\n    rm -rf \"$1\"\n  ' _ \"$t\"\n  mktemp() { echo \"$p\"; }\n  t=$(mktemp -d)\n  i=\"${i}x\"\ndone\n",
        "#!/bin/sh\nt=/safe\n\"r\"ead -r t\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\np=\"$1\"\n\"e\"val 'sh() { command sh \"$@\" \"$p\"; }'\nsh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\n\"c\"d \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/sh\nt=/safe\n\"e\"xport 't'=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nt=/safe\n:;. \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/bash\nexport 'BASH_ENV'=\"$1\"\nbash -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nread -r PATH\nsh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nexport HOME=\"$1\"\nbash -lc '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nexport ZDOTDIR=\"$1\"\nzsh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nif false; then\n  echo done\n  t=/safe\nfi\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nif false; then if true; then\n  echo a\nfi\n  USER_FILE=/safe\nfi\nsh -c '\n  rm -rf \"$1\"\n' _ \"$USER_FILE\"\n",
        "#!/bin/sh\nfalse &&\nt=/safe\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
}

#[test]
fn test_child_shell_relative_cd_positional_preserves_tainted_cwd() {
    let src = "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd \"$1\"\n  rm -rf build\n' _ .\n";
    let errs: Vec<usize> = check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .map(|d| d.span.start_line)
        .collect();
    assert!(
        errs.contains(&5),
        "rm -rf build on line 5 must fire SEC010 Error after relative cd \"$1\", got: {errs:?}"
    );
}

#[test]
fn test_child_shell_quoted_assign_prefix_hash_set_chdir_and_child_cwd_fire() {
    for src in [
        "#!/bin/sh\nt=/safe\nX=\" b \" \"e\"xport 't'=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\np=\"$1\"\nX=\" b \" \"e\"val 'sh() ( /bin/sh \"$@\" \"$p\" )'\nsh -c '\n  rm -rf \"$1\"\n' _\n",
        "#!/bin/sh\nX=\" b \" \"c\"d \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/bash\nhash -p \"$1\" mktemp\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/ksh\nt=/safe\nset -A t \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/zsh\nchdir \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
    for (src, want_line) in [
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd $1/sub\n  rm -rf build\n' _ .\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf $1\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd \"$1\" && rm -rf build\n' _ .\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$FOO\" || exit 1\nsh -c '\n  rm -rf $1\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$FOO\" || exit 1\nsh -c '\n  cd \"$1\" && rm -rf build\n' _ .\n",
            4,
        ),
    ] {
        let lines: Vec<usize> = check(src)
            .diagnostics
            .iter()
            .filter(|d| d.code == "SEC010")
            .map(|d| d.span.start_line)
            .collect();
        assert!(
            lines.contains(&want_line),
            "SEC010 must fire on line {want_line} for:\n{src}\ngot: {lines:?}"
        );
    }
}

#[test]
fn test_child_shell_positive_preceding_allowlist_blocks_zsh_ld_sudo_and_globs() {
    for src in [
        "#!/bin/zsh\nt=/safe\nprint -v t -r -- \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/zsh\nt=/safe\nzparseopts -D -a t x:\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/zsh\nt=/safe\nnoglob \"e\"xport \"t\"=\"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/zsh\nnoglob \"c\"d \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/zsh\n- \"c\"d \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/zsh\nnocorrect \"c\"d \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
        "#!/bin/zsh\nautoload -Uz sh\nsh -c '\n  rm -rf \"$1\"\n' _ /safe\n",
        "#!/bin/sh\nLD_AUDIT=\"$1\"\nexport LD_AUDIT\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nLD_PRELOAD=\"$1\"\nexport LD_PRELOAD\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nDYLD_INSERT_LIBRARIES=\"$1\"\nexport DYLD_INSERT_LIBRARIES\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\nSHELL=\"$1\"\nsudo -s sh -c '\n  rm -rf \"$1\"\n' _ /safe\n",
        "#!/bin/sh\nSUDO_ASKPASS=\"$1\"\nsudo -A sh -c '\n  rm -rf \"$1\"\n' _ /safe\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
    let glob_src = "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n  rm -rf \"$1\"\n' _ *\n";
    let glob_lines = sec010_lines(glob_src);
    assert!(
        glob_lines.contains(&5),
        "forwarded glob must not mask child rm on line 5, got: {glob_lines:?}"
    );
    let safe_src = "#!/bin/sh\nset -euo pipefail\nt=$(mktemp -d)\nsudo -u appuser sh -c '\n  cd \"$1\" && git init -q r\n' _ \"$t\"\n";
    let safe_errs: Vec<_> = check(safe_src)
        .diagnostics
        .into_iter()
        .filter(|d| d.code == "SEC010" && d.severity == Severity::Error)
        .collect();
    assert!(
        safe_errs.is_empty(),
        "set -euo pipefail + mktemp + sudo -u sh -c must stay clear, got: {safe_errs:?}"
    );
}

#[test]
fn test_child_shell_tied_arrays_unquoted_vars_prefix_globs_and_clause_order() {
    for src in [
        "#!/bin/zsh\npath=\"$1\"\nt=$(mktemp -d)\nsh -c '\n  rm -rf \"$1\"\n' _ \"$t\"\n",
        "#!/bin/sh\np='*'\nsh -c '\n  rm -rf \"$1\"\n' _ $p\n",
        "#!/bin/bash\n_=safe\n: \"$1\"\nsh -c '\n  rm -rf \"$1\"\n' _ \"$_\"\n",
        "#!/bin/bash\nBASH_LOADABLES_PATH=\"$1\"\nexport BASH_LOADABLES_PATH\nbash -c '\n  enable -f evil evil\n  rm -rf \"$1\"\n' _ /safe\n",
    ] {
        assert!(
            check(src)
                .diagnostics
                .iter()
                .any(|d| d.code == "SEC010" && d.severity == Severity::Error),
            "SEC010 Error must fire for:\n{src}"
        );
    }
    for (src, want_line) in [
        (
            "#!/bin/sh\nPWD=/safe\ncd \"$1\"\nsh -c '\n  cd /safe\n  rm -rf \"$1\"\n' _ \"$PWD\"\n",
            6,
        ),
        (
            "#!/bin/bash\nDIRSTACK=/safe\ncd \"$1\"\nsh -c '\n  cd /safe\n  rm -rf \"$1\"\n' _ \"$DIRSTACK\"\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nt=*\nsh -c '\n  cd /safe\n  rm -rf \"$1\"\n' _ $t\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nenv -u * bash -c '\n  cd /safe\n  rm -rf \"$1\"\n' _\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf \"$1\"; cd /safe\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf \"$1\" && echo /done\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf \"$1\" # /done\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf \"$1\" /tmp/other\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  true # cd /safe\n  rm -rf \"$1\"\n' _ build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  echo cd /safe\n  rm -rf \"$1\"\n' _ build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd -P \"$1\" || exit 1\nsh -c '\n  rm -rf \"$1\"\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\nif cd \"$1\"; then\n  rm -rf build\nfi\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  echo \"; cd /safe\"\n  rm -rf \"$1\"\n' _ build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  false && cd /safe\n  rm -rf \"$1\"\n' _ build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf \"/tmp/a;b\" \"$1\"\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf -- -\"$1\"\n' _ build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n  cd -\n  rm -rf \"$1\"\n' _ build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n  cd \"-\"\n  rm -rf \"$1\"\n' _ build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  if [ -d /opt/fallback ]; then\n    cd /opt/fallback\n  fi\n  rm -rf \"$1\"\n' _ build\n",
            7,
        ),
        (
            "#!/bin/sh\nsh -c '\n  echo hi\n' _ ; cd \"$1\"\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\nFOO=1 cd \"$1\" || exit 1\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\"\nsh -c ' cd /safe >/dev/null'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\nif true; then\n  cd \"$1\"\n  sh -c ' cd /safe'\n  rm -rf build\nfi\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\"\ntrue && sh -c ' cd /safe'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\"\nsh -c ' cd /safe' _ ~\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\"\nsh -c ' cd /safe && echo \"$HOME\"'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\"\nA=éééé sh -c 'xcdy ab ' _\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd /opt\nsh -c ' cd \"$1\" && rm -rf build' _ \"$1\"\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf build; cd /safe\n' _\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf build # cd /safe\n' _\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  rm -rf build && echo cd /safe\n' _\n",
            4,
        ),
        (
            "#!/bin/sh\nsh -c '\n  cd /safe && cd \"$1\"\n  rm -rf build\n' _ \"$1\"\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd -P /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'cd -P /safe'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'cd -- /safe'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd . && sh -c 'cd /safe'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd -; cd /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c -- '\n  cd /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n'\nrm -rf build\necho \"\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'cat <<EOF\n  cd /safe\nEOF\n'\nrm -rf build\n",
            7,
        ),
        (
            "#!/bin/sh\nx=1; sh -c '\n  echo hi\n                    ' _ \"<<\"\ncd \"$1\"\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\nsh -c '\n  echo hi\n# ' _ ; rm -rf \"$1\"\n",
            4,
        ),
        (
            "#!/bin/sh\nsh -c '\n  echo hi\n# ' _ ; cd \"$1\"\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'cd /safe' \\\n  _\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  echo '\\''hi'\\''\n  cd /safe\n'\nrm -rf build\n",
            7,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -e -c '\n  cd /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  cd /safe\n  cd -\n  rm -rf build\n' _\n",
            6,
        ),
        (
            "#!/bin/sh\nHOME=\"$1\"\ncd \"$1\" || exit 1\ncd ~\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nfalse && cd /safe\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe &\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe | cat\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/zsh\nsh -c '\n  rm -rf \"$1\"\n' >&|/dev/null _ \"$1\"\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ntrue | cd /safe\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\n(true; cd /safe)\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nfalse && { true; cd /safe; }\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'echo hi''\ncd /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/zsh\ncd -q \"$1\" || exit 1\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd >/dev/null \"$1\" || exit 1\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd > /dev/null \"$1\" || exit 1\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd > /dev/null .\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ntrue |& cd /safe\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd >|# \"$1\" || exit 1\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\n(sh -c 'echo hi'; cd /safe)\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c 'echo hi'\"x\"'\ncd /safe\n'\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe &>/dev/null\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd -- -L /safe\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe 2>&1x\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd -; echo back\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd -; rm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\nx=ok\ncd \"$1\" || exit 1\ncd /safe\ncd -; echo \"$x\"\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncat <<EOF\ncd /safe\nEOF\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\n(\n  cd /safe\n)\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nx=$(\n  cd /safe\n)\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c \"\n  cd /safe\n\"\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nif false; then\n  cd /safe\nfi\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\n(\n  case x in\n    a) ;;\n  esac\n  cd /safe\n)\nrm -rf build\n",
            9,
        ),
        (
            "#!/bin/sh\nif cond; then\n  cd \"$1\" || exit 1\nelse\n  cd /safe\nfi\nrm -rf build\n",
            7,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ntrue |&\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf /tmp/other build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf -- -build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf &>/dev/null build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm &>/dev/null -rf build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf &>>/tmp/log build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf -- -\";b\" build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf /tmp/foo && rm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd ->/dev/null\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd \\-\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ncd /safe\ncd $'-'\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf > >(cat) build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rfv > >(tee /tmp/rm.log) build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf > >(cat 'a)b') build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf <(true) build\n",
            3,
        ),
        (
            "#!/bin/bash\nshopt -s extglob\ncd \"$1\" || exit 1\nrm -rf /tmp/@(a) build\n",
            4,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf >&|/dev/null build\n",
            3,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf &>|/dev/null build\n",
            3,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf >>|/dev/null build\n",
            3,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf >>&|/dev/null build\n",
            3,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf &>>|/dev/null build\n",
            3,
        ),
        (
            "#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf >&!/dev/null build\n",
            3,
        ),
        (
            "#!/bin/sh\nprepare() {\n  cd \"$1\" || return 1\n  test -f .skip && return 0\n  cd /safe\n}\nprepare \"$1\"\nrm -rf build\n",
            8,
        ),
        (
            "#!/bin/sh\nprepare() {\n  cd \"$1\" || return 1\n  cd /nonexistent || return 1\n}\nprepare \"$1\"\nrm -rf build\n",
            7,
        ),
        (
            "#!/bin/sh\ncd() { [ \"$1\" = \"/safe\" ] || \\cd \"$@\"; }\ncd \"$1\" || exit 1\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf > >(case x in a) ;; esac) build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nfalse &&\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ntrue ||\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ntrue |\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\n'e'val 'cd() { [ \"$1\" = \"/safe\" ] || command cd \"$@\"; }'\ncd \"$1\" || exit 1\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ne\\val 'cd() { [ \"$1\" = \"/safe\" ] || command cd \"$@\"; }'\ncd \"$1\" || exit 1\ncd /safe\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\n. ./override_cd.sh\ncd \"$1\" || exit 1\ncd /safe\nrm -rf build\n",
            5,
        ),
    ] {
        let lines = sec010_lines(src);
        assert!(
            lines.contains(&want_line),
            "SEC010 must fire on line {want_line} for:\n{src}\ngot: {lines:?}"
        );
    }
}

#[test]
fn test_cwd_reset_severity_and_safe_non_regressions() {
    for (src, want_line) in [
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd -; echo \"$USER_NOTE\"\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd - # return to $DIR\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$FOO\" || exit 1\ncd \"$1\" && rm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\nsh -c '\n  echo \"$1\"\n# ' _ \"$1\" ; rm -rf \"$1\"\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nsh -c '\n  echo hi\n# ' _ ; rm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\nsh -c '\n  echo hi\n' _ \"cat <<\" ; rm -rf \"$1\"\n",
            4,
        ),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010"
                    && d.severity == Severity::Error
                    && d.span.start_line == want_line
            }),
            "SEC010 Error must fire on line {want_line} for:\n{src}\ngot: {diags:?}"
        );
    }
    for (src, safe_line) in [
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /opt/app >/dev/null 2>&1\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /opt/app >|/dev/null\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"/tmp/my build\"\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd /safe2\ncd -\nrm -rf build\n",
            6,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"/tmp/my build\" >/dev/null 2>&1\n",
            3,
        ),
        (
            "#!/bin/sh\ndir=$(mktemp -d)\ncd \"$1\" || exit 1\ncd /opt/app || exit 1\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\nif [ -z \"$1\" ]; then\n  exit 1\nfi\ncd \"$1\" || exit 1\ncd /opt/app || exit 1\nrm -rf build\n",
            7,
        ),
        (
            "#!/bin/sh\nif [ -z \"$1\" ]; then exit 1; fi\ncd \"$1\" || exit 1\ncd /opt/app || exit 1\nrm -rf build\n",
            5,
        ),
    ] {
        let lines = sec010_lines(src);
        assert!(
            !lines.contains(&safe_line),
            "SEC010 must not falsely fire on line {safe_line} for:\n{src}\ngot: {lines:?}"
        );
    }
}

#[test]
fn test_child_cmd_pos_rm_quoting_and_cd_comments() {
    for src in [
        "#!/bin/sh\nT=\"$1\"\nexport T\nsh -c '\n  $1 $2\n  rm -rf \"$1\"\n' _ eval 'set -- \"$T\"'\n",
        "#!/bin/sh\nsh -c '\n  $1 $2\n  rm -rf \"$1\"\n' _ eval 'set -- \"$USER_FILE\"'\n",
        "#!/bin/sh\nT=\"$1\"\nexport T\nsh -c '\n  $1 \"$2\"\n  rm -rf \"$1\"\n' _ eval 'cd \"$T\"'\n",
    ] {
        assert!(
            sec010_fires(src),
            "SEC010 must fire for child positional command-position:\n{src}"
        );
    }
    for src in [
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"\\--\"\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"\\/build\"\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"\\~build\"\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \\~build\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf '~build'\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"~build\"\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"/tmp/foo\n\" build\n",
        "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf /tmp/foo \\\n  build\n",
        "#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf $'build'\n",
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010" && d.severity == Severity::Error && d.span.start_line == 3
            }),
            "SEC010 Error must fire on line 3 for:\n{src}\ngot: {diags:?}"
        );
    }
    for (src, safe_line) in [
        (
            "#!/bin/sh\necho \"failed to cd into $1\"\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\necho \"done\" # cd finished\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd /other && echo ok\nrm -rf build\n",
            5,
        ),
    ] {
        let lines = sec010_lines(src);
        assert!(
            !lines.contains(&safe_line),
            "SEC010 must not falsely fire on line {safe_line} for:\n{src}\ngot: {lines:?}"
        );
    }
}

#[test]
fn test_child_allowlist_fd_redir_and_tilde_pwd() {
    for src in [
        "#!/bin/sh\nsh -c '\n  X=\"a b\" $1 $2\n  rm -rf \"$1\"\n' _ eval 'set -- \"$USER_FILE\"'\n",
        "#!/bin/sh\nUSER=\"$1\"\nsh -c '\n  X=\"a b\" $1 $2\n  rm -rf \"$1\"\n' _ eval 'set -- \"$USER\"'\n",
        "#!/bin/bash\nbash -c '\n  time -p $1 \"$2\"\n  rm -rf \"$1\"\n' _ eval 'set -- \"$USER_FILE\"'\n",
        "#!/bin/zsh\nzsh -c '\n  noglob $1 \"$2\"\n  rm -rf \"$1\"\n' _ eval 'set -- \"$USER_FILE\"'\n",
        "#!/bin/sh\nsh -c '\n  sh -c \" rm -rf $1\"\n' _ '\"$USER_FILE\"'\n",
    ] {
        assert!(
            sec010_fires(src),
            "SEC010 must fire for child-shell allowlist bypass attempt:\n{src}"
        );
    }
    for (src, want_line) in [
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf <&- build\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf 0<&- build\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf <>- build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd <&0 -\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ncd /safe\ncd > >(cat) -\nrm -rf build\n",
            5,
        ),
        ("#!/bin/bash\ncd >&# \"$1\" || exit 1\nrm -rf build\n", 3),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ncd /safe\ncd >&# -\nrm -rf build\n",
            5,
        ),
        ("#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf ~+/build\n", 3),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010"
                    && d.severity == Severity::Error
                    && d.span.start_line == want_line
            }),
            "SEC010 Error must fire on line {want_line} for:\n{src}\ngot: {diags:?}"
        );
    }
}

#[test]
fn test_cd_args_scoping_oldpwd_redir_tilde_and_posix_rm() {
    for (src, rm_line) in [
        ("#!/bin/sh\ncd /opt/app && echo \"$1\"\nrm -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd /opt/my-app && echo ok\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd -L /opt/my-app && echo ok\nrm -rf build\n",
            5,
        ),
        ("#!/bin/sh\necho \"failed to cd into $1\"\nrm -rf build\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf ~/build\n", 3),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags
                .iter()
                .all(|d| !(d.code == "SEC010" && d.span.start_line == rm_line)),
            "SEC010 must not fire on line {rm_line} for:\n{src}\ngot: {diags:?}"
        );
    }
    for (src, want_line) in [
        ("#!/bin/sh\nd=\"$1\"; cd \"$d\"\nrm -rf build\n", 3),
        ("#!/bin/sh\nsh -c ' cd \"$1\"\n  rm -rf build\n' _ \"$1\"\n", 3),
        ("#!/bin/sh\neval ' cd \"$1\"'\nrm -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\neval ' cd -'\nrm -rf build\n",
            5,
        ),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm>/dev/null -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\ncd>/dev/null -\nrm -rf build\n",
            5,
        ),
        ("#!/bin/sh\ncd>/dev/null \"$1\" || exit 1\nrm -rf build\n", 3),
        ("#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf ~+0/build\n", 3),
        ("#!/bin/bash\ncd \"$1\" || exit 1\nrm -rf ~-0/build\n", 3),
        ("#!/bin/zsh\ncd \"$1\" || exit 1\nrm -rf ~0/build\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf ~nobody/build\n", 3),
        (
            "#!/bin/sh\nHOME=\"$1\"\ncd \"$1\" || exit 1\nrm -rf ~/build\n",
            4,
        ),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf /tmp/ok -build\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nrm /tmp/ok --\n", 3),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010"
                    && d.severity == Severity::Error
                    && d.span.start_line == want_line
            }),
            "SEC010 Error must fire on line {want_line} for:\n{src}\ngot: {diags:?}"
        );
    }
}

#[test]
fn test_cd_complex_syntax_ansi_c_backticks_and_quoted_cmds() {
    for (src, rm_line) in [
        (
            "#!/bin/sh\ncd /opt/app && echo \"$(date)\" \"$1\"\nrm -rf build\n",
            3,
        ),
        ("#!/bin/sh\necho \"cd $1\"\nrm -rf build\n", 3),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags
                .iter()
                .all(|d| !(d.code == "SEC010" && d.span.start_line == rm_line)),
            "SEC010 must not fire on line {rm_line} for:\n{src}\ngot: {diags:?}"
        );
    }
    for (src, want_line) in [
        ("#!/bin/sh\ncd $(echo -L) \"$1\"\nrm -rf build\n", 3),
        (
            "#!/bin/bash\nshopt -s extglob\ncd /tmp/@(a)/$1\nrm -rf build\n",
            4,
        ),
        ("#!/bin/bash\ncd > >(cat) \"$1\"\nrm -rf build\n", 3),
        (
            "#!/bin/bash\necho $'\\''; eval ' cd \"$1\"'\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ncd /safe\necho $'\\''; eval ' cd -'\nrm -rf build\n",
            5,
        ),
        ("#!/bin/bash\ncd >$'\\';' \"$1\"\nrm -rf build\n", 3),
        ("#!/bin/bash\ncd $'\\''\"';\"$1\nrm -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf >/tmp/`true;true` build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nrm -rf \"/tmp/`true;true`\" build\n",
            3,
        ),
        ("#!/bin/sh\neval 'cd \"$1\"'\nrm -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\neval 'cd -'\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\nsh -c 'cd \"$1\"\n  rm -rf build\n' _ \"$1\"\n",
            3,
        ),
        ("#!/bin/sh\ncd \"$1\" || exit 1\nout=`rm -rf build`\n", 3),
        ("#!/bin/sh\ncd \"$1\" || exit 1\neval 'rm -rf build'\n", 3),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010"
                    && d.severity == Severity::Error
                    && d.span.start_line == want_line
            }),
            "SEC010 Error must fire on line {want_line} for:\n{src}\ngot: {diags:?}"
        );
    }
}

#[test]
fn test_param_exp_procsub_safe_cd_and_inline_comment_child_skip() {
    for (src, target_line) in [
        ("#!/bin/sh\necho >&2 \"failed to cd into $1\"\nrm -rf build\n", 3),
        (
            "#!/bin/sh\necho \"$(date): failed to cd into $1\"\nrm -rf build\n",
            3,
        ),
        ("#!/bin/sh\nmsg=\"failed to cd into $1\"\nrm -rf build\n", 3),
        ("#!/bin/sh\ndie \"failed to cd into $1\"\nrm -rf build\n", 3),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /opt/app # back to root\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd \"/opt/app\"\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd '/opt/app'\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\necho \"running rm -rf /tmp/safe\"\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\nout=`rm -rf /tmp/safe`\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\neval 'rm -rf /tmp/safe'\n",
            3,
        ),
        (
            "#!/bin/sh\n# sh -c 'note\nt=$(mktemp -d)\nsh -c '\n  cd \"$1\" && ls\n' _ \"$t\"\n",
            5,
        ),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags
                .iter()
                .all(|d| !(d.code == "SEC010" && d.span.start_line == target_line)),
            "SEC010 must not fire on line {target_line} for:\n{src}\ngot: {diags:?}"
        );
    }
    for (src, want_line) in [
        ("#!/bin/sh\nx=-L\ncd ${x:-;} \"$1\"\nrm -rf build\n", 4),
        ("#!/bin/sh\nx=\"\"\ncd \"${x:+\";\"}$1\"\nrm -rf build\n", 4),
        (
            "#!/bin/sh\nx=a\ncd \"$1\" || exit 1\nrm -rf /tmp/${x:-;} build\n",
            4,
        ),
        (
            "#!/bin/sh\nx=\"\"\ncd \"$1\" || exit 1\nrm -rf > \"/tmp/log${x:+\";\"}\" build\n",
            4,
        ),
        (
            "#!/bin/bash\ncd \"$1\" || exit 1\ncd /safe\nsource <(printf 'cd -\\n')\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/bash\nsource <(echo \"cd \\\"$1\\\"\")\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\necho \"${x:-\"'\"}\" ; eval 'cd \"$1\"'\nrm -rf build\n",
            3,
        ),
        (
            "#!/bin/sh\ncd \"$1\" || exit 1\ncd /safe\necho \"${x:-\"'\"}\" ; eval 'cd -'\nrm -rf build\n",
            5,
        ),
        (
            "#!/bin/sh\nd=/safe\nprintf -v d '%s' \"$1\"; cd \"$d\"\nrm -rf build\n",
            4,
        ),
        (
            "#!/bin/bash\nd=/safe\nread -r d <<< \"$1\"; cd \"$d\"\nrm -rf build\n",
            4,
        ),
        ("#!/bin/sh\nd=/safe\nread -r d; cd \"$d\"\nrm -rf build\n", 4),
    ] {
        let diags = check(src).diagnostics;
        assert!(
            diags.iter().any(|d| {
                d.code == "SEC010"
                    && d.severity == Severity::Error
                    && d.span.start_line == want_line
            }),
            "SEC010 Error must fire on line {want_line} for:\n{src}\ngot: {diags:?}"
        );
    }
}
