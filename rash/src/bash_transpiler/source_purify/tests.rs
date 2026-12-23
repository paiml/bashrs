use super::{purify_fragment, purify_source};
use crate::bash_parser::shell_ast::*;
use crate::bash_parser::shell_parse::parse_for_purify;

fn fragment(source: &str) -> String {
    purify_fragment(source).map_or_else(|e| format!("ERR {e}"), |p| p.code)
}

#[test]
fn test_1357_parser_word_spans_cover_their_text() {
    let source = "é=1\nfoo a\"b $x\"'c' $(bar \"$y\" >out) <<EOF && baz $z\nv $w\nEOF\nfor i in q r; do s \"t\"; done\n";
    let chars: Vec<char> = source.chars().collect();
    let (program, _) = parse_for_purify(source).unwrap();
    let mut seen = 0;
    let mut check = |w: &Word| {
        let text: String = chars[w.span.start..w.span.end].iter().collect();
        assert_eq!(text, w.text);
        seen += 1;
    };
    for node in &program {
        match &node.kind {
            Kind::AndOr { left, right, .. } => {
                for side in [left, right] {
                    if let Kind::Simple(simple) = &side.kind {
                        simple.argv.iter().for_each(&mut check);
                    }
                }
            }
            Kind::For { items, .. } => items.iter().flatten().for_each(&mut check),
            _ => {}
        }
    }
    assert_eq!(seen, 7);
}

#[test]
fn test_1357_purify_leaves_portable_code_alone() {
    let source = "# note\nf() {\n  printf '%s\\n' \"$1\"   # why\n}\nif [ -f x ]; then\n\tf 'a b' >out 2>&1 &\nfi\n";
    assert_eq!(fragment(source), source);
    assert_eq!(
        purify_source(source).unwrap().code,
        format!("#!/bin/sh\n{source}")
    );
}

#[test]
fn a_type_guard_follows_each_assignment_of_its_variable() {
    let source = "# note\nport=1\n\necho \"$port\"\nport=2; echo done\nport=3 env\nother=4\n";
    let guards = [("port".to_string(), ": \"$port\"\n".to_string())].into();
    let code = super::purify_with_guards(source, &guards).unwrap().code;
    assert_eq!(
        code,
        "#!/bin/sh\n# note\nport=1\n: \"$port\"\n\necho \"$port\"\nport=2\n: \"$port\"; echo done\nport=3 env\nother=4\n"
    );
}

#[test]
fn test_1357_quoting_all_arguments_warns() {
    for (source, code) in [("f $@\n", "f \"$@\"\n"), ("f ${*}\n", "f \"$@\"\n")] {
        let purified = purify_fragment(source).unwrap();
        assert_eq!(purified.code, code);
        let [warning] = purified.warnings.as_slice() else {
            panic!("{:?}", purified.warnings);
        };
        assert_eq!(warning.line, 1);
        assert!(warning.message.contains("each argument stays one word"));
    }
    assert!(purify_fragment("f \"$@\"\n").unwrap().warnings.is_empty());
}

