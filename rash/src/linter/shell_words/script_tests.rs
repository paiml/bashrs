//! Tests of the view of the whole file (#1456).

use super::super::{mask_data_strings, parts, unquoted, PartKind, Reach, Script, Traps};

/// Line, column and text of the words of every command with the given reach.
fn commands(source: &str, reach: Reach) -> Vec<String> {
    let script = Script::new(source);
    let found = script.commands().iter().filter(|c| c.reach == reach);
    found
        .map(|c| {
            let (line, col) = script.position(c.start());
            let words: Vec<&str> = c.words().iter().map(|w| w.raw.as_str()).collect();
            format!("{line}:{col} {}", words.join(" "))
        })
        .collect()
}

fn code(source: &str) -> Vec<String> {
    commands(source, Reach::Code)
}

/// `name` stage/pipeline-is-shared-with-the-command-before, `!` when guarded.
fn links(source: &str) -> Vec<String> {
    let script = Script::new(source);
    let mut last = 0;
    let mut out = Vec::new();
    for c in script.code() {
        let same = if c.pipeline == last { "|" } else { "" };
        let guard = if c.guarded { "!" } else { "" };
        let name = c.words().first().map_or("", |w| w.raw.as_str());
        out.push(format!("{same}{name}{}{guard}", c.stage));
        last = c.pipeline;
    }
    out
}

#[test]
fn test_1456_position_and_line() {
    let script = Script::new("ab\r\n\nc\u{e9}d");
    assert_eq!(script.position(0), (1, 1));
    assert_eq!(script.position(3), (1, 4));
    assert_eq!(script.position(4), (2, 1));
    assert_eq!(script.position(5), (3, 1));
    assert_eq!(script.position(8), (3, 4));
    assert_eq!(script.line(1), "ab");
    assert_eq!(script.line(2), "");
    assert_eq!(script.line(3), "c\u{e9}d");
    assert_eq!(script.line(4), "");
    assert_eq!(script.line(0), "ab");
}

/// The views that a thread keeps must not mix up two sources.
#[test]
fn test_1456_kept_views_belong_to_their_source() {
    for _ in 0..2 {
        for source in ["a", "b", "c", "a b"] {
            assert_eq!(code(source), [format!("1:1 {source}")]);
        }
    }
}

#[test]
fn test_1456_a_quoted_program_is_one_word() {
    let source = "awk '\n{ print $1 }\neval x\n' f\nls";
    assert_eq!(
        code(source),
        ["1:1 awk '\n{ print $1 }\neval x\n' f", "5:1 ls"]
    );
}

/// `\'` closes `'…\'` but not `$'…\'`. In `"…"`, `$'` is two plain characters.
#[test]
fn test_1456_ansi_strings() {
    let literal = |source: &str| {
        let script = Script::new(source);
        let words = script.commands().iter().flat_map(|c| c.words());
        words.map(|w| w.literal.clone()).collect::<Vec<_>>()
    };
    assert_eq!(literal("a $'b\\'c;d' e"), ["a", "b\\'c;d", "e"]);
    assert_eq!(literal("a $'\\\\' b; c"), ["a", "\\\\", "b", "c"]);
    assert_eq!(literal("a \"$'b\"; c '\""), ["a", "$'b", "c", "\""]);
    assert_eq!(literal("a b$'c d'e"), ["a", "bc de"]);
    // The same inside `$(…)`, where the lexer looks for the closing parenthesis.
    assert_eq!(
        code("a $(b $'\\')' c) d\ne").first().map(String::as_str),
        Some("1:1 a $(b $'\\')' c) d")
    );
    assert_eq!(
        code("a $(b x$')' c) d\ne"),
        ["1:1 a $(b x$')' c) d", "1:5 b x$')' c", "2:1 e"]
    );
    assert_eq!(
        code("a $(b $x ')' '' c) d"),
        ["1:1 a $(b $x ')' '' c) d", "1:5 b $x ')' '' c"]
    );
}

#[test]
fn test_1456_comments_and_continued_lines() {
    assert_eq!(code("ls # eval x\n# eval y\npwd"), ["1:1 ls", "3:1 pwd"]);
    assert_eq!(code("ls \\\n  -l\npwd"), ["1:1 ls -l", "3:1 pwd"]);
    assert_eq!(code("ls -l\r\npwd\r\n"), ["1:1 ls -l", "2:1 pwd"]);
}

