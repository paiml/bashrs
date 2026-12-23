// bashrs#1291: on one line, the first word after `;`, a reserved word or `exec` is a command name.
// Silence and columns were measured with shellcheck 0.8.0 (`-s bash -f gcc`).

use super::check;

fn sc2086_at(src: &str) -> Vec<(usize, usize)> {
    check(src)
        .diagnostics
        .iter()
        .filter(|d| d.code == "SC2086")
        .map(|d| (d.span.start_line, d.span.start_col))
        .collect()
}

#[test]
fn command_name_after_semicolon_reserved_word_or_exec_is_silent() {
    // shellcheck 0.8.0: no SC2086 on any of these (`then1` has only SC2154, no assignment).
    for src in [
        "b=$1\n$b; echo hi\n",
        "if true; then $b x; fi\n",
        "b=$1\nexec $b\n",
        "b=$1\nif true; then x=1 $b\nfi\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
}

#[test]
fn argument_positions_next_to_those_still_fire() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\necho $b\n"), vec![(2, 6)]);
    assert_eq!(sc2086_at("b=$1 c=$2\n$b $c\n"), vec![(2, 4)]);
    assert_eq!(sc2086_at("b=$1\nexec cmd $b\n"), vec![(2, 10)]);
    assert_eq!(
        sc2086_at("b=$1\nif true; then echo $b; fi\n"),
        vec![(2, 20)]
    );
    assert_eq!(sc2086_at("b=$1\nrm $b; echo hi\n"), vec![(2, 4)]);
    assert_eq!(
        sc2086_at("b=$1\nif true; then x=1 echo $b; fi\n"),
        vec![(2, 24)]
    );
}

#[test]
fn reserved_word_or_exec_as_a_plain_argument_still_fires() {
    // `then` and `exec` here are arguments of `echo`, so `$b` is one too.
    assert_eq!(sc2086_at("b=$1\necho then $b\n"), vec![(2, 11)]);
    assert_eq!(sc2086_at("b=$1\necho exec $b\n"), vec![(2, 11)]);
}

#[test]
fn semicolon_inside_quotes_does_not_end_a_command() {
    // The `;` is inside the quoted argument, so `$b` is an argument of `echo`.
    assert_eq!(sc2086_at("b=$1\necho \";\" $b\n"), vec![(2, 10)]);
}

#[test]
fn quoted_or_escaped_command_name_keeps_its_arguments_reported() {
    // The quoted word is the command name, so `$b` is its argument.
    assert_eq!(sc2086_at("b=$1\n\"foo\" $b\n"), vec![(2, 7)]);
    assert_eq!(sc2086_at("b=$1\nexec \"foo\" $b\n"), vec![(2, 12)]);
    assert_eq!(
        sc2086_at("b=$1\nif true; then \"foo\" $b; fi\n"),
        vec![(2, 21)]
    );
    assert_eq!(sc2086_at("b=$1\n\\$ $b\n"), vec![(2, 4)]);
}

#[test]
fn redirection_target_before_a_semicolon_still_fires() {
    assert_eq!(sc2086_at("b=$1\necho x >&$b; echo y\n"), vec![(2, 10)]);
    assert_eq!(sc2086_at("b=$1\necho x >|$b; echo y\n"), vec![(2, 10)]);
}

#[test]
fn starter_word_that_is_itself_a_command_name_or_argument_keeps_its_arguments_reported() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\necho ok; x=1 then $b\n"), vec![(2, 19)]);
    assert_eq!(sc2086_at("b=$1\necho ok; x=1 if $b\n"), vec![(2, 17)]);
    assert_eq!(sc2086_at("b=$1\necho a | then $b\n"), vec![(2, 15)]);
    assert_eq!(sc2086_at("b=$1\nexec x=1 $b\n"), vec![(2, 10)]);
    assert_eq!(sc2086_at("b=$1\nexec then $b\n"), vec![(2, 11)]);
    assert_eq!(sc2086_at("b=$1\nexec exec $b\n"), vec![(2, 11)]);
}

#[test]
fn starters_in_command_position_are_followed_by_a_command_name() {
    // shellcheck 0.8.0: no SC2086 on any of these.
    for src in [
        "b=$1\necho ok; x=1 exec $b\n",
        "b=$1\nif x=1 $b; then :; fi\n",
        "b=$1\necho a | if $b; then :; fi\n",
        "b=$1\nif true; then if $b; then :; fi; fi\n",
        "b=$1\nif true; then exec $b; fi\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
}

#[test]
fn argument_on_a_continuation_line_still_fires() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\ndocker x \\\n  exec $b sh\n"), vec![(3, 8)]);
    assert_eq!(sc2086_at("b=$1\necho one \\\n  then $b\n"), vec![(3, 8)]);
    assert_eq!(sc2086_at("b=$1\necho one \\\n  >f $b\n"), vec![(3, 6)]);
    assert_eq!(sc2086_at("b=$1\necho one \\\n  $b; echo\n"), vec![(3, 3)]);
    // After an assignment `while` and `then` are plain command names, not reserved words.
    assert_eq!(sc2086_at("b=$1\nx=1 \\\n  while $b x\n"), vec![(3, 9)]);
    assert_eq!(sc2086_at("b=$1\nx=1 \\\n  then $b; echo\n"), vec![(3, 8)]);
    assert_eq!(
        sc2086_at("b=$1\nx=$(echo one \\\n  $b; echo two)\n"),
        vec![(3, 3)]
    );
}