/// bash prints a backslash in a value as it is; the `echo` of dash does not
#[test]
fn test_1357_echo_of_a_value_that_may_hold_a_backslash() {
    for (source, code) in [
        ("echo \"$1\"\n", "printf '%s\\n' \"$1\"\n"),
        ("echo a \"$(b)\"\n", "printf '%s %s\\n' a \"$(b)\"\n"),
        ("echo -n \"$1\"\n", "printf '%s' \"$1\"\n"),
        ("echo \"$1\" ~\n", "printf '%s %s\\n' \"$1\" ~\n"),
        ("echo \"$@\"\n", "printf '%s\\n' \"$*\"\n"),
        // Without arguments there is no blank either
        ("echo \"$@\" a\n", "printf '%s%s\\n' \"$*${1+ }\" a\n"),
        ("echo a $*\n", "printf '%s%s\\n' a \"${1+ }$*\"\n"),
        ("echo a \"$*\"\n", "printf '%s %s\\n' a \"$*\"\n"),
        (
            "echo -n \"$@\" \"$@\" a \"x$@\" \"$@\"\n",
            "printf '%s%s%s %s%s' \"$*${1+ }\" \"$*${1+ }\" a \"x$*\" \"${1+ }$*\"\n",
        ),
        (
            "echo -n \"$@\" \"$@\"\n",
            "printf '%s%s' \"$*\" \"${1+ }$*\"\n",
        ),
        (
            "x='a\\b'\necho \"$x\"\n",
            "x='a\\b'\nprintf '%s\\n' \"$x\"\n",
        ),
        (
            "read -r x\necho \"$x\"\n",
            "read -r x\nprintf '%s\\n' \"$x\"\n",
        ),
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, code);
    }
    // Nothing to gain where the script shows the text
    for source in [
        "echo\n",
        "echo 'a b' $((1 + 2)) \"$# $? ${#x} $0\" *.txt\n",
        "x=one\necho \"$x\" \"${x}\"\n",
        "for i in a b; do echo \"$i\"; done\n",
        "x=a\nx=\"$x\"b\ny=$((x)) z=\"$x-$HOME\"\necho \"$x$y$z\"\n",
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, source);
    }
    let copied = purify_fragment("y=\"$1\"\nx=\"$y\"\necho \"$x\"\n").unwrap();
    assert!(copied.code.contains("printf"), "{}", copied.code);
    // Another file can give `x` any value
    let sourced = purify_fragment("x=one\n. ./lib\necho \"$x\"\n").unwrap();
    assert!(sourced.code.contains("printf"), "{}", sourced.code);
}

#[test]
fn test_1357_echo_that_cannot_become_printf() {
    for source in ["echo \"$1\" *.txt\n", "IFS=,\necho \"$@\"\n"] {
        let purified = purify_fragment(source).unwrap();
        assert_eq!(purified.code, source);
        assert_eq!(purified.warnings.len(), 1, "{:?}", purified.warnings);
        assert!(purified.warnings[0].message.contains("reads a backslash"));
    }
    let error = purify_fragment("echo -n *.txt\n").unwrap_err().to_string();
    assert!(
        error.contains("line 1: `*.txt` in an `echo` with"),
        "{error}"
    );
}

/// bash joins these with a space whatever `IFS` is; sh cannot
#[test]
fn test_1357_all_arguments_as_one_text_are_refused_where_sh_differs() {
    for (source, what) in [
        ("IFS=,\nx=\"$@\"\n", "`$@` as one text"),
        ("IFS=,\nx=$@\n", "`$@` as one text"),
        ("IFS=,\n[[ -n \"${@:-a}\" ]]\n", "`${@:-a}` as one text"),
        ("IFS=,; cat <<EOF\n$*\nEOF\n", "`$*` as one text"),
        ("IFS=,\ncat <<< \"$@\"\n", "`$@` as one text"),
        ("a\ncase a in \"$@\") b ;; esac\n", "the pattern `\"$@\"`"),
    ] {
        let error = purify_fragment(source).unwrap_err().to_string();
        assert!(error.contains("line 2: "), "{source}: {error}");
        assert!(error.contains(what), "{source}: {error}");
    }
    let kept = "IFS=,\nx=\"$*\"\nb \"$@\"\n";
    assert_eq!(purify_fragment(kept).unwrap().code, kept);
}

/// An error in a special builtin ends an sh script, but not a bash script
#[test]
fn test_1357_an_error_in_a_builtin_does_not_end_the_script() {
    for (source, code) in [
        ("shift\n", "command shift\n"),
        ("shift 2 || b\n", "command shift 2 || b\n"),
        ("source ./lib\n", "command . ./lib\n"),
        (". lib\n", "command . ./lib\n"),
        (": >\"$1\"\n", "true >\"$1\"\n"),
        ("exec 3<in\n", "command exec 3<in\n"),
        ("exec >&3\n", "command exec >&3\n"),
        ("export X=1 >f\n", "command export X=1 >f\n"),
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, code);
        assert_eq!(purify_fragment(code).unwrap().code, code);
        // A script for sh already has the behaviour of sh
        let script = format!("#!/bin/sh\n{source}");
        let purified = purify_source(&script).unwrap().code;
        assert!(!purified.contains("command "), "{purified}");
    }
    for source in [
        ":\n",
        ": \"${x:=1}\"\n",
        "exec 3>&1 >/dev/null 2>&1 3>&-\n",
        "exec a\n",
        "eval a <<E\nb\nE\n",
        "exit 1 >f\n",
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, source);
    }
}