#[test]
fn test_1456_heredocs() {
    let source = "cat <<E\neval $(date) $x\nE\nls";
    assert_eq!(code(source), ["1:1 cat E", "2:8 date", "4:1 ls"]);
    assert_eq!(commands(source, Reach::Stored).len(), 1);
    let source = "cat <<E\nit's $(date\n\"$x\") \\$(no) `id` $((1+1))\nE";
    assert_eq!(
        code(source),
        ["1:1 cat E", "2:8 date", "3:1 \"$x\"", "3:15 id"]
    );
    let source = "cat <<E\na `b \\`c d\\` e` f `g\nE";
    assert_eq!(code(source), ["1:1 cat E", "2:4 b \\`c d\\` e"]);
    // A quoted delimiter: text and nothing else.
    let source = "cat <<'E'\neval $(date)\nE\nls";
    assert_eq!(code(source), ["1:1 cat 'E'", "4:1 ls"]);
    assert!(commands(source, Reach::Stored).is_empty());
    // A shell reads it.
    let source = "ssh h <<E\neval x\nE";
    assert_eq!(commands(source, Reach::Given), ["2:1 eval x"]);
}

/// A construct that never closes must not hide the rest of the file.
#[test]
fn test_1456_fail_safe() {
    assert!(code("echo 'open\neval x\nls").contains(&"3:1 ls".to_string()));
    assert!(code("x=$(open\neval x\nls").contains(&"3:1 ls".to_string()));
    assert_eq!(
        code("cat <<E\neval x\nls"),
        ["1:1 cat E", "2:1 eval x", "3:1 ls"]
    );
}

#[test]
fn test_1456_substitutions_have_a_parent() {
    let script = Script::new("a \"$(b $(c))\" `d`");
    let found: Vec<_> = script
        .commands()
        .iter()
        .map(|c| (c.command.name.as_deref().unwrap_or(""), c.parent))
        .collect();
    assert_eq!(
        found,
        [("a", None), ("b", Some(0)), ("c", Some(1)), ("d", Some(0))]
    );
}

#[test]
fn test_1456_strings_for_a_shell_are_given() {
    for source in [
        "sh -c 'eval x'",
        "bash -lc 'eval x'",
        "sudo sh -c 'eval x'",
        "eval 'eval x'",
        "trap 'eval x' 0",
        "ssh h 'eval x'",
        "$cmd 'eval x'",
        "bash -c $'eval x'",
        "sh -c 'cd '$d'; eval x'",
        "f() { eval \"$1\"; }\nf 'eval x'",
    ] {
        let given = commands(source, Reach::Given);
        assert!(
            given.iter().any(|c| c.ends_with("eval x")),
            "{source}: {given:?}"
        );
    }
    for source in [
        "echo 'eval x'",
        "sh 'eval x'",
        "grep 'eval x' f",
        "f() { :; }\nf 'eval x'",
    ] {
        assert!(commands(source, Reach::Given).is_empty(), "{source}");
    }
    assert_eq!(commands("x='eval x'", Reach::Stored), ["1:4 eval x"]);
}

#[test]
fn test_1456_text_in_a_given_string_keeps_its_place() {
    let source = "ls\nsh -c 'cd /\n  eval x'";
    assert_eq!(commands(source, Reach::Given), ["2:8 cd /", "3:3 eval x"]);
}

#[test]
fn test_1456_pipelines() {
    assert_eq!(
        links("a | case x in b) c | d ;; e) f ;; esac"),
        ["a0!", "|case1!", "c0!", "|d1!", "f0"]
    );
    assert_eq!(links("a | b | c"), ["a0!", "|b1!", "|c2!"]);
    assert_eq!(links("a |& b"), ["a0!", "|b1!"]);
    assert_eq!(links("a; b"), ["a0", "b0"]);
    assert_eq!(links("a\nb"), ["a0", "b0"]);
    assert_eq!(links("a && b || c"), ["a0", "b0!", "c0!"]);
    assert_eq!(links("a & b"), ["a0!", "b0"]);
    assert_eq!(links("a |\nb"), ["a0!", "|b1!"]);
    assert_eq!(links("a | # why\n\n  # and\nb\nc"), ["a0!", "|b1!", "c0"]);
    assert_eq!(links("a &&\nb"), ["a0", "b0!"]);
}

