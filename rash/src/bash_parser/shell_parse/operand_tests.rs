//! Where a `${...}` ends, and what a quote or a backquote means inside it.
#![allow(clippy::unwrap_used)]

use super::super::parse_for_purify;

/// The parsed script as text, and what the parser notes as different in sh.
fn read(script: &str, sh: bool) -> (String, Vec<&'static str>) {
    let (program, bash_only) = parse_for_purify(script, sh).unwrap();
    let notes = bash_only.iter().map(|note| note.what).collect();
    (format!("{program:?}"), notes)
}

#[test]
fn test_1357_operand_ends_at_its_own_brace() {
    for (script, operand) in [
        // bash ends this one at the second `}`, so it is noted, see below
        (r#"echo "${u:-'}'}""#, "${u:-'}"),
        ("echo ${u:-'}'}c", "${u:-'}'}"),
        (r#"echo "${t%'}'}""#, "${t%'}'}"),
        (r#"echo "${u:-\}}c""#, r"${u:-\}}"),
        (r#"echo "${u:-"}"}c""#, r#"${u:-"}"}"#),
        (r#"echo "${u:-$(echo '}')}c""#, "${u:-$(echo '}')}"),
        (r#"echo "${u:-`echo '}'`}c""#, "${u:-`echo '}'`}"),
        (r#"echo "${u:-${v:-a}}c""#, "${u:-${v:-a}}"),
        ("cat <<X\n${u:-it's}\nX\n", "${u:-it's}"),
    ] {
        let (program, _) = read(script, false);
        assert!(
            program.contains(&format!("raw: {operand:?}")),
            "{script}\n{program}"
        );
    }
    // In a script for sh there is nothing to note
    let (program, notes) = read(r#"echo "${u:-'}'}" "${u:-it's}""#, true);
    assert!(program.contains(r#"raw: "${u:-'}""#), "{program}");
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn test_1357_operand_that_sh_reads_differently_is_noted() {
    for (script, what) in [
        (r#"echo "${u:-'}'}""#, "a `'` in a quoted `${...}`"),
        (r#"echo "${u:-${v:-'}'}}""#, "a `'` in a quoted `${...}`"),
        // Text in sh, and an error in bash
        (r#"echo "${u:-it's}""#, "a `'` in a quoted `${...}`"),
        (r#"echo "${u:-"$x"b}""#, "a name next to a quote"),
        ("echo ${u:-<(a)}", "a process substitution"),
        ("cat <<X\n${t%$'a'}\nX\n", "pattern in a here-document"),
        (
            r#"echo "${u:-"`echo 'a\nb'`"}""#,
            "a backslash in backquotes",
        ),
    ] {
        let (_, notes) = read(script, false);
        assert!(
            !notes.is_empty() && notes.iter().all(|note| note.contains(what)),
            "{script} {notes:?}"
        );
    }
    for script in [
        r#"echo "${u:-'a'}" ${u:-'}'} "${t%'}'}""#,
        r#"echo "${u:-"$x" b}" "${u:-"$x"-}" "${u:-"${x}"b}" "${t%"$x"b}""#,
        r#"echo "${u:-<(a)}" "${u:-a<b}""#,
        "cat <<X\n${u:-$'a'} ${t%'a'}\nX\n",
        r#"echo "${u:-"`echo \"a\" \\$x \`b\``"}" "`echo 'a\nb'`" "${u:-`echo 'a\nb'`}""#,
    ] {
        let (_, notes) = read(script, false);
        assert!(notes.is_empty(), "{script} {notes:?}");
    }
}

/// `\"` is a quote in backquotes between double quotes, also in `$((...))`.
#[test]
fn test_1357_quotes_in_backquotes_by_place() {
    for (script, command) in [
        (r#"echo "`a \"b\"`""#, r#"a "b""#),
        (r#"echo $(( "`a \"b\"`" + 1 ))"#, r#"a "b""#),
        (r#"echo `a \"b\"`"#, r#"a \"b\""#),
        (r#"echo $(( `a \"b\"` + 1 ))"#, r#"a \"b\""#),
        (r#"echo "${u:-`a \"b\"`}""#, r#"a \"b\""#),
    ] {
        let (program, _) = read(script, false);
        assert!(
            program.contains(&format!("command: {command:?}")),
            "{script}\n{program}"
        );
    }
    let (program, _) = read(r#"echo "${u:-`a \"b\"`}""#, true);
    assert!(
        program.contains(&format!("command: {:?}", r#"a "b""#)),
        "{program}"
    );
}
