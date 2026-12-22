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