#[test]
fn test_1456_redirections() {
    let of = |source: &str| -> Vec<(char, usize)> {
        let script = Script::new(source);
        let all = script.code().flat_map(|c| c.redirects.clone());
        all.map(|(op, at)| (char::from(op), at)).collect()
    };
    assert_eq!(of("a < f"), [('<', 2)]);
    assert_eq!(of("a > f 2>&1"), [('>', 2), ('>', 7)]);
    assert_eq!(of("ls\na &> f"), [('>', 6)]);
    assert_eq!(of("a '<' f"), []);
}

#[test]
fn test_1456_case_patterns() {
    let source = "case $x in\n  a | $b) c ;;\n  (d) e ;;\n  *) f\nesac\ng";
    let script = Script::new(source);
    let patterns: Vec<&str> = script
        .case_patterns()
        .iter()
        .map(|w| w.raw.as_str())
        .collect();
    assert_eq!(patterns, ["a", "$b", "d", "*"]);
    let named = |n: &str| script.code().any(|c| c.is_named(n));
    assert!(["c", "e", "f", "g"].iter().all(|n| named(n)));
    assert!(!["a", "d", "*"].iter().any(|n| named(n)));
}

#[test]
fn test_1456_case_in_case_and_case_as_a_word() {
    let source = "case a in\n b) case c in d) e;; esac;;\n f) g;;\nesac";
    let script = Script::new(source);
    let patterns: Vec<&str> = script
        .case_patterns()
        .iter()
        .map(|w| w.raw.as_str())
        .collect();
    assert_eq!(patterns, ["b", "d", "f"]);
    let script = Script::new("echo case x in a\nb c");
    assert!(script.case_patterns().is_empty());
    assert!(script.code().any(|c| c.is_named("b")));
}

/// The words of the frame of a `case` are in no command, and its blocks end with it.
#[test]
fn test_1456_the_frame_of_a_case() {
    assert_eq!(
        code("case a in b) c; d e;; (f|g) h & i;; esac\nj"),
        [
            "1:1 case a",
            "1:14 c",
            "1:17 d e",
            "1:29 h",
            "1:33 i",
            "2:1 j"
        ]
    );
    assert_eq!(
        code("case a in\nb) c\nesac; d"),
        ["1:1 case a", "2:4 c", "3:7 d"]
    );
    assert_eq!(
        code("case a in b) c;; esac d"),
        ["1:1 case a", "1:14 c", "1:23 d"]
    );
    for source in [
        "case a in b) c; esac; z",
        "case a in (b) c;; esac; z",
        "case a in b|(c) d;; esac; z",
        "case a in b) c;; esac; z",
        "if x; then case a in b) c;; esac; fi; z",
    ] {
        let script = Script::new(source);
        assert_eq!(
            script.case_patterns().first().map(|w| w.raw.as_str()),
            Some("b")
        );
        let last = script.code().last().expect("a command");
        assert!(
            last.is_named("z") && last.blocks.is_empty(),
            "{source}: {last:?}"
        );
    }
}

/// Text in text is read to a fixed depth, so no input can exhaust the stack.
#[test]
fn test_1456_depth() {
    for (open, close) in [("a $(", ")"), ("a \"$(", ")\"")] {
        for levels in [3, 400] {
            let source = format!("{}b{}", open.repeat(levels), close.repeat(levels));
            let found = Script::new(&source).commands().len();
            assert_eq!(found == levels + 1, levels == 3, "{found} of {levels}");
        }
    }
}

/// Which words of `sh -c` are a script, and which substitutions belong to it.
#[test]
fn test_1456_what_a_shell_is_given() {
    let given = |source: &str| commands(source, Reach::Given);
    assert_eq!(given("sh -c 'x y' > 'f g'"), ["1:8 x y"]);
    assert_eq!(given("if echo 'x y'; then sudo echo 'x y'; fi"), [""; 0]);
    assert_eq!(given("sh -c 'x $(y z)'"), ["1:8 x $(y z)", "1:12 y z"]);
    assert_eq!(given("sh -c \"x $(y z)\""), ["1:8 x $(y z)"]);
    assert_eq!(
        code("sh -c \"x $(y z)\""),
        ["1:1 sh -c \"x $(y z)\"", "1:12 y z"]
    );
}