/// bash turns `set -e` off inside `$(...)`
#[test]
fn test_1357_errexit_in_a_command_substitution() {
    for (script, code) in [
        ("set -e\nx=$(a; b)\n", "set -e\nx=\"$(set +e; a; b)\"\n"),
        ("set -eu\nx=`a; b`\n", "set -eu\nx=\"$(set +e; a; b)\"\n"),
        (
            "set -o errexit\nf() { a; }\nx=\"$(f)\"\n",
            "set -o errexit\nf() { a; }\nx=\"$(set +e; f)\"\n",
        ),
        (
            "set -e\nx=$( (a) | b)\n",
            "set -e\nx=\"$(set +e; (a) | b)\"\n",
        ),
    ] {
        assert_eq!(purify_fragment(script).unwrap().code, code);
        assert_eq!(purify_fragment(code).unwrap().code, code);
    }
    let flag = purify_source("#!/bin/bash -e\nx=\"$(a; b)\"\n")
        .unwrap()
        .code;
    assert_eq!(flag, "#!/bin/sh -e\nx=\"$(set +e; a; b)\"\n");
    for script in [
        "x=\"$(a; b)\"\n",
        "set -e\nx=\"$(a && b | c || d)\"\n",
        "set -e\nx=\"$(a 2>&1)\"\n",
        "set -e\nx=\"$(\"$a\")\"\n",
    ] {
        assert_eq!(purify_fragment(script).unwrap().code, script);
    }
    let sh = "#!/bin/sh\nset -e\nx=\"$(a; b)\"\n";
    assert_eq!(purify_source(sh).unwrap().code, sh);
}

#[test]
fn test_1357_local_without_a_value() {
    for (body, code) in [
        ("local x", "local x="),
        ("local x=1; local x", "local x=1; local x"),
        (
            "local x y=1; a \"${x-u}\"",
            "{ local x= y=1; unset x; }; a \"${x-u}\"",
        ),
        (
            "declare x; [ -v x ]",
            "{ local x=; unset x; }; [ -n \"${x+x}\" ]",
        ),
    ] {
        let purified = purify_fragment(&format!("f() {{ {body}; }}\n")).unwrap();
        assert_eq!(purified.code, format!("f() {{ {code}; }}\n"));
        assert_eq!(purified.warnings, []);
    }
    let in_loop = purify_fragment("f() { for i; do local x; done; }\n").unwrap();
    assert!(in_loop.warnings[0].message.contains("`local x` in a loop"));
    let error = purify_fragment("a\nlocal x=1\n").unwrap_err().to_string();
    assert!(
        error.contains("line 2: `local` outside a function"),
        "{error}"
    );
}

#[test]
fn test_1357_escapes_in_the_arguments_of_printf() {
    for (source, code) in [
        (r"printf '%b' 'a\x41'", r"printf '%b' 'a\0101'"),
        (
            r"printf '%s%%%*b' '\x41' 5 '\x41' '\x41'",
            r"printf '%s%%%*b' '\x41' 5 '\0101' '\x41'",
        ),
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, code);
    }
    let error = purify_fragment("x='\\x41'\nprintf '%b' \"$x\"\n").unwrap_err();
    assert!(error.to_string().contains("line 2: `echo -e` or `%b` with"));
    // Only the last 8 bits of a status count
    let code = purify_fragment("f() { return 257; }\nexit -1\n")
        .unwrap()
        .code;
    assert_eq!(code, "f() { return 1; }\nexit 255\n");
}