#[test]
fn command_name_on_a_continuation_line_is_silent() {
    // shellcheck 0.8.0: no SC2086 on any of these.
    for src in [
        "b=$1\necho a; \\\n  $b; echo\n",
        "b=$1\necho one \\\n  a; exec $b\n",
        "b=$1\nif true; then \\\n  exec $b x; fi\n",
        "b=$1\ntrue && \\\n  if $b; then :; fi\n",
        "b=$1\necho a | \\\n  while $b; do :; done\n",
        "b=$1\nx=1 \\\n  exec $b x\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
}

#[test]
fn escaped_operator_does_not_end_the_command() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns, and nothing after an escaped backslash.
    assert_eq!(
        sc2086_at("b=$1\nfind . -exec rm {} \\; $b; echo\n"),
        vec![(2, 23)]
    );
    assert_eq!(sc2086_at("b=$1\necho \\| $b;\n"), vec![(2, 9)]);
    assert_eq!(sc2086_at("b=$1\necho \\( $b;\n"), vec![(2, 9)]);
    assert_eq!(sc2086_at("b=$1\necho \\; $b x\n"), vec![(2, 9)]);
    assert_eq!(
        sc2086_at("b=$1\nx=$(true && \\\n  echo a \\; $b; echo)\n"),
        vec![(3, 13)]
    );
    // The backslash-newline joins the lines, and the `;` before it is still a plain character.
    assert_eq!(
        sc2086_at("b=$1\necho one \\; \\\n  exec $b x\n"),
        vec![(3, 8)]
    );
    assert_eq!(sc2086_at("b=$1\necho \\\\; $b; echo\n"), vec![]);
}

#[test]
fn quoted_name_ansi_c_string_and_pipe_with_stderr_still_fire() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\ntrue; \"a\"=1 $b\n"), vec![(2, 13)]);
    assert_eq!(sc2086_at("b=$1\necho $'a\\'' '; >' $b\n"), vec![(2, 19)]);
    assert_eq!(sc2086_at("b=$1\necho a |& then $b\n"), vec![(2, 16)]);
    // A command name after `|&` is silent there.
    assert_eq!(sc2086_at("b=$1\necho a |& $b x\n"), vec![]);
}

#[test]
fn redirection_target_on_a_continuation_line_still_fires() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\necho a >| \\\n  $b; echo\n"), vec![(3, 3)]);
    assert_eq!(sc2086_at("b=$1\necho a >& \\\n  $b; echo\n"), vec![(3, 3)]);
}