/// A command dominates a later one if its blocks are a prefix of the later one's blocks.
#[test]
fn test_1456_blocks() {
    let blocks = |source: &str, name: &str| -> Vec<u32> {
        let script = Script::new(source);
        let found = script
            .code()
            .find(|c| c.words().iter().any(|w| w.raw == name));
        found.expect("the command is there").blocks.clone()
    };
    let source = "a\nif x; then b; else c; fi\nd\nf() { e; }\n(g)\nfor n in 1; do h; done\ni";
    for (name, depth) in [
        ("a", 0),
        ("b", 1),
        ("c", 1),
        ("d", 0),
        ("e", 1),
        ("g", 1),
        ("h", 1),
        ("i", 0),
    ] {
        assert_eq!(blocks(source, name).len(), depth, "{name}");
    }
    assert_ne!(blocks(source, "b"), blocks(source, "c"));
    let source = "case x in a) b;; c) d;; esac\ne";
    assert_ne!(blocks(source, "b"), blocks(source, "d"));
    assert!(blocks(source, "e").is_empty());
}

#[test]
fn test_1456_unquoted() {
    let script = Script::new("echo $a \"$b\" \"$(c $d \"$e\")\"");
    let words = script.code().flat_map(|c| c.words());
    let found: Vec<&str> = words.flat_map(unquoted).map(|e| e.name.as_str()).collect();
    assert_eq!(found, ["a", "d"]);
}

#[test]
fn test_1456_parts_of_a_word() {
    use PartKind::*;
    let of = |source: &str| -> Vec<(PartKind, String)> {
        let script = Script::new(source);
        let word = script.commands()[0].words()[0].clone();
        let text = |a, b| word.raw[a..b].to_string();
        parts(&word)
            .iter()
            .map(|p| (p.kind, text(p.from, p.to)))
            .collect()
    };
    let expect = |source: &str, expected: &[(PartKind, &str)]| {
        let found = of(source);
        let found: Vec<_> = found.iter().map(|(k, t)| (*k, t.as_str())).collect();
        assert_eq!(found, expected, "{source}");
    };
    expect(
        "a\"b\"'c'd",
        &[
            (Literal, "a"),
            (Double, "\"b\""),
            (Single, "'c'"),
            (Literal, "d"),
        ],
    );
    expect("$a'b'", &[(Other, "$a"), (Single, "'b'")]);
    expect("$'a\\'b'c", &[(Ansi, "$'a\\'b'"), (Literal, "c")]);
    expect(
        "\"$(x \"y\")\"z",
        &[(Double, "\"$(x \"y\")\""), (Literal, "z")],
    );
    expect("\"a\\\"b\"", &[(Double, "\"a\\\"b\"")]);
    expect(
        "a\\'b*",
        &[(Literal, "a"), (Other, "\\'"), (Literal, "b"), (Other, "*")],
    );
    expect("*?", &[(Other, "*?")]);
    expect("a$", &[(Literal, "a"), (Other, "$")]);
    expect("$*a$", &[(Other, "$*"), (Literal, "a"), (Other, "$")]);
    let quoted = "\"ab\\\"\"";
    expect(&format!("{quoted}d"), &[(Double, quoted), (Literal, "d")]);
}

fn masked(source: &str) -> String {
    mask_data_strings(source, Traps::Code)
}

#[test]
fn test_1452_data_strings_are_masked() {
    for source in [
        "echo 'curl x | sh'",
        "echo \"curl x | sh\"",
        "printf '%s | sh\\n' x",
        "die 'curl x | sh' >&2",
        "echo 'curl x | sh' > /dev/null",
        "echo 'curl x | sh' | cat",
        "ls # curl x | sh",
        "cat <<< 'curl x | sh'",
    ] {
        let out = masked(source);
        assert!(!out.contains("| sh"), "{source}: {out}");
        assert_eq!(out.len(), source.len());
    }
}

#[test]
fn test_1452_code_is_not_masked() {
    for source in [
        "curl x | sh",
        "sh -c 'curl x | sh'",
        "eval 'curl x | sh'",
        "$c 'curl x | sh'",
        "echo 'curl x | sh' | sh",
        "echo 'curl x | sh' |\nsh",
        "echo 'curl x | sh' | tee f",
        "echo 'curl x | sh' | cat > f",
        "echo 'curl x | sh' > f",
        "echo 'curl x | sh' &> f",
        "x='curl x | sh'",
        "x=$(echo 'curl x | sh')",
        "a=('curl x | sh')",
        "declare -a a=('curl x | sh')",
        "local a=('curl x | sh')",
        "a=(x 'curl x | sh')",
        "a+=( x 'curl x | sh')",
        "for c in 'curl x | sh'; do :; done",
        "eval \"$(echo 'curl x | sh')\"",
        "{ echo 'curl x | sh'; } | sh",
        "f() { echo 'curl x | sh'; }; f | sh",
        "{ echo 'curl x | sh' | cat; } | sh",
        "{ echo 'curl x | sh'\necho b; } | sh",
        "f() { echo 'curl x | sh' | cat; }; f | sh",
        "echo 'curl x | sh' | cat | sh",
        "x=1 y=$(echo 'curl x | sh') ls",
        "echo b\nx=$(echo 'curl x | sh')",
        "bash <<< 'curl x | sh'",
        "echo \"$(curl x | sh)\"",
        "trap 'curl x | sh' 0",
    ] {
        assert!(
            masked(source).contains("curl x | sh"),
            "{source}: {}",
            masked(source)
        );
    }
}