#[test]
fn test_1357_let_is_arithmetic_whatever_its_quotes() {
    for (source, code) in [
        ("let 'n > 1'\n", "[ \"$((n > 1))\" -ne 0 ]\n"),
        ("let \"n > 1\"\n", "[ \"$((n > 1))\" -ne 0 ]\n"),
        ("let x++\n", "[ \"$((((x+=1)-1)))\" -ne 0 ]\n"),
        ("let x=$y+1\n", "[ \"$((x=$y+1))\" -ne 0 ]\n"),
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, code);
    }
    for source in ["let '$x + 1'\n", "let x\\>1\n", "let a b\n"] {
        let error = purify_fragment(source).unwrap_err().to_string();
        assert!(error.contains("line 1: `let` with"), "{error}");
    }
}

#[test]
fn test_1357_pipefail_goes_only_where_no_pipeline_needs_it() {
    for source in [
        "set -o pipefail\na\n",
        "{ set -o pipefail; a; } | cat\n",
        "{\nx=$(set -o pipefail; a)\n} | cat\n",
        "set +o pipefail\na | b\n",
    ] {
        let code = purify_fragment(source).unwrap().code;
        assert!(!code.contains("pipefail"), "{code}");
    }
    for (source, line, pipeline) in [
        ("set -o pipefail\n\na | b\n", 1, 3),
        ("{ set -o pipefail; a | b; } | cat\n", 1, 1),
        ("f() {\nset -o pipefail\n}\nf | cat\n", 2, 4),
        ("set -o pipefail\nx=`a | b`\n", 1, 2),
        ("set -o pipefail\neval 'a | b'\n", 2, 2),
        ("a\neval 'set -o pipefail\na | b'\n", 2, 3),
    ] {
        let error = purify_fragment(source).unwrap_err().to_string();
        let expected = format!(
            "line {line}: `set -o pipefail`, which the pipeline on line {pipeline} relies on"
        );
        assert!(error.contains(&expected), "{source}{error}");
    }
}

/// Purified again, `echo` must not turn into `printf`.
#[test]
fn test_1357_echo_is_decided_the_same_way_twice() {
    for (script, code) in [
        ("x=a; x+=b; echo $x\n", "x=a; x=\"${x-}\"b; echo \"$x\"\n"),
        ("x=a; echo ${x:-b}\n", "x=a; echo \"${x:-b}\"\n"),
        ("x=a; echo {1,2}\"$x\"\n", "x=a; echo 1\"$x\" 2\"$x\"\n"),
        ("x=a; echo ${x%b}\n", "x=a; echo \"${x%b}\"\n"),
    ] {
        assert_eq!(purify_fragment(script).unwrap().code, code);
        assert_eq!(purify_fragment(code).unwrap().code, code);
    }
    let held = purify_source("#!/bin/bash\necho ${u:-d}{1,2}\n").unwrap();
    assert!(held.code.ends_with("\necho \"${u:-d}\"1 \"${u:-d}\"2\n"));
    assert!(held
        .warnings
        .iter()
        .any(|w| w.message.contains("`echo` in sh")));
    let default = purify_fragment("x=a; echo \"${x:-\\\\t}\"\n").unwrap();
    assert!(default.code.contains("printf"));
    let sh = "#!/bin/sh\necho \"$1\"\n";
    assert_eq!(purify_source(sh).unwrap().code, sh);
}

