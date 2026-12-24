use super::{purify_fragment, purify_source, SourceError, Warning};
use crate::bash_parser::shell_ast::*;
use crate::bash_parser::shell_parse::parse_for_purify;

fn fragment(source: &str) -> String {
    purify_fragment(source).map_or_else(|e| format!("ERR {e}"), |p| p.code)
}

#[test]
fn test_1357_parser_word_spans_cover_their_text() {
    let source = "é=1\nfoo a\"b $x\"'c' $(bar \"$y\" >out) <<EOF && baz $z\nv $w\nEOF\nfor i in q r; do s \"t\"; done\n";
    let chars: Vec<char> = source.chars().collect();
    let (program, _) = parse_for_purify(source, false).unwrap();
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

/// Not the last line of the script, which can be far away
#[test]
fn test_1357_unterminated_names_the_line_where_it_starts() {
    for (script, line, what) in [
        ("a\ncase x in\nb) c ;;\n", 2, "`case`"),
        ("a\ncase x in\nb) c\n", 2, "`case`"),
        ("a\n[[ b\nc\n", 2, "`[[`"),
        ("a\nx=(b\nc\n", 2, "array assignment"),
        ("a\ncat <<E\nb\nc\n", 2, "here-document `E`"),
        ("a\ncat <<A <<E\nb\nA\nc\n", 2, "here-document `E`"),
        ("a\necho 'b\nc\n", 2, "single quote"),
        ("a\necho \"b\nc\n", 2, "double quote"),
        ("a\necho $'b\nc\n", 2, "$'...' string"),
        ("a\necho `b\nc\n", 2, "backtick command substitution"),
        ("a\necho ${b:-c\nd\n", 2, "`${`"),
        ("a\necho ${b:-c\n'd\ne\n", 3, "single quote in `${`"),
    ] {
        let expected = SourceError::Unparsed {
            line,
            reason: format!("unterminated {what}"),
        };
        assert_eq!(purify_source(script).unwrap_err(), expected, "{script}");
    }
}

#[test]
fn test_1357_only_esac_may_follow_the_last_case_arm() {
    let expected = SourceError::Unparsed {
        line: 3,
        reason: "expected `;;` or `esac` after a case arm".to_string(),
    };
    let script = "a\ncase x in\nb) c )\nesac\n";
    assert_eq!(purify_source(script).unwrap_err(), expected);
    let source = "case x in\nb) c ;;\nd) e\nesac\n";
    assert_eq!(fragment(source), source);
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
        ("export \"$a=1\"\n", "command export \"$a=1\"\n"),
        ("readonly \"$a\"\n", "command readonly \"$a\"\n"),
        ("unset \"$a\"\n", "command unset \"$a\"\n"),
        (
            "while a; do readonly x=1; done\n",
            "while a; do command readonly x=1; done\n",
        ),
        (
            "f() { readonly x=1; }; f; f\n",
            "f() { command readonly x=1; }; f; f\n",
        ),
        (
            "f() { readonly x=1; }; g() { f; }; g\n",
            "f() { command readonly x=1; }; g() { f; }; g\n",
        ),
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
        "export \"a=1\" 'b' c=\"$d\"\n",
        "readonly x=1\n",
        "f() { readonly x=1; }; f \"$@\"\n",
        "unset -f \"$a\"\n",
    ] {
        assert_eq!(purify_fragment(source).unwrap().code, source);
    }
}