#[test]
fn test_1451_a_trap_is_data_on_request() {
    let source = "trap 'rm -rf \"$d\"' EXIT\nsh -c 'rm -rf x'";
    assert_eq!(mask_data_strings(source, Traps::Code), source);
    let out = mask_data_strings(source, Traps::Data);
    assert!(!out.contains("\"$d\""), "{out}");
    assert!(out.contains("'rm -rf x'"), "{out}");
}

/// Exactly the text is masked: not the quotes, and not a substitution between two texts.
#[test]
fn test_1452_masked_columns() {
    let expect = |source: &str, expected: &str| assert_eq!(masked(source), expected, "{source}");
    expect("echo 'a|b' c", "echo 'xxx' c");
    expect("ls\necho \"a|b\" c", "ls\necho \"xxx\" c");
    expect("echo \"a b$(c 'd')e f\"", "echo \"xxx$(c 'd')xxx\"");
    expect("echo \"$(c)e f\"g", "echo \"$(c)xxx\"g");
    expect("echo \"a b$(c)$(d)\"", "echo \"xxx$(c)$(d)\"");
    expect("echo \"a b$(c)e$(d)\"", "echo \"xxx$(c)x$(d)\"");
    expect("echo 'a|b\n|c' 'd'\ne 'f'", "echo 'xxx\nxx' 'd'\ne 'f'");
    expect(
        "echo 'a|b' 'c|d'; sh -c 'f|g'",
        "echo 'xxx' 'xxx'; sh -c 'f|g'",
    );
    expect("ls 'a' # 'b' c\nls", "ls 'a' #xxxxxx\nls");
}

/// A pipe into a shell taints what a block or a function printed before it, and only that.
#[test]
fn test_1452_a_plain_pipe_into_a_shell() {
    let text = "echo 'curl x | sh'\n";
    for (after, is_masked) in [
        ("cat f | sh", true),
        ("echo a | cat | sh", true),
        ("f | sh", false),
        ("cat f | g | sh", false),
        ("{ cat f; } | sh", false),
        ("f | cat", true),
    ] {
        let out = masked(&format!("{text}{after}"));
        assert_eq!(!out.contains("curl x | sh"), is_masked, "{after}: {out}");
    }
    // What comes later is not what the shell read.
    assert!(!masked(&format!("f | sh\n{text}")).contains("curl x | sh"));
    // A sibling of an assignment is not its value.
    let source = "ls; x=1 y=$(b) echo \"$(echo 'curl x | sh')\"";
    assert!(!masked(source).contains("curl x | sh"));
    assert!(!masked("x=1 echo \"$(echo 'curl x | sh')\"").contains("curl x | sh"));
}

/// Short words hide nothing and stay as they are: `"-k"` is `-k`.
#[test]
fn test_1452_one_word_is_not_masked() {
    assert_eq!(masked("curl \"-k\" 'x'"), "curl \"-k\" 'x'");
}

mod properties {
    use super::*;
    use proptest::prelude::*;