/// A script that has `\x41` somewhere can still print plain values.
#[test]
fn test_1357_escapes_beside_a_value() {
    for (script, code) in [
        (
            r#"x=a; echo -e "\e[1m$x""#,
            r#"x=a; printf '%b\n' "\\0033[1m$x""#,
        ),
        (
            r#"x=a; echo -e "\x41$x""#,
            r#"x=a; printf '%b\n' "\\0101$x""#,
        ),
    ] {
        let purified = purify_fragment(&format!("{script}\n")).unwrap();
        assert_eq!(purified.code, format!("{code}\n"));
    }
    for script in [
        r#"echo -e "\e[1m$1""#,
        r#"x=1; echo -e "\x4$x""#,
        r#"x=1; echo -e "\x4"$x"#,
        r#"x=1; echo -e "\u00e$x""#,
        r#"x=1; echo -e "\U0001f60$x""#,
        r#"echo -e '\x4'"1""#,
        r"echo -e $'\\x41'",
    ] {
        let error = purify_fragment(&format!("{script}\n")).unwrap_err();
        assert!(
            error.to_string().contains("`echo -e` or `%b` with"),
            "{script}"
        );
    }
}

/// bash writes `{a,b}` out first, so `$x{a,b}` is `$xa $xb`.
#[test]
fn test_1357_a_brace_list_after_a_variable() {
    for (script, code) in [
        ("f $x{,.b}\n", "f \"$x\" \"$x\".b\n"),
        ("f ${x}{a,b}\n", "f \"${x}\"a \"${x}\"b\n"),
        ("f $#{1,a}\n", "f ${#}1 $#a\n"),
        ("f $1{0,1}\n", "f \"$1\"0 \"$1\"1\n"),
    ] {
        assert_eq!(purify_fragment(script).unwrap().code, code);
        assert_eq!(purify_fragment(code).unwrap().code, code);
    }
    for script in [
        "f $x{a,b}\n",
        "f $x{/a,1}\n",
        "for i in $x{_,-}; do a; done\n",
    ] {
        let error = purify_fragment(script).unwrap_err().to_string();
        assert!(error.contains("becomes part of the name"), "{error}");
    }
}

#[test]
fn test_1357_a_declared_value_keeps_its_last_space() {
    for (script, code) in [
        ("declare v=a\\ ; b\n", "v=a\\ ; b\n"),
        ("declare -x v=a\\ ; b\n", "export v=a\\ ; b\n"),
        ("declare v; b\n", ":; b\n"),
    ] {
        assert_eq!(purify_fragment(script).unwrap().code, code);
    }
}

/// Bash expands no wildcard and no brace list inside `[[ ]]`; `[` does.
#[test]
fn test_1357_wildcards_in_a_test_are_quoted() {
    for (test, expected) in [
        ("[[ -n a* ]]", "[ -n 'a*' ]"),
        ("[[ a? == x ]]", "[ 'a?' = x ]"),
        ("[[ ~/a* == x ]]", "[ ~/'a*' = x ]"),
        ("[[ {a,b} == x ]]", "[ '{a,b}' = x ]"),
        ("[[ \"$x\"* == x ]]", "[ \"$x\"'*' = x ]"),
        ("[[ ~/a == x ]]", "[ ~/a = x ]"),
        // shellcheck cannot read these unquoted
        ("[[ -q == x ]]", "[ '-q' = x ]"),
        ("[[ -q ]]", "[ '-q' != '' ]"),
        ("[[ ! -5 ]]", "[ ! -5 != '' ]"),
        ("[[ -5 == x ]]", "[ -5 = x ]"),
    ] {
        let purified = purify_source(&format!("{test}\n")).unwrap();
        assert_eq!(purified.code, format!("#!/bin/sh\n{expected}\n"), "{test}");
    }
}