#[test]
fn command_name_after_an_escaped_operator_in_an_assignment_is_silent() {
    // shellcheck 0.8.0: no SC2086 on any of these.
    for src in [
        "b=$1\ntrue; IFS=\\; $b a\n",
        "b=$1\ntrue && X=a\\& $b a\n",
        "b=$1\ntrue; IFS=\\| $b a\n",
        "b=$1\ntrue; X=\\( $b a\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
}

#[test]
fn argument_after_a_non_ascii_word_still_fires() {
    // Columns count bytes here.
    assert_eq!(sc2086_at("b=$1\necho \u{e9} $b\n"), vec![(2, 9)]);
    assert_eq!(sc2086_at("b=$1\necho \u{2713} $b; echo\n"), vec![(2, 10)]);
}

#[test]
fn command_name_after_a_brace_bang_or_subshell_is_silent() {
    // shellcheck 0.8.0: no SC2086 on any of these.
    for src in [
        "b=$1\n{ IFS=\\; $b a; }\n",
        "b=$1\n! IFS=\\; $b a\n",
        "b=$1\n( X=a\\& $b a )\n",
        "b=$1\nif ! $b a; then :; fi\n",
        "b=$1\n{ \\\n  $b; }\n",
        "b=$1\n( \\\n  $b; )\n",
        "b=$1\ntrue && ! \\\n  $b; echo\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
}

#[test]
fn argument_after_a_brace_or_bang_and_lone_redirection_target_still_fire() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\necho { $b a\n"), vec![(2, 8)]);
    assert_eq!(sc2086_at("b=$1\nfind . ! $b a\n"), vec![(2, 10)]);
    assert_eq!(sc2086_at("b=$1\nfind . \\( ! $b a\n"), vec![(2, 13)]);
    assert_eq!(sc2086_at("b=$1\nexec ! $b a\n"), vec![(2, 8)]);
    assert_eq!(sc2086_at("b=$1\n>& $b\n"), vec![(2, 4)]);
    assert_eq!(sc2086_at("b=$1\necho a; >& $b\n"), vec![(2, 12)]);
}

#[test]
fn variable_in_an_extended_glob_or_an_expansion_still_fires() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    assert_eq!(sc2086_at("b=$1\necho @($b|x)\n"), vec![(2, 8)]);
    assert_eq!(sc2086_at("b=$1\necho @(a|$b|c)\n"), vec![(2, 10)]);
    assert_eq!(sc2086_at("b=$1\necho !($b|x)\n"), vec![(2, 8)]);
    assert_eq!(sc2086_at("b=$1\necho +(a|$b|c)\n"), vec![(2, 10)]);
    assert_eq!(sc2086_at("b=$1\nls *.@($b|txt)\n"), vec![(2, 8)]);
    assert_eq!(sc2086_at("b=$1\necho @(a|@(b)|$b|c)\n"), vec![(2, 15)]);
    assert_eq!(
        sc2086_at("b=$1\necho @(${b}|$b|c)\n"),
        vec![(2, 8), (2, 13)]
    );
    assert_eq!(sc2086_at("b=$1\necho @(a}|$b|c)\n"), vec![(2, 11)]);
    assert_eq!(sc2086_at("b=$1\necho @(${x:-)}|$b|c)\n"), vec![(2, 16)]);
    assert_eq!(
        sc2086_at("b=$1\necho \"\nx\"; ls @(a|$b|c)\n"),
        vec![(3, 12)]
    );
    // Here shellcheck reports the whole `${x:-..}`, at column 6.
    assert_eq!(sc2086_at("b=$1\necho ${x:-a;$b;c}\n"), vec![(2, 13)]);
    assert_eq!(sc2086_at("b=$1\necho ${x//|$b|/,}\n"), vec![(2, 12)]);
    // A command name in a subshell or a pipe is silent there.
    assert_eq!(sc2086_at("b=$1\necho ${x}; $b; echo\n"), vec![(2, 6)]);
    assert_eq!(sc2086_at("b=$1\n{ true; $b; }\n"), vec![]);
    assert_eq!(sc2086_at("b=$1\n( true; $b|cat )\n"), vec![]);
}

#[test]
fn variable_at_the_end_of_a_redirection_target_still_fires() {
    // shellcheck 0.8.0 reports SC2086 at each of these columns.
    for (src, at) in [
        ("b=$1\n>/tmp/$b\n", (2, 7)),
        ("b=$1\n> /tmp/$b\n", (2, 8)),
        ("b=$1\n2>/tmp/err.$b\n", (2, 12)),
        ("b=$1\n&>/tmp/$b\n", (2, 8)),
        ("b=$1\n>|/tmp/$b\n", (2, 8)),
        ("b=$1\n>| /tmp/$b\n", (2, 9)),
        ("b=$1\n</tmp/$b\n", (2, 7)),
        ("b=$1\necho hi; >out.$b\n", (2, 15)),
        ("b=$1\necho hi;>out.$b\n", (2, 14)),
        ("b=$1\necho hi;> out.$b\n", (2, 15)),
        ("b=$1\nif true; then >/tmp/$b; fi\n", (2, 21)),
        ("b=$1\n{ >/tmp/$b; }\n", (2, 9)),
        ("b=$1\n> /tmp/\\\na/$b\n", (3, 3)),
    ] {
        assert_eq!(sc2086_at(src), vec![at], "{src:?}");
    }
    // The word after a whole target is a command name.
    assert_eq!(sc2086_at("b=$1\n>/tmp/x $b; echo\n"), vec![]);
}

#[test]
fn command_name_after_an_escaped_operator_is_silent_where_it_was() {
    // shellcheck 0.8.0: no SC2086 on any of these.
    for src in [
        "b=$1\nx=$(true && \\\n  IFS=\\; $b a)\n",
        "b=$1\nx=$(IFS=\\\n\\; $b x)\n",
        "b=$1\ncase $2 in\n  x) IFS=\\; $b a ;;\nesac\n",
        "b=$1\ncase $2 in\n  x) \\\n    IFS=\\; $b a ;;\nesac\n",
        "b=$1\ntime IFS=\\; $b a\n",
        "b=$1\ntrue && X=$(pwd)\\; $b a\n",
        "b=$1\ntrue && X=$(pwd -P)\\; $b a\n",
        "b=$1\ntrue; X=$[1 + 2]\\; $b\n",
        "b=$1\ntrue && X=`pwd -P`\\; $b a\n",
        "b=$1\necho \\>| $b\n",
        "b=$1\necho \\>& $b\n",
        "b=$1\necho \\<& $b\n",
    ] {
        assert_eq!(sc2086_at(src), vec![], "{src:?}");
    }
    // `${HOME}` itself is reported, as it was; `$b` is not.
    let src = "b=$1\ntrue && X=${HOME}\\; $b a\n";
    assert_eq!(sc2086_at(src), vec![(2, 11)]);
}