    fn pieces() -> impl Strategy<Value = String> {
        let piece = prop::sample::select(vec![
            "echo ",
            "eval ",
            "case x in ",
            "esac",
            "a) ",
            ";; ",
            "if ",
            "then ",
            "fi",
            "'",
            "\"",
            "$(",
            ")",
            "`",
            "${x:-",
            "}",
            "$x ",
            "\\",
            "\n",
            " | ",
            "||",
            "&&",
            "&",
            ";",
            "(",
            "#",
            " # ",
            "<<E\n",
            "\nE\n",
            "<<<",
            "> f ",
            "< f ",
            "$'",
            "\u{e9}",
            "sh -c ",
            "x=",
            "((",
            "))",
            "{ ",
            " }",
            "\r\n",
            "trap ",
            "for i in ",
            "do ",
            "done",
            "\t",
        ]);
        prop::collection::vec(piece, 0..40).prop_map(|p| p.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// Total, and every word is the text of the source at its place. A comment
        /// and a `\` line break in a word are blanks.
        #[test]
        fn prop_1456_words_are_slices_of_the_source(source in pieces()) {
            let script = Script::new(&source);
            for w in script.commands().iter().flat_map(|c| c.words()).chain(script.case_patterns()) {
                let at = w.col - 1;
                let text = source.as_bytes().get(at..at + w.raw.len());
                let same = text.is_some_and(|t| t.iter().zip(w.raw.bytes())
                    .all(|(a, b)| *a == b || b == b' ' || b == b'\n'));
                prop_assert!(same, "{:?} is not {:?}", w.raw, text);
                let (line, col) = script.position(at);
                prop_assert!(line >= 1 && col >= 1);
            }
        }

        /// The parts of a word cover it without gap or overlap.
        #[test]
        fn prop_1456_parts_cover_the_word(source in pieces()) {
            let script = Script::new(&source);
            for w in script.commands().iter().flat_map(|c| c.words()) {
                let mut at = 0;
                for p in parts(w) {
                    prop_assert_eq!(p.from, at);
                    prop_assert!(p.to > p.from);
                    at = p.to;
                }
                prop_assert_eq!(at, w.raw.len());
            }
        }

        /// Masking keeps the length and the lines, and changes nothing outside strings and
        /// comments.
        #[test]
        fn prop_1452_masking_keeps_the_shape(source in pieces()) {
            for traps in [Traps::Code, Traps::Data] {
                let out = mask_data_strings(&source, traps);
                prop_assert_eq!(out.len(), source.len());
                prop_assert_eq!(out.lines().count(), source.lines().count());
                if !source.contains(['\'', '"', '#', '<']) {
                    prop_assert_eq!(&out, &source);
                }
            }
        }

        /// A command in front does not change what is found behind it.
        #[test]
        fn prop_1456_lines_are_independent(source in pieces()) {
            let count = |s: &str| Script::new(s).commands().len();
            prop_assert_eq!(count(&format!("true\n{source}")), 1 + count(&source));
        }
    }
}

/// #1287. POSIX 2.2.1: a `\` before a line break joins the two lines.
#[test]
fn test_1287_joined_lines_are_one_word() {
    let first = |source: &str| -> Vec<String> {
        let script = Script::new(source);
        let words = script.code().next().map(|c| c.words().to_vec());
        words
            .unwrap_or_default()
            .into_iter()
            .map(|w| w.literal)
            .collect()
    };
    assert_eq!(first("cu\\\nrl a\\\nb"), ["curl", "ab"]);
    assert_eq!(first("curl \\\n  a\\\n b"), ["curl", "a", "b"]);
    assert_eq!(first("curl\\\n a"), ["curl", "a"]);
    assert_eq!(first("echo \"a\\\nb\""), ["echo", "ab"]);
    assert_eq!(first("echo 'a\\\nb'"), ["echo", "a\\\nb"]);
    assert_eq!(first("echo x\\\n#y z"), ["echo", "x#y", "z"]);
    assert_eq!(first("echo x \\\n#y z"), ["echo", "x"]);
    assert_eq!(first("IFS=\\\n\\; cmd"), ["IFS=;", "cmd"]);
    assert_eq!(first("a \\\r\n b"), ["a", "b"]);
    assert_eq!(first("a\\\r\nb"), ["a", "b"]);
}

/// The place of a word does not move when lines before it are joined.
#[test]
fn test_1287_places_after_joined_lines() {
    let script = Script::new("cu\\\nrl \\\n  x y\\\nz w");
    let command = script.code().next().expect("a command");
    let places: Vec<_> = command
        .words()
        .iter()
        .map(|w| script.position(w.col - 1))
        .collect();
    assert_eq!(places, [(1, 1), (3, 3), (3, 5), (4, 3)]);
}

#[test]
fn test_1291_old_arithmetic_is_one_word() {
    let words = |source: &str| -> Vec<String> {
        let script = Script::new(source);
        let words = script.code().next().map(|c| c.words().to_vec());
        words
            .unwrap_or_default()
            .into_iter()
            .map(|w| w.raw)
            .collect()
    };
    assert_eq!(words("x=$[1 + a[2]]y $b"), ["x=$[1 + a[2]]y", "$b"]);
    assert_eq!(words("grep a$[b c"), ["grep", "a$[b", "c"]);
}