/// Where nothing can make sh go on after the error, a warning says so
#[test]
fn test_1357_an_error_that_ends_only_sh_warns() {
    let warnings = |source: &str| purify_fragment(source).unwrap().warnings;
    for (source, line, text) in [
        ("readonly x=1\nx=2\n", 2, "if `x` is readonly by now"),
        ("readonly x\nx+=2\n", 2, "readonly by now"),
        ("readonly x=1 y\ny=2 a\n", 2, "if `y` is readonly"),
        ("readonly x=1\nexport x=2\n", 2, "readonly by now"),
        ("readonly x=1\nunset x\n", 2, "readonly by now"),
        ("readonly x=1\n(( x += 2 ))\n", 2, "readonly by now"),
        ("readonly x=1\n: $((x = 2))\n", 2, "readonly by now"),
        (
            "readonly x=1\nfor x in a b; do c; done\n",
            2,
            "readonly by now",
        ),
        (
            "readonly x=1\nfor ((x = 0; x < 2; x++)); do a; done\n",
            2,
            "readonly by now",
        ),
        (
            "readonly x=1\nf() {\n  local x=2\n}\n",
            3,
            "readonly by now",
        ),
        ("readonly x=1\neval 'x=2'\n", 2, "readonly by now"),
        ("f() { local \"$1=2\"; }\n", 1, "sh ends the script"),
        ("f() { declare \"$1\"; }\n", 1, "sh ends the script"),
        ("export \"$1=2\" y=1\n", 1, "leaves out the names after"),
        ("unset \"$1\"\n", 1, "prints an error; bash does not"),
    ] {
        let found = warnings(source);
        assert_eq!(found.len(), 1, "{source}{found:?}");
        assert_eq!(found[0].line, line, "{source}");
        assert!(found[0].message.contains(text), "{source}{found:?}");
        let script = format!("#!/bin/sh\n{source}");
        let of_sh = purify_source(&script).map_or_else(|_| Vec::new(), |p| p.warnings);
        let says_so = |w: &super::Warning| w.message.contains(text);
        assert!(!of_sh.iter().any(says_so), "{source}");
    }
    for source in [
        "x=1\nreadonly x\n",
        "f() { x=1; }\nf\nreadonly x\n",
        "readonly x=1\n(x=2)\n",
        "readonly x=1\ny=\"$(x=2)\"\n",
        "readonly x=1\nexport x y=2\n",
        "export y=1 \"$1=2\"\n",
    ] {
        assert!(warnings(source).is_empty(), "{source}");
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
        ("local x", "local x=''"),
        ("local x y", "local x='' y=''"),
        ("local x=1; local x", "local x=1; local x"),
        (
            "local x y=1; a \"${x-u}\"",
            "{ local x='' y=1; unset x; }; a \"${x-u}\"",
        ),
        (
            "declare x; [ -v x ]",
            "{ local x=''; unset x; }; [ -n \"${x+x}\" ]",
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
        ("let x++\n", "[ \"$(((x+=1)-1))\" -ne 0 ]\n"),
        ("(( x-- ))\n", "[ \"$(((x-=1)+1))\" -ne 0 ]\n"),
        ("y=$((++x))\n", "y=$((x+=1))\n"),
        ("y=$((2 * x++))\n", "y=$((2 * ((x+=1)-1)))\n"),
        ("y=$((x++ + --z))\n", "y=$((((x+=1)-1) + (z-=1)))\n"),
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

/// Purify a script with `levels` of `open`...`close` around one command.
fn purify_nested(open: &str, close: &str, levels: usize) -> Result<String, String> {
    let (open, close) = (open.repeat(levels), close.repeat(levels));
    let script = format!("#!/bin/bash\n{open}echo a{close}\n");
    // The stack of a test thread, and more than the browser gives the module
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || purify_source(&script).map_err(|e| e.to_string()))
        .expect("a thread can start")
        .join()
        .expect("purify returns")
        .map(|purified| purified.code)
}

#[test]
fn test_1357_deep_nesting_is_an_error_and_not_a_crash() {
    for (open, close) in [
        ("$(", ")"),
        ("\"$(", ")\""),
        ("( ", " )"),
        ("{ ", "; }"),
        ("if a; then ", "; fi"),
        ("${x:-", "}"),
        ("echo $((", "))"),
        ("echo $((", ") )"),
        ("f() { ", "; }"),
        ("cat <(", ")"),
        ("case a in a) ", ";; esac"),
    ] {
        for levels in [51, 20_000] {
            let error = purify_nested(open, close, levels).expect_err(open);
            assert!(
                error.contains("nested more than 50 levels deep"),
                "{open}: {error}"
            );
        }
        // Whatever the answer is, there is one
        let _ = purify_nested(open, close, 49);
    }
    let code = purify_nested("if a; then ", "; fi", 49).expect("49 levels are fine");
    assert_eq!(code.matches("if a; then ").count(), 49);
}

/// Each level used to double the time: 60 levels would take longer than a life.
#[test]
fn test_1357_nested_commands_that_look_like_arithmetic_take_linear_time() {
    let code = purify_nested("echo $((", ") )", 15).expect("15 levels are fine");
    assert_eq!(code.matches("$( (").count(), 15, "{code}");
    let error = purify_nested("echo $((", "", 20).expect_err("nothing closes them");
    assert!(error.contains("expected `)`"), "{error}");
}

#[test]
fn test_1357_a_long_chain_is_an_error_and_not_a_crash() {
    let refusals = [
        ("a && ", "", "a chain of more than 300 commands"),
        ("( a || ", ")", "nested more than 50 levels deep"),
    ];
    for (open, close, message) in refusals {
        let error = purify_nested(open, close, 20_000).expect_err(open);
        assert!(error.contains(message), "{open}: {error}");
    }
    let list = format!("echo {}b{}\n", "{a,".repeat(20_000), "}".repeat(20_000));
    let error = purify_source(&list).expect_err("a long list").to_string();
    assert!(error.contains("the long list"), "{error}");
    let chain = purify_nested("a && ", "", 299).expect("300 commands are fine");
    assert_eq!(chain.matches("a && ").count(), 299);
    // The chain and the nesting share one limit
    let links = format!("{} )", " && a".repeat(100));
    let error = purify_nested("( ", &links, 5).expect_err("500 links on one path");
    assert!(error.contains("a chain of more than 300"), "{error}");
    // Commands beside each other do not
    let line = format!("{}a\n", "a && ".repeat(200));
    assert!(purify_source(&line.repeat(5)).is_ok());
}

#[test]
fn test_1357_a_long_test_is_refused() {
    for (open, close) in [("! ", ""), ("( ", " )"), ("a && ", ""), ("a || ", "")] {
        let test = |levels: usize| {
            let (open, close) = (open.repeat(levels), close.repeat(levels));
            purify_source(&format!("#!/bin/bash\n[[ {open}a{close} ]]\n"))
        };
        assert!(test(50).is_ok(), "{open}");
        let error = test(20_000).expect_err(open).to_string();
        assert!(error.contains("a test with more than 50"), "{error}");
    }
}

/// The CLI asks the older parser where the error is
#[test]
fn test_1357_the_older_parser_refuses_deep_scripts() {
    use crate::bash_parser::BashParser;
    for (open, close) in [
        ("( ", " )"),
        ("{ ", "; }"),
        ("if a; then ", "; fi"),
        ("a && ", ""),
        ("f() { ", "; }"),
    ] {
        // This lexer looks for the end of each `{`, which takes long in 20,000 of them
        let levels = if open.contains('{') { 1_000 } else { 20_000 };
        let script = format!("{}a{}\n", open.repeat(levels), close.repeat(levels));
        let error = BashParser::new(&script).and_then(|mut p| p.parse()).err();
        let error = error.expect(open).to_string();
        assert!(error.contains("nested more than 200 levels"), "{error}");
    }
    for (open, close) in [("(", ")"), ("- ", ""), ("1 ? 2 : ", ""), ("1 + ", "")] {
        let sum = format!("{}1{}", open.repeat(20_000), close.repeat(20_000));
        let error = BashParser::new("a").and_then(|mut p| p.parse_arithmetic_expr(&sum));
        let error = error.expect_err(open).to_string();
        assert!(error.contains("too many operators"), "{error}");
    }
}

/// bash 5.1 reads these in one way, and 5.2 in another.
#[test]
fn test_1357_text_that_bash_versions_read_differently_is_refused() {
    for script in [
        "cat <<X\n${t%$'a'}\nX\n",
        r#"echo "$(echo ${u:-$'a\tb'})""#,
        r#"echo "$(echo ${x:+a $'b*'})""#,
        r#"IFS=_; echo "$(echo ${u:-$'a_b'})""#,
    ] {
        let error = fragment(script);
        assert!(
            error.contains("which bash versions read differently"),
            "{error}"
        );
    }
    let plain =
        r#"v=$(echo ${u:-$'a\tb'}); echo "$(echo ${u:-$'a_b'})" ; v=$(cat <<<${u:-$'c d'})"#;
    assert!(!fragment(plain).contains("ERR"), "{}", fragment(plain));
}

#[test]
fn test_1357_backslashes_in_quoted_backquotes() {
    let error = fragment(r#"p "${u:-"`echo 'a\nb'`"}""#);
    assert!(error.contains("a backslash in backquotes"), "{error}");
    for (source, expected) in [
        (
            r#"p "${u:-"`echo 'a\\b'`"}""#,
            r#"p "${u:-"$(printf '%s\n' 'a\b')"}""#,
        ),
        (
            r#"p "$(( "`echo \"2\"`" + $x ))""#,
            r#"p "$(( $(echo "2") + $x ))""#,
        ),
    ] {
        assert_eq!(fragment(source).trim_end(), expected);
    }
}

/// Dash prints `$'a'` as `$a`, and no error.
#[test]
fn test_1357_bash_syntax_in_a_script_for_sh_warns() {
    for source in [
        "v=$'a'",
        "v=$\"a\"",
        "echo {1,2}",
        "ls &>f",
        "echo ${u:-$'a'}",
        "((1))",
        "echo \"$UID\" \"$EUID\"",
        "echo \"$HOSTNAME\"",
        "echo \"$BASH_SOURCE\"",
    ] {
        let warns = |shell: &str| {
            let purified = purify_source(&format!("#!/bin/{shell}\n{source}\n")).expect(source);
            let mut warnings = purified.warnings.iter();
            warnings.any(|w| w.line == 2 && w.message.contains("shells read it in different ways"))
        };
        assert!(warns("sh") && !warns("bash"), "{source}");
    }
}

/// A script for sh does what its shell does, where bash would not do the same.
#[test]
fn test_1357_a_script_for_sh_is_read_as_sh_reads_it() {
    for (source, expected) in [
        (
            r#"echo "${t%`echo \"a b\"`}""#,
            r#"echo "${t%$(echo \"a b\")}""#,
        ),
        ("v=${u:-~}", r#"v="${u:-$HOME}""#),
        ("echo ${u:-~+}", r#"echo "${u:-~+}""#),
        (r#"echo "${x:?can't find}""#, r#"echo "${x:?can't find}""#),
        (r"echo 'a\tb' $x", r#"echo 'a\tb' "$x""#),
        (r"echo -n 'a\tb'", r"printf '%b' 'a\tb'"),
        (r"echo -n '\e'", r"printf '%b' '\e'"),
        ("echo -n ab", "printf '%s' ab"),
        ("echo -E a", r"printf '%s\n' a"),
        (r"printf 'a\x41%b' '\x41'", r"printf 'a\x41%b' '\x41'"),
    ] {
        let purified = purify_source(&format!("#!/bin/sh\n{source}\n")).expect(source);
        assert_eq!(purified.code, format!("#!/bin/sh\n{expected}\n"));
        let warns = purified
            .warnings
            .iter()
            .any(|w| w.message.contains("some shells print the option"));
        assert_eq!(warns, source.contains("-E"), "{source}");
    }
}

#[test]
fn test_1357_every_way_to_write_set_e_counts() {
    let purified = |options: &str| {
        let rest = "v=$(false; echo a)\nread -r a <<<\"$none\"\n{ cat; } <missing\necho \"$v$a\"\n";
        let source = format!("#!/bin/bash\n{options}\n{rest}");
        let purified = purify_source(&source).map_err(|e| e.to_string());
        purified.map(|purified| {
            let lines = purified.code.lines().skip(options.lines().count() + 1);
            let mut warnings = purified.warnings.iter();
            let is_named = warnings.any(|w| w.message.contains("`set -e` ends the script in bash"));
            (lines.map(String::from).collect::<Vec<_>>(), is_named)
        })
    };
    let plain = purified("set -eu");
    assert_ne!(plain, purified("set -- -eu"));
    for options in [
        "set -e -u",
        "set + -eu",
        "set -xeu -- a",
        "set -eu${TRACE:+x}",
        "set -eu\"$flags\"",
        "set -o errexit -o nounset",
        "flags=-eu\nset $flags",
        "set=set\n$set -eu",
        "eval 'set -eu'",
        "eval set -eu",
        "flags=-eu\neval \"set $flags\"",
    ] {
        assert_eq!(purified(options), plain, "{options}");
    }
}

/// `echo` in sh would read a `\t` that the code puts into `x`.
#[test]
fn test_1357_echo_after_code_from_elsewhere_prints_any_value() {
    for code in ["eval \"$1\"", ". ./code", "f() { eval \"$1\"; }\nf \"$2\""] {
        let source = format!("#!/bin/bash\nx=1\n{code}\necho \"$x\"\n");
        let purified = purify_source(&source).unwrap().code;
        assert!(purified.ends_with("printf '%s\\n' \"$x\"\n"), "{purified}");
    }
    let plain = "#!/bin/sh\nx=1\necho \"$x\"\n";
    let source = plain.replace("/sh", "/bash");
    assert_eq!(purify_source(&source).unwrap().code, plain);
}

#[test]
fn test_1357_a_here_document_with_its_text_after_the_substitution_is_refused() {
    let what = "a here-document in `$( )` with its text after the `)`";
    for (source, line) in [
        ("x=$(cat <<E)\nbody\nE\n", 1),
        ("echo a\necho \"$(cat <<E; echo b)\"\nbody\nE\n", 2),
        ("cat <<A $(cat <<B)\na\nA\nb\nB\n", 1),
    ] {
        let error = purify_source(source).unwrap_err().to_string();
        let expected = format!("No POSIX sh equivalent: line {line}: {what}");
        assert!(error.starts_with(&expected), "{source}{error}");
    }
    for source in [
        "x=$(cat <<E\nbody\nE\n)\n",
        "( cat <<E )\nbody\nE\n",
        "cat <<A $(echo b)\na\nA\n",
    ] {
        assert!(purify_source(source).is_ok(), "{source}");
    }
}

#[test]
fn test_1357_odd_quotes_in_a_here_document_are_refused() {
    let refused = |text: &str| {
        let script = format!("#!/bin/bash\ncat <<EOF\n{text}\nEOF\n");
        purify_source(&script).expect_err(text).to_string()
    };
    let error = refused(r#"${x:-"a\tb"}"#);
    assert!(error.contains("line 3: a backslash in quotes"), "{error}");
    let error = refused(r#"${x:-$"a"}"#);
    assert!(
        error.starts_with("line 3") && error.contains("in a here-document"),
        "{error}"
    );
}

/// What `purify` says when it refuses this bash script.
fn refusal(script: &str) -> String {
    match purify_source(&format!("#!/bin/bash\n{script}\n")) {
        Err(error) => error.to_string(),
        Ok(purified) => format!("not refused: {}", purified.code),
    }
}

#[test]
fn test_1357_variables_only_bash_sets_are_refused() {
    for (reason, scripts) in [
        (
            "the bash variable `",
            &[
                "echo \"$_\"",
                "read -r _ x; echo \"$_\"",
                "echo $((_ + 1))",
                "echo \"$SHLVL\"",
                "echo \"$SHELLOPTS\"",
                "echo \"$HISTCMD\"",
                "echo \"${COMP_TYPE}\"",
                "export HOSTNAME",
                "readonly UID",
                "declare HOSTNAME",
                "f() { export HOSTNAME; }",
                "unset HOSTNAME",
            ][..],
        ),
        (
            "empty in some shells",
            &["echo \"$LINENO\"", "echo $((LINENO + 1))"],
        ),
        ("only sh sets", &["[ -z \"$PS1\" ]", "echo \"${PS2}\""]),
        (
            "the bash setting `",
            &[
                "GLOBIGNORE='*.o'",
                "export TMOUT=5",
                "OPTERR=0",
                "BASH_ARGV0=x",
                "TMOUT=1 read -r x",
            ],
        ),
        (
            "another value than 0",
            &["SECONDS=5", "f() { local SECONDS=5; }"],
        ),
        (
            "in arithmetic",
            &[
                "((SECONDS=0))",
                "((SECONDS++))",
                "echo $((--RANDOM))",
                "((TMOUT += 1))",
            ],
        ),
        ("a list that sh writes", &["kill -l"]),
        ("the old arithmetic", &["echo $[1+2]", "echo \"a$[1+2]\""]),
        ("as a number", &[r"[[ \1+1 -eq 2 ]]"]),
    ] {
        for script in scripts {
            let refusal = refusal(script);
            assert!(refusal.contains(reason), "{script}: {refusal}");
        }
    }
}

/// bash ignores the `!` before a command that it runs in the background, sh does not.
#[test]
fn test_1409_not_before_a_command_in_the_background_is_refused() {
    for script in [
        "! false &",
        "! false & wait $! || echo failed",
        "! { false; } &",
        "! true | false &",
        "echo a; f() { ! false & }; f",
    ] {
        let refusal = refusal(script);
        assert!(
            refusal.contains("line 2: `!` before a command that ends with `&`"),
            "{script}: {refusal}"
        );
    }
    // Both shells read these in the same way
    for script in [
        "true && ! false &",
        "! false && true &",
        "{ ! false; } &",
        "( ! false ) &",
        "! false; true &",
    ] {
        assert_eq!(
            refusal(script),
            format!("not refused: #!/bin/sh\n{script}\n")
        );
    }
    let for_sh = "#!/bin/sh\n! false &\n";
    assert_eq!(purify_source(for_sh).expect("accepted").code, for_sh);
}

#[test]
fn test_1357_a_variable_of_bash_belongs_to_the_script_once_it_is_set() {
    for script in [
        "HOSTNAME=web\necho \"$HOSTNAME\"",
        "HOSTNAME=web\nf() {\n    echo \"$HOSTNAME\"\n}\nf",
        "export HOSTNAME=web\necho \"$HOSTNAME\"",
        "HOSTNAME=web\nexport HOSTNAME\nunset HOSTNAME",
        "for HOSTNAME in a b; do echo \"$HOSTNAME\"; done",
        "read -r HOSTNAME\nprintf '%s\\n' \"${HOSTNAME%%.*}\"",
        "PS1='> '\nprintf '%s\\n' \"$PS1\"",
        "if [ -t 0 ]; then\n    HOSTNAME=web\n    echo \"$HOSTNAME\"\nfi",
        "f() {\n    HOSTNAME=web\n    if [ -t 0 ]; then echo \"$HOSTNAME\"; fi\n}",
        "[ -t 0 ] && { HOSTNAME=web; echo \"$HOSTNAME\"; }",
        "HOSTNAME=web && echo \"$HOSTNAME\"",
        "{ HOSTNAME=web; }\necho \"$HOSTNAME\"",
        "if [ -t 0 ]; then :; elif read -r HOSTNAME; then printf '%s\\n' \"$HOSTNAME\"; fi",
        "while read -r HOSTNAME; do printf '%s\\n' \"$HOSTNAME\"; done",
    ] {
        assert_eq!(fragment(script).trim_end(), script);
    }
    for (script, expected) in [
        // Bash still has the first word here
        (
            "HOSTNAME=${HOSTNAME:-web}\necho \"$HOSTNAME\"",
            "HOSTNAME=${HOSTNAME=$(hostname)}\necho \"$HOSTNAME\"",
        ),
        (
            "echo \"$HOSTNAME\"\nHOSTNAME=a",
            "echo \"${HOSTNAME=$(hostname)}\"\nHOSTNAME=a",
        ),
        // Only that command gets this value
        (
            "HOSTNAME=a env\necho \"$HOSTNAME\"",
            "HOSTNAME=a env\necho \"${HOSTNAME=$(hostname)}\"",
        ),
        (
            "if [ -t 0 ]; then echo \"$HOSTNAME\"; HOSTNAME=web; fi",
            "if [ -t 0 ]; then echo \"${HOSTNAME=$(hostname)}\"; HOSTNAME=web; fi",
        ),
        (
            "while read -r x; do echo \"$HOSTNAME\"; done\nHOSTNAME=web",
            "while read -r x; do echo \"${HOSTNAME=$(hostname)}\"; done\nHOSTNAME=web",
        ),
    ] {
        assert_eq!(fragment(script).trim_end(), expected);
    }
    for script in [
        "[ -t 0 ] && HOSTNAME=web\necho \"$HOSTNAME\"",
        "f() { echo \"$HOSTNAME\"; }\nHOSTNAME=web\nf",
        "f() { HOSTNAME=web; }\necho \"$HOSTNAME\"",
        "(HOSTNAME=web)\necho \"$HOSTNAME\"",
        "HOSTNAME=web\ntrap 'echo \"$HOSTNAME\"' EXIT",
        "HOSTNAME=web | cat\necho \"$HOSTNAME\"",
        "HOSTNAME=web &\necho \"$HOSTNAME\"",
        "for HOSTNAME in $1; do :; done\necho \"$HOSTNAME\"",
        "if [ -t 0 ]; then HOSTNAME=web; else echo \"$HOSTNAME\"; fi",
        "while [ -t 0 ]; do echo \"$HOSTNAME\"; HOSTNAME=web; done",
    ] {
        let refusal = refusal(script);
        assert!(
            refusal.contains("may still have the value"),
            "{script}: {refusal}"
        );
    }
    let refusal = refusal("HOSTNAME=${HOSTNAME%%.*}");
    assert!(refusal.contains("`${HOSTNAME%%.*}`"), "{refusal}");
}

#[test]
fn test_1357_a_builtin_that_does_something_else_in_sh_is_refused() {
    for (script, reason) in [
        ("kill -l", "`kill -l`, a list that sh writes"),
        ("set | sort", "`set`, a list that sh writes"),
        ("saved=$(trap)", "`trap`, a list that sh writes"),
        ("export -p >f", "`export -p`, a list that sh writes"),
        ("readonly", "`readonly`, a list that sh writes"),
        ("alias ll", "`alias ll`, a list that sh writes"),
        ("jobs -l", "`jobs -l`, a list that sh writes"),
        ("ulimit -a", "`ulimit -a`, a list that sh writes"),
        ("trap 'kill $(jobs -p)' EXIT", "`jobs` in a subshell"),
        ("jobs -p | wc -l", "`jobs` in a subshell"),
        ("echo \"`jobs -p`\"", "`jobs` in a subshell"),
        ("kill \"%1\"", "`kill` with the job \"%1\""),
        ("alias 'ls=ls -a'\nls", "the alias `ls`"),
        ("f() { :; }\nunset f", "write `unset -f f`"),
        ("unset -n x", "`unset -n`"),
        ("unset -a x", "`unset -a`"),
        ("unset -", "`unset -`"),
        ("command -v a b", "`command -v` with more than one name"),
        ("x=$(command -V a)", "the words of `command`"),
        ("ulimit -Su 5", "`ulimit -Su`"),
        ("cd -e /tmp", "`cd -e`"),
        ("cd -P -@ /tmp", "`cd -@`"),
        ("kill -n 9 \"$1\"", "`kill -n` (write `kill -s`)"),
        ("getopts -- ab o", "`getopts --`"),
        ("fc -l", "`fc`"),
        ("set -m", "`set -m`, job control"),
        ("set -o", "`set -o`, a list that sh writes"),
        ("set +o >f", "`set +o`, a list that sh writes"),
        ("set -e -uo", "`set -uo`, a list that sh writes"),
        ("set -eo pipefail -o monitor", "`set -m`, job control"),
        ("sleep 1 &\nfg", "`fg`, job control"),
        ("bg %1", "`bg`, job control"),
        ("(return 0) && echo a", "`return` in a subshell"),
        ("x=2 export y=3", "an assignment before `export`"),
        ("x=2 declare y=3", "an assignment before `declare`"),
        ("printf '%5q' a", "the `printf` format"),
        (
            "x='\\x41'; printf \"$x\"",
            "a `printf` format with a variable",
        ),
        (
            "echo $((9223372036854775808))",
            "the number `9223372036854775808`",
        ),
        (
            "echo $((0xffffffffffffffff))",
            "the number `0xffffffffffffffff`",
        ),
    ] {
        let refusal = refusal(script);
        assert!(refusal.contains(reason), "{script}: {refusal}");
    }
}

#[test]
fn test_1357_a_script_for_sh_keeps_what_sh_does_with_builtins() {
    for line in [
        "set | sort",
        "trap",
        "export -p",
        "jobs -l",
        "jobs -p | wc -l",
        "alias ls='ls -a'\nls",
        "f() { :; }\nunset f",
        "ulimit -u 5",
        "kill %1",
        "kill -n 9 1",
        "cd -e /tmp",
        "set -o",
        "set -eo",
        "getopts -- ab o",
        "set -m\nsleep 1 &\nfg",
        "return 0",
        "(return 0) && echo a",
        "type ls | cat",
        "trap 'rm -f a' EXIT",
        "f() { while getopts ab o; do :; done; }",
    ] {
        let script = format!("#!/bin/sh\n{line}\n");
        let purified = purify_source(&script).expect(line);
        assert_eq!(purified.code, script);
        let warnings = purified.warnings;
        assert!(warnings.is_empty(), "{line}: {warnings:?}");
    }
}

#[test]
fn test_1357_a_builtin_that_does_the_same_in_sh_is_kept() {
    for script in [
        "sleep 1 &\njobs -p",
        "kill -l 15",
        "kill -9 \"$1\"",
        "kill -s TERM 1",
        "cd -L -P /tmp",
        "cd -",
        "cd -- -e",
        "set -- -m",
        "set -e -- --name monitor",
        "set +m",
        "set +o monitor",
        "alias ll='ls -l'\necho a",
        "f() { :; }\nunset -f f",
        "unset x y",
        "command -v ls >/dev/null",
        "type ls >/dev/null 2>&1",
        "ulimit -Sn 1024",
        "umask 077",
        "f() { return 1; }\nf",
        "f() { (return 1) || echo a; }\nf",
        "echo $((9223372036854775807 + 0x7fffffffffffffff))",
        "printf '%d%%(a) %5.1f\\n' 1 2",
    ] {
        assert_eq!(fragment(script).trim_end(), script);
    }
    for (script, expected) in [
        ("x=`<f`", "x=\"$(cat <f)\""),
        ("x=$(<f)", "x=\"$(cat <f)\""),
        ("echo $((  ))", "echo $((0))"),
        (
            "trap 'exit 1' SIGINT TERM\ntrap 'rm -f a' EXIT",
            "trap 'exit 1' INT TERM\ntrap 'rm -f a' EXIT",
        ),
    ] {
        assert_eq!(fragment(script).trim_end(), expected);
    }
}

#[test]
fn test_1357_a_bare_name_compared_as_a_number_is_translated() {
    let code = fragment("if [[ EUID -ne 0 || 5 -eq UID ]]; then exit 1; fi");
    let expected =
        "if [ \"$(($(id -u)))\" -ne 0 ] || [ 5 -eq \"$(($(id -ru)))\" ]; then exit 1; fi";
    assert_eq!(code.trim_end(), expected);
}

#[test]
fn test_1357_a_value_that_is_not_the_same_in_sh_warns() {
    let warnings = |shell: &str, script: &str| -> Vec<String> {
        let purified = purify_source(&format!("#!/bin/{shell}\n{script}\n")).expect(script);
        purified.warnings.into_iter().map(|w| w.message).collect()
    };
    for (script, what) in [
        ("echo \"$-\"", "fewer letters in sh"),
        ("echo \"${COLUMNS:-80}\"", "from the terminal"),
        ("echo $((LINES / 2))", "from the terminal"),
        ("PS4='+ $LINENO: '", "`PS4`"),
        ("ls .*", "also matches `.` and `..`"),
        ("for f in a/.?; do ls \"$f\"; done", "also matches"),
        ("ls ..* b", "also matches"),
        ("ls \"$d\"/.[!a]*", "also matches"),
        ("ls .[.]", "also matches"),
        ("return 0", "ends the script in sh"),
        ("trap 'rm -f a' EXIT", "a signal such as Ctrl-C"),
        (
            "trap 'exit 1' INT\ntrap 'rm -f a' 0",
            "a signal such as Ctrl-C",
        ),
        (
            "f() { while getopts ab o; do :; done; }",
            "starts again at each call",
        ),
        ("type ls 2>/dev/null", "`type` answers in other words"),
        ("command -V ls >f", "`command` answers in other words"),
    ] {
        let found = warnings("bash", script);
        assert!(
            found.iter().any(|w| w.contains(what)),
            "{script}: {found:?}"
        );
        assert_eq!(warnings("sh", script), Vec::<String>::new(), "{script}");
    }
    for script in [
        "case $- in *i*) echo i ;; esac",
        "[[ $- == *i* ]]",
        "COLUMNS=80; echo \"$COLUMNS\"",
        "PS4='+ '",
        "ls .[!.]* ..?* .[a-z]* .*.txt *.c \"$d\".* a/.b* .",
        "case .a in .*) echo a ;; esac",
        "kill -l 9",
        "SECONDS=0",
        "trap 'exit 1' SIGINT TERM\ntrap 'rm -f a' EXIT",
        "trap - EXIT",
        "trap '' EXIT",
        "f() { OPTIND=1; while getopts ab o; do :; done; }",
        "f() { local OPTIND; while getopts ab o; do :; done; }",
        "while getopts ab o; do :; done",
        "type ls &>/dev/null",
        "x=$(command -v ls)",
    ] {
        assert_eq!(warnings("bash", script), Vec::<String>::new(), "{script}");
    }
}

#[test]
fn test_1357_a_script_for_sh_keeps_what_sh_does_with_variables() {
    for line in [
        "echo \"$LINENO\"",
        "echo \"$PS1\"",
        "TMOUT=5",
        "SECONDS=10; echo \"$SECONDS\"",
        "[ -n \"$HOSTNAME\" ] || HOSTNAME=\"$(hostname)\"; echo \"$HOSTNAME\"",
        "export HOSTNAME",
        "unset HOSTNAME",
    ] {
        let script = format!("#!/bin/sh\n{line}\n");
        let purified = purify_source(&script).expect(line);
        assert_eq!(purified.code, script);
        assert!(
            purified.warnings.is_empty(),
            "{line}: {:?}",
            purified.warnings
        );
    }
}

#[test]
fn test_1357_a_status_that_sh_does_not_have_is_refused() {
    let substitution = "`$?` after a `$(...)` in the same command";
    let first_test = "`$?` after the first test of a `[[ ]]`";
    let loop_test = "`$?` at the start of a `for ((...))` loop";
    for (script, reason) in [
        ("out=$(false) rc=$?", substitution),
        ("out=`false` rc=${?}", substitution),
        ("export a=$(false) b=$?", substitution),
        ("f() { local a=$(false) b=$?; }", substitution),
        ("a=(b $(false) $?)", substitution),
        ("echo \"$(false)\" \"rc=$?\"", substitution),
        ("echo \"$(false) ${#?}\"", substitution),
        ("echo ${x:-$(false)$?}", substitution),
        ("echo $(($(echo 1) + $?))", substitution),
        ("(( $(echo 1) + $? ))", substitution),
        ("echo $(false) $(echo $?)", substitution),
        ("echo $(false) $(echo a | echo $?)", substitution),
        ("echo $(false) $(echo $? &)", substitution),
        ("echo $(false) $( (echo $?) )", substitution),
        (
            "echo $(false) $(if [ $? = 1 ]; then echo a; fi)",
            substitution,
        ),
        (
            "echo $(false) $(while [ $? = 1 ]; do echo a; done)",
            substitution,
        ),
        (
            "echo $(false) $(for i in $?; do echo $i; done)",
            substitution,
        ),
        (
            "echo $(false) $(for i in a; do echo $?; done)",
            substitution,
        ),
        (
            "echo $(false) $(case $? in 1) echo a ;; esac)",
            substitution,
        ),
        (
            "echo $(false) $(case a in a) echo $? ;; esac)",
            substitution,
        ),
        ("echo $(false) $(echo a >$?)", substitution),
        ("[[ \"$(false)$?\" == 1 ]]", substitution),
        ("[ \"$(false)$?\" = 1 ]", substitution),
        ("for i in $(false) $?; do echo $i; done", substitution),
        ("for i in $(false); do echo $?; done", substitution),
        ("case $(false) in a) ;; *) echo $? ;; esac", substitution),
        ("case a in $(false)) ;; $?) ;; esac", substitution),
        ("cat <<E\n$(false)$?\nE", "line 2: `$?` after a `$(...)`"),
        ("echo \"$(\nx=$(false) y=$?\n)\"", "line 2: `$?` after a"),
        ("echo $(false) `echo $?`", substitution),
        ("cat <<<\"$(false)$?\"", substitution),
        ("echo a >\"$(echo f)\" 2>\"$?\"", substitution),
        ("{ echo $?; } >\"$(echo f)\"", substitution),
        ("echo a && x=$(false) y=$?", substitution),
        ("if x=$(false) y=$?; then echo $y; fi", substitution),
        ("[[ -z $out || $? -ne 0 ]]", first_test),
        (
            "echo a\n[[ -n a &&\n\"$(false)\" == \"$?\" ]]",
            "line 3: `$?` after the first",
        ),
        ("[[ -n a && ! $? -eq 1 ]]", first_test),
        ("[[ ! ( -n a && a$? == a1 ) ]]", first_test),
        ("[[ -n a && $(( $? + 1 )) -eq 2 ]]", first_test),
        ("[[ -n a && $(echo $?) -eq 1 ]]", first_test),
        ("if [[ -n a && $? -eq 1 ]]; then echo a; fi", first_test),
        ("for ((i=0; i<$?; i++)); do echo $i; done", loop_test),
        ("for ((i=0; i<${?}; i++)); do echo $i; done", loop_test),
        ("for ((i=0; i<3; i++)); do echo $?; done", loop_test),
    ] {
        let error = purify_fragment(script).unwrap_err().to_string();
        assert!(error.contains(reason), "{script}: {error}");
    }
}

#[test]
fn test_1357_a_command_that_uses_the_status_unseen_is_refused() {
    let functions = "show() { echo $?; }\ndie() { local rc=$?; echo $1; exit $rc; }\n\
                     outer() { inner; }\ninner() { { show; } >&2; }\nback() { return; }\n\
                     evaluates() { eval 'inner; :'; }\n";
    for (script, name, reason) in [
        ("cmd || die \"at $(date)\"", "die", "after a `$(...)`"),
        ("show \"a\" `date`", "show", "after a `$(...)`"),
        ("x=$(date) show", "show", "after a `$(...)`"),
        ("show >\"$(date)\"", "show", "after a `$(...)`"),
        ("outer \"$(date)\"", "outer", "after a `$(...)`"),
        ("back \"$(date)\"", "back", "after a `$(...)`"),
        ("x=$(date)$(outer)", "outer", "after a `$(...)`"),
        ("x=$(date)$(exit)", "exit", "after a `$(...)`"),
        ("x=$(date)$(eval 'echo $?')", "eval", "after a `$(...)`"),
        ("x=$(date)$(eval show)", "eval", "after a `$(...)`"),
        ("x=$(date)$(eval \"show $y\")", "eval", "after a `$(...)`"),
        ("evaluates \"$(date)\"", "evaluates", "after a `$(...)`"),
        ("[[ -n a && $(show) ]]", "show", "after the first test"),
        (
            "for ((i=0; i<3; i++)); do outer; done",
            "outer",
            "at the start of a `for",
        ),
    ] {
        let error = purify_fragment(&format!("{functions}{script}"));
        let error = error.unwrap_err().to_string();
        let expected = format!("`{name}`, which uses `$?`, {reason}");
        assert!(error.contains(&expected), "{script}: {error}");
    }
    let set_e = "at the start of a `$(...)` under `set -e`";
    for (script, name) in [
        ("x=$(echo $?; date)", "`$?`"),
        ("x=`echo $?; date`", "`$?`"),
        ("x=$(show)", "`show`, which uses `$?`,"),
        ("x=$(eval \"$y\"$(back))", "`back`, which uses `$?`,"),
    ] {
        let error = purify_fragment(&format!("{functions}set -e\n{script}"));
        let error = error.unwrap_err().to_string();
        assert!(
            error.contains(&format!("{name} {set_e}")),
            "{script}: {error}"
        );
    }
    for script in [
        "set -e\nx=\"$(set +e; echo $?; date)\"",
        "set -e\nx=\"$(echo $?)\"",
        "show() { echo \"$?\"; }\nx=\"$(date)\"\nshow \"$x\"",
        "show() { echo \"$?\"; }\nx=\"$(show)$(date)\"",
        "late() { :; echo \"$?\"; }\nlate \"$(date)\"",
        "late() { x=\"$(date)\"; show; }\nshow() { echo \"$?\"; }\nlate \"$(date)\"",
        "one() { two; }\ntwo() { one; }\none \"$(date)\"",
        "x=\"$(date)$(exit 1)\"",
        "x=\"$(date)$(date; exit)\"",
        "x=\"$(date)\"; exit",
    ] {
        assert_eq!(fragment(script).trim_end(), script);
    }
}

#[test]
fn test_1357_a_status_that_is_the_same_in_sh_is_kept() {
    for script in [
        "out=\"$(false)\"\nrc=$?",
        "printf '%s %s\\n' \"$?\" \"$(false)\"",
        "x=\"$(false)\" echo \"$?\"",
        "x=$? y=\"$(false)\"",
        "x=\"$(false; echo \"$?\")\" y=\"$(true; echo \"$?\")\"",
        "x=\"$(false)\" y=\"$(f() { echo \"$?\"; })\"",
        "x=\"$(false)\" y=\"$(true && echo \"$?\")\"",
        "printf '%s\\n' \"$(echo a)\" | echo \"$?\"",
        "x=\"$(false)\" && echo \"$?\"",
        "if x=\"$(false)\"; then :; else echo \"$?\"; fi",
        "case $? in 1) echo \"$?\" ;; esac",
        "for i in a b; do echo \"$?\"; done",
        "while [ \"$?\" -eq 1 ]; do x=\"$(false)\"; done",
        "printf '%s\\n' \"$(false)$x\" >f",
        "[ \"$?\" -eq 1 ] && [ -n \"$x\" ]",
    ] {
        assert_eq!(fragment(script).trim_end(), script);
    }
    for (script, expected) in [
        (
            "[[ $? -eq 1 && -n $x ]]",
            "if [ \"$?\" -eq 1 ] && [ -n \"$x\" ]; then true; else false; fi",
        ),
        (
            "(( $? == 1 && 2 > 1 ))",
            "[ \"$(($? == 1 && 2 > 1))\" -ne 0 ]",
        ),
    ] {
        assert_eq!(fragment(script).trim_end(), expected, "{script}");
    }
    let for_sh = "#!/bin/sh\nout=\"$(false)\" rc=$?\necho \"$rc\"\n";
    assert_eq!(purify_source(for_sh).unwrap().code, for_sh);
}

#[test]
fn test_1357_a_set_with_a_caret_is_written_as_every_sh_reads_it() {
    for (script, expected) in [
        (
            "case \"$x\" in [^a]|\"$y\"[^b-d]*) : ;; esac",
            "case \"$x\" in [!a]|\"$y\"[!b-d]*) : ;; esac",
        ),
        (
            "case b in [^\"$x\"]*[^[:alpha:]]) : ;; esac",
            "case b in [!\"$x\"]*[![:alpha:]]) : ;; esac",
        ),
        (
            "case b in [\\\n^\\\na]) : ;; esac",
            "case b in [\\\n!\\\na]) : ;; esac",
        ),
        ("x=\"${v%%[^0-9]*}\"", "x=\"${v%%[!0-9]*}\""),
        ("x=${v##*[^a-z\"$y\"]}", "x=\"${v##*[!a-z\"$y\"]}\""),
        ("x=$((${v#[^0-9]} + 1))", "x=$((${v#[!0-9]} + 1))"),
        ("cat <<E\n${v%[^/]*}\nE", "cat <<E\n${v%[!/]*}\nE"),
        ("x=\"${a:-${b%[^c]}}\"", "x=\"${a:-${b%[!c]}}\""),
        (
            "eval 'case b in [^a]) : ;; esac'",
            "eval 'case b in [!a]) : ;; esac'",
        ),
    ] {
        assert_eq!(fragment(script).trim_end(), expected, "{script}");
    }
    // Quoted, in the set, not a set, or not a pattern
    for script in [
        "case \"$x\" in \"[^a]\"|'[^a]'|\\[^a]|[\\^a]|[\"^\"a]) : ;; esac",
        "case \"$x\" in [[^a]|[a^b]|[!^a]|[^a) : ;; esac",
        "x=\"${v%%\"[^0-9]\"*}\"",
        "grep '[^#]' f",
        "grep \\[^a] \"[^b]\"",
        "ls [[^a]* [!^a]*",
        "x='[^a]'\ngrep \"$x\" f",
    ] {
        assert_eq!(fragment(script).trim_end(), script);
    }
}

#[test]
fn test_1357_a_set_with_a_caret_that_cannot_be_rewritten_is_refused() {
    for (script, reason) in [
        ("ls [^a]*", "the file names `[^a]*`"),
        ("ls x[^\"$x\"]", "the file names `x[^\"$x\"]`"),
        ("ls [\\\n^a]*", "the file names `[^a]*`"),
        ("rm -f \"$d\"/[^.]*.o", "the file names `\"$d\"/[^.]*.o`"),
        ("sed s/[^a-z]//g f", "the file names `s/[^a-z]//g`"),
        ("[ -e [^a]* ]", "the file names `[^a]*`"),
        ("for f in a [^a]*; do :; done", "the file names `[^a]*`"),
        ("f() { :; }\nf [^a]*", "the file names `[^a]*`"),
        ("p='[^a]'\ncase b in $p) : ;; esac", "`$p` as a pattern"),
        ("p=[^a]\n[[ b == x$p ]]", "`$p` as a pattern"),
        ("p=${1:-[^a]}\ncase b in $p) : ;; esac", "`$p` as a pattern"),
        ("p=\"${1:-[^a]}\"\nx=${1#$p}", "`$p` as a pattern"),
        ("p='[^a]'\nq=\"$p*\"\nx=${1#$q}", "`$q` as a pattern"),
        ("for p in x '[^a]'; do x=${1#$p}; done", "`$p` as a pattern"),
        (
            "case b in ${p:-[^a]}) : ;; esac",
            "`${p:-[^a]}` as a pattern",
        ),
        ("p='[^a]*'\nfor f in $p; do :; done", "`$p` as a pattern"),
    ] {
        let refusal = refusal(script);
        assert!(refusal.contains(reason), "{script}: {refusal}");
    }
}

#[test]
fn test_1357_a_script_for_sh_keeps_a_set_with_a_caret() {
    let script = "#!/bin/sh\np='[^a]'\ncase \"$x\" in [^a]|$p) ls [^a]* ;; esac\n\
                  x=\"${x%%[^0-9]*}\"\nfor f in [^a]* $p; do :; done\n";
    assert_eq!(purify_source(script).unwrap().code, script);
}

#[test]
fn test_1357_a_set_can_go_on_through_quotes_and_variables() {
    for (script, expected) in [
        (
            "if [[ a == [\"$x\"] ]]; then :; fi",
            "if case a in [\"$x\"]) true ;; *) false ;; esac; then :; fi",
        ),
        (
            "if [[ a != x['a-z'$y] ]]; then :; fi",
            "if case a in x['a-z'$y]) false ;; *) true ;; esac; then :; fi",
        ),
        // Not a set
        (
            "if [[ a == [\"$x\" ]]; then :; fi",
            "if [ a = '['\"$x\" ]; then :; fi",
        ),
    ] {
        assert_eq!(fragment(script).trim_end(), expected, "{script}");
    }
    for (script, reason) in [
        ("echo -n [\"$x\"]", "in an `echo` with options"),
        ("echo 'a\\tb' a[\"$x\"]", "in an `echo` with options"),
        (": >[\"$x\"]", "the pattern `[\"$x\"]` as a file name"),
    ] {
        let refusal = refusal(script);
        assert!(refusal.contains(reason), "{script}: {refusal}");
    }
}

/// Each quote and each bracket of a long word is one more place to look for a set.
#[test]
fn test_1357_a_long_word_with_many_sets_stays_as_written() {
    for piece in ["[:", "[\"a\"'b'$x[:", "[[:x:]", "[\\a"] {
        let word = piece.repeat(20_000);
        let script = format!("case a in {word}]) : ;; esac");
        assert!(fragment(&script).trim_end() == script, "{piece}");
    }
}

/// The lines of a long script are counted once, and still right at its end.
#[test]
fn test_1357_a_long_script_names_its_last_lines() {
    let script = "if [[ a == \"$b\" ]]; then echo $x; fi\ncat <<< \"$x\"\n".repeat(10_000);
    let purified = purify_source(&format!("#!/bin/bash\n{script}")).expect("purified");
    assert_eq!(purified.changes.len(), 20_001);
    assert_eq!(purified.changes[20_000].line, 20_001);
    assert_eq!(purified.warnings.last().map(|w| w.line), Some(20_000));
}

/// How much more CPU time `big` takes than `small`, each at its best of two runs. The
/// clock on the wall would also count the other work of the machine.
#[cfg(target_os = "linux")]
fn times_as_long(small: &str, big: &str) -> f64 {
    let used = || {
        let stat = std::fs::read_to_string("/proc/thread-self/schedstat").expect("schedstat");
        let on_cpu = stat.split(' ').next().map(str::parse::<f64>);
        on_cpu.expect("a first field").expect("nanoseconds")
    };
    let best = |script: &str| {
        let run = |_| {
            let before = used();
            purify_source(script).expect("purified");
            used() - before
        };
        (0..2).map(run).fold(f64::INFINITY, f64::min)
    };
    let small = best(small);
    best(big) / small
}

/// A script of eight times the length takes about eight times as long. It would be up to
/// 64 times if each change, reason, warning, quote or bracket read the script again.
#[cfg(target_os = "linux")]
#[test]
fn test_1361_the_time_grows_with_the_length_of_the_script() {
    for (start, piece, end, count) in [
        ("", "if [[ a == \"$b\" ]]; then echo $x; fi\n", "", 20_000),
        ("", "cat <<< \"$x\"\n", "", 8_000),
        ("", "f() { local a=$1; echo $a; }\n", "", 4_000),
        ("", "cat <<E\n$x\nE\n", "", 8_000),
        ("", "x=`echo $y`\n", "", 4_000),
        ("ls", " $x", "\n", 20_000),
        ("case a in ", "[:", "]) : ;; esac\n", 20_000),
        ("case a in ", "[\"a\"'b'$x[:", "]) : ;; esac\n", 20_000),
        ("case a in ", "[[:x:]", "]) : ;; esac\n", 20_000),
        ("case a in ", "[\\a", "]) : ;; esac\n", 20_000),
    ] {
        let script = |count: usize| format!("#!/bin/bash\n{start}{}{end}", piece.repeat(count));
        let ratio = times_as_long(&script(count / 8), &script(count));
        println!("{piece:?}: {ratio:.1}");
        assert!(ratio < 16.0, "{piece}: {ratio:.1} times as long");
    }
}

/// bash reads the subscript of an assignment to its `]`. sh would run `a[i`.
#[test]
fn test_1357_an_array_assignment_with_a_blank_is_refused() {
    for script in [
        "a[i + 1]=x",
        "a[ 1 ]+=x",
        "a[\"x y\"]=1 ls",
        "a['x ]']=1",
        "a[x\\ y]=1",
        "a[${b[1]} + 1]=1",
        "x=1 a[1\n]=1",
    ] {
        let refusal = refusal(script);
        assert!(refusal.contains("the array `a["), "{script}: {refusal}");
    }
    for (script, reason) in [
        ("a[1 b", "a `[` after a name has no `]`"),
        ("x[ 1 ]", "a command name with a blank"),
        (
            "if [[ a ]] then :; fi",
            "expected `;` or a new line before `then`",
        ),
        ("{ ((1)) }", "expected `;` or a new line before `}`"),
        ("(a) b", "expected `;` or a new line before `b`"),
    ] {
        let refusal = refusal(script);
        assert!(refusal.contains(reason), "{script}: {refusal}");
    }
    // An argument is split at its blanks, and `a[bc]` is a name with a wildcard
    let same = "echo a[i + 1]=x\na[bc]d 1";
    assert_eq!(fragment(same).trim_end(), same);
}

/// What a script file prints under `shell`
fn output_of_file(shell: &str, code: &str) -> String {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("script.sh");
    std::fs::write(&file, code).expect("a script");
    let mut command = assert_cmd::Command::new(shell);
    let output = command.arg(&file).output().expect("output");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The comment that `purify` adds for shellcheck moved the lines of such a script.
#[test]
fn test_1357_a_script_that_prints_its_own_header() {
    let header = "#!/bin/bash\n# usage: tool FILE\n#   FILE  what to read\nshow() { local text=$1; echo \"$text\"; }\n";
    let readers = [
        "sed -n '2,3p' \"$0\"",
        "head -n 3 \"${BASH_SOURCE[0]}\" | tail -n 2",
        "while read -r line; do echo \"$line\"; done < \"$0\" | grep -c '^# '",
        "awk 'NR == 2' \"${0}\"",
        "grep '^#  ' $0",
        "usage=`sed -n '2,3p' \"$0\"`; show \"$usage\"",
        "trap 'sed -n 2,3p \"$0\"' EXIT",
    ];
    for reader in readers {
        let script = format!("{header}{reader}\nshow end\n");
        let purified = purify_source(&script).expect(reader);
        assert!(!purified.code.contains("shellcheck"), "{reader}");
        let moved = |w: &Warning| w.message.contains("other line numbers");
        assert!(!purified.warnings.iter().any(moved), "{reader}");
        let expected = output_of_file("bash", &script);
        assert_eq!(output_of_file("sh", &purified.code), expected, "{reader}");
    }
}

/// The comment stands after the header, so the header keeps its line numbers.
#[test]
fn test_1357_the_comment_for_shellcheck_stands_after_the_header() {
    let script =
        "#!/bin/bash\n# é: tool FILE\n#   FILE  what to read\n\nf() { local a=$1; }\nf 1\n\
                  self=$0; sed -n '2,3p' \"$self\"\n";
    let purified = purify_source(script).expect("purified");
    let start =
        "#!/bin/sh\n# é: tool FILE\n#   FILE  what to read\n\n# shellcheck disable=SC3043\nf() {";
    assert!(purified.code.starts_with(start), "{}", purified.code);
    let expected = output_of_file("bash", script);
    assert_eq!(output_of_file("sh", &purified.code), expected);
    let no_header = purify_source("f() { local a=1; }\n").expect("purified");
    let expected = "#!/bin/sh\n# shellcheck disable=SC3043\nf() { local a=1; }\n";
    assert_eq!(no_header.code, expected);
}

#[test]
fn test_1357_a_script_that_reads_its_moved_lines_gets_a_warning() {
    let warnings = |script: &str| purify_source(script).expect(script).warnings;
    // The here-document takes two lines more than `<<<`, and `#!/bin/sh` is a new line
    let moved = [
        "#!/bin/bash\n# usage\ncat <<< a\ntail -n 1 \"$0\"\n",
        "# usage\ncat < \"$0\"\n",
    ];
    for script in moved {
        let found = warnings(script);
        let named = found
            .iter()
            .filter(|w| w.message.contains("other line numbers"));
        assert_eq!(named.count(), 1, "{script}: {found:?}");
    }
    let same = "#!/bin/bash\n# usage\ncat <<< a\nbasename \"$0\"\necho \"$0\"\n";
    assert!(warnings(same).is_empty());
}