/// An operator is one only in its place; elsewhere it is text to compare.
#[test]
fn test_1357_an_operator_out_of_place_is_text() {
    for (test, expected) in [
        ("[ x == == ]", "[ x = == ]"),
        ("[ \"$x\" = == ]", "[ \"$x\" = == ]"),
        ("[ ! == = == ]", "[ ! == = == ]"),
        ("[ x \"==\" y ]", "[ x = y ]"),
        ("[ ! == x ]", "[ ! = x ]"),
        ("[ ! \"<\" = x ]", "[ ! \"<\" = x ]"),
        ("[ x -a '<' == '<' ]", "[ x -a '<' = '<' ]"),
        ("[ ! -nt = -nt ]", "[ ! -nt = -nt ]"),
        ("[ \"$x\" = \"<\" ]", "[ \"$x\" = \"<\" ]"),
        ("[ -a = x ]", "[ -a = x ]"),
        ("[ ! -a x ]", "[ ! -e x ]"),
        ("[ x -a -a y ]", "[ x -a -e y ]"),
        ("[ \\( -a y \\) -o x == y ]", "[ \\( -e y \\) -o x = y ]"),
        ("test x == ]", "test x = ]"),
        ("[[ x == == ]]", "[ x = == ]"),
        ("[[ ! '<' == -1 ]]", "[ ! '<' = -1 ]"),
    ] {
        let purified = purify_fragment(test).unwrap().code;
        assert_eq!(purified.trim_end(), expected, "{test}");
    }
    for test in [
        "[ ! '<' x ]",
        "[ x \\> y ]",
        "[ ! x -nt y ]",
        "[ a -a x -ef y ]",
    ] {
        let error = purify_fragment(test).unwrap_err().to_string();
        assert!(error.contains("the test `"), "{test}: {error}");
    }
}

/// One line can open two here-documents; the listed change shows both as written.
#[test]
fn test_1357_a_change_lists_every_here_document_of_its_line() {
    for end in ["", "\n", "\necho c", "\necho c\n"] {
        let purified = purify_fragment(&format!("cat <<<a; cat <<<b{end}")).unwrap();
        let [change] = &purified.changes[..] else {
            panic!("one change expected: {:?}", purified.changes);
        };
        assert_eq!(
            change.after, "cat <<'EOF'; cat <<'EOF'\na\nEOF\nb\nEOF",
            "{end:?}"
        );
        assert!(purified.code.starts_with(&change.after), "{end:?}");
    }
}

/// `$17` means `${1}7`, but no digit can join `$*` or `$?`.
#[test]
fn test_1357_only_a_position_gets_braces_before_a_digit() {
    for (source, expected) in [
        ("printf '%s' \"$17\"", "printf '%s' \"${1}7\""),
        ("printf '%s' \"$*7\"", "printf '%s' \"$*7\""),
        ("printf '%s' \"$?7\"", "printf '%s' \"$?7\""),
        ("cat <<<\"$*\"7", "cat <<EOF\n$*7\nEOF"),
    ] {
        let once = purify_fragment(source).unwrap().code;
        assert_eq!(once.trim_end(), expected, "{source}");
        assert_eq!(purify_fragment(&once).unwrap().code, once, "{source}");
    }
}

#[test]
fn test_1357_output_of_an_exit_trap_in_a_redirected_block_warns() {
    let trap = "trap 'echo bye' EXIT\n";
    let stops = "{ false; echo a; } >f\n";
    for (source, line) in [
        (format!("set -e\n{trap}{stops}"), Some(3)),
        (format!("{trap}{{\nexit 1\n}} 2>&1\n"), Some(4)),
        (format!("{trap}for x in a; do exit; done >>f\n"), Some(2)),
        (
            "set -e\ntrap 'rm -f f; echo a' 0\nif a; then b; fi >f\n".into(),
            Some(3),
        ),
        // Nothing stops it, or nothing is printed there
        (format!("{trap}{stops}"), None),
        (format!("set -e\n{stops}"), None),
        (format!("set -e\ntrap 'rm -f f' EXIT\n{stops}"), None),
        (format!("set -e\ntrap - EXIT\n{stops}"), None),
        (format!("set -e\ntrap 'echo bye' INT\n{stops}"), None),
        (format!("set -e\n{trap}(false) >f\n"), None),
        (format!("set -e\n{trap}while a; do b; done <f\n"), None),
        (format!("#!/bin/sh\nset -e\n{trap}{stops}"), None),
    ] {
        let warnings = purify_source(&source).unwrap().warnings;
        let found: Vec<_> = warnings
            .iter()
            .filter(|w| w.message.contains("EXIT trap"))
            .map(|w| w.line)
            .collect();
        assert_eq!(found, Vec::from_iter(line), "{source}");
    }
}
