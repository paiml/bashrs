use super::*;
use crate::make_parser::generators::{
    generate_purified_makefile_with_options, MakefileGeneratorOptions,
};
use crate::make_parser::{generate_purified_makefile, parse_makefile};
use proptest::prelude::*;

fn written(source: &str) -> String {
    generate_purified_makefile(&parse_makefile(source).expect("a Makefile"))
}

fn lost(source: &str) -> Option<usize> {
    first_lost_line(source, &written(source)).map(|line| line.number)
}

/// Each source has everything that the parser knows. Blanks, comments and the place of `.PHONY` do not count.
#[test]
fn test_1430_lines_that_are_carried_over() {
    let kept = [
        "",
        "# only a comment\n",
        "V := a\nW=b\nX ?= c  d\nY += e\nZ != date\n",
        "all: V := x\nall:\n\t@echo $(V)\n",
        "a b :  c   d\n\techo 1\n\n\techo 2\n",
        "a:b\nb:\n\t# in the recipe\n\ttrue\n",
        ".PHONY: a b\na: b\n\ttrue\nb:\n\ttrue\n",
        "%.o: %.c\n\t$(CC) -c $< -o $@\n",
        "-include a.mk b.mk\nsinclude c.mk\ninclude d.mk\n",
        "ifeq ($(A), 1)\nV := a\nelse\nV := b\nendif\n",
        "ifdef A\n  V := a\nendif\nifndef B\nB := 1\nendif\n",
        "V := a \\\n     b\nall: a \\\n  b\n\techo a; \\\n\techo b && \\\n\t  echo c\n",
        "all: ; @echo one line\n",
        "V := $(shell a:b=c)\n",
        "all:\n\techo 'a: b' \"c = d\"\n",
    ];
    for source in kept {
        let written = written(source);
        assert_eq!(
            first_lost_line(source, &written),
            None,
            "{source}\n---\n{written}"
        );
    }
}

/// #1430: each of these was left out or changed, and `make purify` said nothing.
#[test]
fn test_1430_lines_that_are_lost_are_named() {
    let lost_lines = [
        ("V := 1\nexport V\nall:\n\ttrue\n", 2),
        ("unexport V\n", 1),
        ("vpath %.c src\nall:\n\ttrue\n", 1),
        ("all:\n\ttrue\nclean::\n\ttrue\n", 3),
        ("define HELP\nfirst\n\tsecond\nendef\n", 1),
        ("$(error stop)\n", 1),
        (
            "ifeq ($(A),1)\nV := 1\nelse ifeq ($(A),2)\nV := 2\nendif\n",
            3,
        ),
        ("all:\n\techo 1\n# between\n\techo 2\n", 4),
        ("all:\n\techo 1\nifdef A\n\techo 2\nendif\n\techo 3\n", 4),
        ("V ::= 1\n", 1),
        ("a:\n\techo b\\ \n\techo c\n", 2),
        ("a: ; echo 'b  c'\n", 1),
        ("a\\:b: c\n", 1),
        ("\techo \"a: b\"\nall:\n", 1),
        ("\tV W = x\nall:\n", 1),
        ("\t@echo \"a \\\nd = e:f\n", 1),
        ("all:\n\techo 1\nV := 1\n\techo a: b\n", 4),
        ("ifdef A\nifdef B\nV := 1\nendif\nendif\n", 2),
        ("all:\n\techo 1\n\n\n\techo 2\n", 5),
        ("all: ; echo \"a  b\"\n", 1),
        // The shell runs the second line. In one line it is a part of the comment.
        ("all:\n\t@# one \\\n\techo 2\n", 2),
        ("all:\n\techo 1 # one \\\n\techo 2\n", 2),
        // One word for the shell, and two words after the split is gone.
        ("all:\n\techo a\\\n\tb\n", 2),
        // Not a split: the blank comes after the backslash, or the backslash is escaped.
        ("V := a\\ \nW := b\n", 1),
        ("V := a\\\\\nW := b\n", 1),
    ];
    for (source, line) in lost_lines {
        assert_eq!(
            lost(source),
            Some(line),
            "{source}\n---\n{}",
            written(source)
        );
    }
}

#[test]
fn test_1430_more_lines_or_less_phony_targets_are_a_difference() {
    let line = |number: usize, text: &str| {
        Some(LostLine {
            number,
            text: text.to_string(),
        })
    };
    assert_eq!(first_lost_line("a:\n", "a:\nb:\n"), line(1, "a:"));
    assert_eq!(
        first_lost_line("a:\n.PHONY: a b\n", ".PHONY: b\na:\n"),
        line(2, ".PHONY: a b")
    );
    assert_eq!(first_lost_line("a:\n.PHONY: a\n", ".PHONY: a\na:\n"), None);
    assert_eq!(first_lost_line("a:\n\tb\n", "a:\nb\n"), line(2, "b"));
}

#[test]
fn test_1430_quoted_texts_with_other_blanks_are_found() {
    let changed = |source: &str, skip_consolidation: bool| -> Vec<usize> {
        let ast = parse_makefile(source).expect("a Makefile");
        let options = split_options(None, skip_consolidation);
        let written = generate_purified_makefile_with_options(&ast, &options);
        assert_eq!(
            first_lost_line(source, &written),
            None,
            "{source}\n---\n{written}"
        );
        let lines = changed_texts(source, &written);
        lines.into_iter().map(|line| line.number).collect()
    };
    // Each source, and the lines whose texts change in one line and with the splits.
    let sources: [(&str, &[usize], &[usize]); 10] = [
        ("a:\n\techo \"b \\\n\t  c\"; \\\n\techo d\n", &[2], &[]),
        ("a:\n\techo \"b \\\n\tc\" d   \\\n\t  e\n", &[], &[]),
        ("a:\n\techo \"b   \\\n\tc\"\n", &[2], &[2]),
        ("a:\n\tawk '{ \\\n\t print \\\n\t}' f\n\techo\n", &[2], &[]),
        ("a:\n\techo\n\tawk '{ \\\n\t}' f\n", &[3], &[3]),
        ("a:\n\techo \"it's\" \\\n\t b \\' \\\n\t c\n", &[], &[]),
        ("a:\n\techo \"$$(b \"c \\\n\t d\")\"\n", &[2], &[]),
        (
            "a:\n\techo \"$$(b \\\n\t c `d \\\n\t e` ')' \\\n\t f)\"\n",
            &[],
            &[],
        ),
        ("a:\n\t@# it's\n\techo b \\\n\t  c # it's\n", &[], &[]),
        ("V := \"b \\\n  c\"\n# it's \\\n a\n", &[], &[]),
    ];
    for (source, in_one_line, with_splits) in sources {
        assert_eq!(changed(source, false), in_one_line, "{source}");
        assert_eq!(changed(source, true), with_splits, "{source}");
    }
}

fn split_options(
    max_line_length: Option<usize>,
    skip_consolidation: bool,
) -> MakefileGeneratorOptions {
    MakefileGeneratorOptions {
        max_line_length,
        skip_consolidation,
        ..MakefileGeneratorOptions::default()
    }
}

/// The breaks of the first line were put into every line of the recipe.
#[test]
fn test_1430_a_split_stays_in_its_own_line() {
    let source = "a:\n\tone \\\n\t  two\n\techo three four five\n";
    let ast = parse_makefile(source).expect("a Makefile");
    let kept = generate_purified_makefile_with_options(&ast, &split_options(None, true));
    assert_eq!(kept.trim_end(), source.trim_end());
}

/// Long rules were written without a blank between the words, and quoted texts were split.
#[test]
fn test_1430_a_long_line_is_split_between_words() {
    let source =
        "all: one two three four\n\techo 'five  six seven' eight $(call f,nine ten) eleven\n";
    let ast = parse_makefile(source).expect("a Makefile");
    let short = generate_purified_makefile_with_options(&ast, &split_options(Some(16), false));
    assert_eq!(first_lost_line(source, &short), None, "{short}");
    assert!(short.contains("all: one two \\\n three four\n"), "{short}");
    assert!(short.contains(" 'five  six seven' \\\n"), "{short}");
    assert!(short.contains(" $(call f,nine ten) \\\n"), "{short}");
}

/// The parser took the blanks at both ends of a command and at the end of a value away.
#[test]
fn test_1430_the_blanks_at_the_ends_stay() {
    let sources = [
        ".ONESHELL:\nSHELL := /usr/bin/python3\nall:\n\tfor i in range(2):\n\t    print(i)  \n\t\n\tprint(3)\n",
        "all:\n\t  echo a\n\t\techo b \n\techo c\n",
        "V := a  \nW = b # c \nall:\n\ttrue\n",
    ];
    for source in sources {
        assert_eq!(
            written(source).trim_end_matches('\n'),
            source.trim_end_matches('\n')
        );
    }
    for (source, less) in [
        ("a:\n\t  b\n", "a:\n\tb\n"),
        ("a:\n\tb\\ \n", "a:\n\tb\\\n"),
        ("a:\n\t\n", "a:\n"),
        ("V := a  \n", "V := a\n"),
        ("a: ; @echo\n", "a: ; \\\n @echo\n"),
    ] {
        assert!(first_lost_line(source, less).is_some(), "{source}");
    }
}

/// In these a split is a part of the text, or the text is not on a line that starts with a tab.
#[test]
fn test_1430_splits_that_the_shell_can_see_are_found() {
    let sources: [(&str, &[usize]); 11] = [
        (".ONESHELL:\na:\n\tcat <<EOF\n\tb \\\n\t  c\n\tEOF\n", &[4]),
        (
            ".ONESHELL:\na:\n\tx='b\n\tc \\\n\t  d'\n\techo e \\\n\t  f\n",
            &[4],
        ),
        ("a:\n\tcat <<EOF\n\tb \\\n\t  c\n", &[]),
        (
            ".ONESHELL:\na:\n\tcat <<EOF\n\tEOF\nb: ; echo b \\\n  c\n",
            &[],
        ),
        (
            "SHELL := /usr/bin/python3\na:\n\tprint(1, \\\n\t  2)\n",
            &[3],
        ),
        (
            "a: export SHELL = perl\na:\n\tprint \"b\", \\\n\t  \"c\"\n",
            &[3],
        ),
        (
            "SHELL := $(shell which bash) -e\na:\n\techo b \\\n\t  c\n",
            &[],
        ),
        ("a:\n\techo $$'it\\'s \\\n\t  b' \\\n\t  c\n", &[2]),
        ("a: ; echo \"b  \\\n  c\"\n", &[1]),
        ("a: b \\\n  c ; echo b \\\n  c\n", &[]),
        ("\tV = x\n\texport W := x  y\na:\n\techo\n", &[]),
    ];
    for (source, changed) in sources {
        let written = written(source);
        assert_eq!(first_lost_line(source, &written), None, "{written}");
        let lines = changed_texts(source, &written);
        let lines: Vec<usize> = lines.into_iter().map(|line| line.number).collect();
        assert_eq!(lines, changed, "{source}");
    }
}

/// `--max-line-length` leaves a recipe alone if one shell reads all of it, or a program that is no shell.
#[test]
fn test_1430_a_script_is_not_split() {
    for setting in [
        ".ONESHELL:",
        "SHELL := /usr/bin/python3",
        "a: SHELL := perl",
        "SHELL = /usr/bin/perl # instead of bash",
        "SHELL = pwsh",
    ] {
        let source = format!(
            "a:\n\tone two three four\n{setting}\nb: one two three four\nc: ; one two three\n"
        );
        let ast = parse_makefile(&source).expect("a Makefile");
        let short = generate_purified_makefile_with_options(&ast, &split_options(Some(9), false));
        assert!(short.contains("\tone two three four\n"), "{short}");
        assert!(short.contains("c: ; one two three\n"), "{short}");
        assert_eq!(changed_texts(&source, &short), vec![], "{short}");
        assert!(
            short.contains("b: one \\\n two \\\n three \\\n four\n"),
            "{short}"
        );
    }
}

#[test]
fn test_1430_comment_continuation_after_heredoc_or_other_shell_is_lost() {
    let cases = [
        (
            ".ONESHELL:\nall:\n\tcat <<EOF\n\thi\n\tEOF\n\t# note \\\n\techo ran\n",
            6,
        ),
        (
            ".ONESHELL:\nall:\n\tcat <<- 'EOF'\n\t\thi\n\t\tEOF\n\t# note \\\n\techo ran\n",
            6,
        ),
        (
            ".ONESHELL:\nall:\n\techo \"<<\" && echo $$((1 << 2))\n\t# note \\\n\techo ran\n",
            4,
        ),
        (
            ".ONESHELL:\nall:\n\tcat <<< hi\n\t# note \\\n\techo ran\n",
            4,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\t# note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            ".ONESHELL:\nall:\n\techo '\n\t<<EOF\n\t'\n\t# note \\\n\techo ran\n",
            6,
        ),
        (
            "SHELL := /bin/bash\n.ONESHELL:\nall:\n\t(( 1 << 2 )) && echo yes\n\t# note \\\n\techo ran\n",
            5,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\tx = 1# note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\tprint('it\\'s') # note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\ts = \"a`b\" # note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\ts = \"$${foo\" # note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            "SHELL := /usr/bin/python3\nall:\n\ts = \"$$(foo\" # note \\\n\tprint(\"ran\")\n",
            3,
        ),
        (
            "a:\n\tl='f {x}'; b=$${l#*{}; echo \"$${b%\\}*}\" # show \\\n\techo done\n",
            2,
        ),
        (
            ".ONESHELL:\na:\n\tx=$$((\n\t  1 << 4 ))\n\t# step two \\\n\techo done\n",
            5,
        ),
        (
            ".ONESHELL:\na:\n\tx=$$(cat <<EOF\n\tit's\n\tEOF\n\t)\n\t# step two \\\n\techo done\n",
            7,
        ),
        (
            "# SHELL := /usr/bin/python3\na:\n\t# deploy \\\n\techo deployed\n",
            3,
        ),
        (
            "lint: ## run with SHELL=python\na:\n\t# deploy \\\n\techo deployed\n",
            3,
        ),
        (
            "a: ; echo SHELL=python\nb:\n\t# deploy \\\n\techo deployed\n",
            3,
        ),
        ("# .ONESHELL:\na:\n\t# deploy \\\n\techo deployed\n", 3),
    ];
    for (source, line) in cases {
        assert_eq!(
            lost(source),
            Some(line),
            "{source}\n---\n{}",
            written(source)
        );
    }
    assert!(!recipes_are_scripts(
        "# SHELL := /usr/bin/python3\na:\n\techo hi\n"
    ));
    assert!(!recipes_are_scripts(
        "lint: ## run with SHELL=python\na:\n\techo hi\n"
    ));
    assert!(!recipes_are_scripts(
        "a: ; echo SHELL=python\nb:\n\techo hi\n"
    ));
}

#[test]
fn test_1430_function_call_blanks_are_not_collapsed() {
    for source in [
        "$(info size:  a   b)\nall:\n\ttrue\n",
        "$(shell printf 'k:  v' > f)\nall:\n\ttrue\n",
        "$(info size:  a   b) # note: check\nall:\n\ttrue\n",
        "$(info size:  a   b) # k=v\nall:\n\ttrue\n",
    ] {
        assert_eq!(lost(source), Some(1), "{source}\n---\n{}", written(source));
    }
    for source in [
        "$(info Usage: make all) \nall:\n\t@true\n",
        "$(info a: b)  # note\nall:\n\t@true\n",
        ".ONESHELL:\na:\n\tx=$$(cat <<EOF\n\t# heading \\\n\tmore\n\tEOF\n\t)\n\techo \"$$x\"\n",
    ] {
        let out = written(source);
        assert_eq!(first_lost_line(source, &out), None, "{source}\n---\n{out}");
    }
}

#[test]
fn test_1430_max_line_length_keeps_multiline_quotes_when_skip_consolidation() {
    let source = "all:\n\techo 'a \\\n\t  one two three four'\n";
    let ast = parse_makefile(source).expect("a Makefile");
    for preserve_formatting in [false, true] {
        let options = MakefileGeneratorOptions {
            max_line_length: Some(15),
            skip_consolidation: !preserve_formatting,
            preserve_formatting,
            ..MakefileGeneratorOptions::default()
        };
        let short = generate_purified_makefile_with_options(&ast, &options);
        assert_eq!(first_lost_line(source, &short), None, "{short}");
        assert_eq!(changed_texts(source, &short), vec![], "{short}");
        assert!(short.contains("\t  one two three four'"), "{short}");
    }
}

#[test]
fn test_1430_max_line_length_does_not_split_inside_braced_expansion() {
    let source = "all:\n\tx=$${foo:-one two three}; printf '%s\\n' \"$$x\"\n";
    let ast = parse_makefile(source).expect("a Makefile");
    let short = generate_purified_makefile_with_options(&ast, &split_options(Some(15), false));
    assert_eq!(first_lost_line(source, &short), None, "{short}");
    assert_eq!(changed_texts(source, &short), vec![], "{short}");
    assert!(short.contains("x=$${foo:-one two three};"), "{short}");

    let split_braced = "all:\n\tx=$${foo:-one \\\n\t  two three}\n";
    let written = written(split_braced);
    assert_eq!(first_lost_line(split_braced, &written), None, "{written}");
    let changed: Vec<usize> = changed_texts(split_braced, &written)
        .into_iter()
        .map(|l| l.number)
        .collect();
    assert_eq!(changed, vec![2], "{written}");

    let quoted_braced = "all:\n\techo \"$${foo:-it's}\" one two three\n";
    let ast = parse_makefile(quoted_braced).expect("a Makefile");
    let short = generate_purified_makefile_with_options(&ast, &split_options(Some(15), false));
    assert_eq!(first_lost_line(quoted_braced, &short), None, "{short}");
    assert_eq!(changed_texts(quoted_braced, &short), vec![], "{short}");
    assert!(short.contains("\"$${foo:-it's}\""), "{short}");
}

/// Pieces of a Makefile that the parser knows, each with a number in it so that no two are the same.
fn piece() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "V# := a  b\n",
        "V# = c\n",
        "V# = c  \n",
        ".ONESHELL:\n",
        "t#:\n\t@cat <<EOF\n\t  a#  b\n\tEOF\n",
        "t#: ; echo # 'a b'\n",
        "V# ?= $(shell echo a:b)\n",
        "# comment #\n",
        "\n",
        "t#: u#  w#\n",
        "t#:\n\techo # 'a  b'\n",
        "t#:\n\tx=$${foo:-one two three}; echo #\n",
        "t#:\n\t@~ a#  b\n\techo # ~ c  d ~ e  f\n\techo a#\\ b  \"c ~ d\"\n",
        "t#: u#\n\techo #; \\\n\t  echo b\n\n\techo c#\n",
        "%.o#: %.c#\n\tcc #\n",
        "-include f#.mk\n",
        "ifdef A#\nV# := a\nelse\nV# := b\nendif\n",
        "ifeq ($(A#), 1)\nt#:\n\techo #\nendif\n",
        ".PHONY: t#\n",
    ])
}

fn makefile() -> impl Strategy<Value = String> {
    prop::collection::vec(piece(), 1..12).prop_map(|pieces| {
        let numbered = pieces.iter().enumerate();
        numbered
            .map(|(number, piece)| match *piece {
                "# comment #\n" => piece.to_string(),
                // `~` stands for a `#` in the Makefile.
                _ => piece.replace('#', &number.to_string()).replace('~', "#"),
            })
            .collect()
    })
}

/// Commands without a split, for a program that is no shell.
fn script() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "t#:\n\tprint(a, b, c, 'd e', #)\n",
        "t#: ; print(a, b, c, 'd e', #)\n",
        "t#: u# w#\n\tif a:\n\t    print(a, b)  # c d\n",
        "V# := a  b\n",
    ]);
    prop::collection::vec(piece, 1..6).prop_map(|pieces| {
        let numbered = pieces.iter().enumerate();
        numbered
            .map(|(number, piece)| piece.replace('#', &number.to_string()))
            .collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    /// F-PURIFY-030: nothing is lost in a Makefile of known pieces, and each line that is taken away is missed.
    #[test]
    #[allow(non_snake_case)]
    fn falsify_PURIFY_030_a_lost_line_is_found(source in makefile(), at in any::<prop::sample::Index>()) {
        let written = written(&source);
        prop_assert_eq!(first_lost_line(&source, &written), None, "{}", written);

        let lines: Vec<&str> = written.lines().collect();
        let counts = |line: &&str| !line.trim().is_empty() && !line.starts_with(['#', '.']);
        let places: Vec<usize> = (0..lines.len()).filter(|i| counts(&lines[*i])).collect();
        if !places.is_empty() {
            let gone = places[at.index(places.len())];
            let mut less = lines.clone();
            less.remove(gone);
            prop_assert!(first_lost_line(&source, &less.join("\n")).is_some(), "{}", lines[gone]);
        }
    }

    /// A line that is split at any length, or keeps its splits, is the same line for the shell.
    #[test]
    fn prop_1430_a_split_changes_nothing(source in makefile(), length in 1_usize..60, keep in any::<bool>()) {
        let ast = parse_makefile(&source).expect("a Makefile");
        let options = split_options(Some(length), keep);
        let written = generate_purified_makefile_with_options(&ast, &options);
        prop_assert_eq!(first_lost_line(&source, &written), None, "{}", written);
        prop_assert_eq!(changed_texts(&source, &written), vec![], "{}", written);
    }

    /// `--max-line-length` splits no command of a script, wherever the Makefile sets the program.
    #[test]
    fn prop_1430_no_split_in_a_script(
        source in script(),
        setting in prop::sample::select(vec![
            ".ONESHELL:\n",
            "SHELL := /usr/bin/perl # no bash\n",
            "SHELL = pwsh\n",
            "t: export SHELL := /usr/bin/env python3 -B\n",
            "ifdef A\nSHELL := fish\nendif\n",
        ]),
        first in any::<bool>(),
        length in 1_usize..60,
    ) {
        let source = if first { format!("{setting}{source}") } else { format!("{source}{setting}") };
        let ast = parse_makefile(&source).expect("a Makefile");
        let written = generate_purified_makefile_with_options(&ast, &split_options(Some(length), false));
        prop_assert_eq!(first_lost_line(&source, &written), None, "{}", written);
        prop_assert_eq!(changed_texts(&source, &written), vec![], "{}", written);
        prop_assert!(!written.contains("print(a, \\"), "{}", written);
    }
}

#[test]
fn test_1430_recipe_on_the_line_ignores_semicolon_in_comment() {
    let source = "all: dep # build; don't clean\n\t@echo ok\n";
    let written = "all: dep\n\t@echo ok\n";
    assert_eq!(first_lost_line(source, written), None);
}

#[test]
fn test_1430_python_triple_quoted_comment_continuation_is_detected() {
    let source = "SHELL := /usr/bin/python3\n.SHELLFLAGS := -c\nall:\n\tx = \"\"\"a\"b\"\"\" # note \\\n\tprint('ran')\n";
    let written = "SHELL := /usr/bin/python3\n.SHELLFLAGS := -c\nall:\n\tx = \"\"\"a\"b\"\"\" # note print('ran')\n";
    assert!(first_lost_line(source, written).is_some());
}

#[test]
fn test_1430_perl_escaped_quote_before_comment_continuation_is_detected() {
    let source = "SHELL := /usr/bin/perl\n.SHELLFLAGS := -e\nall:\n\t@my $$s = \"x\"; $$s =~ s/\\\"//g; # strip quotes \\\n\tprint \"ran\\n\";\n";
    let written = "SHELL := /usr/bin/perl\n.SHELLFLAGS := -e\nall:\n\t@my $$s = \"x\"; $$s =~ s/\\\"//g; # strip quotes print \"ran\\n\";\n";
    assert!(first_lost_line(source, written).is_some());
}

#[test]
fn test_1430_make_function_with_hash_preserves_blanks() {
    let source = "$(info Usage: make build      # compile)\nall:\n\t@true\n";
    let collapsed = "$(info Usage: make build # compile)\nall:\n\t@true\n";
    assert!(first_lost_line(source, collapsed).is_some());
    assert_eq!(first_lost_line(source, source), None);
}

#[test]
fn test_1430_empty_source_and_non_phony_rule_variants_are_detected() {
    assert!(first_lost_line("", "a:\n").is_some());
    assert!(first_lost_line("", ".PHONY: all\n").is_some());
    assert!(first_lost_line(
        "build: main.c\n\tcc -o build main.c\n",
        ".PHONY: build\nbuild: main.c\n\tcc -o build main.c\n"
    )
    .is_some());
    assert!(first_lost_line(
        "ifdef DEBUG\n.PHONY: app\nendif\napp:\n\techo build\n",
        "ifdef DEBUG\n.PHONY: app\nendif\n.PHONY: app\napp:\n\techo build\n"
    )
    .is_some());
    assert!(first_lost_line(
        "define T\n.PHONY: foo\nendef\nfoo:\n\techo build\n",
        "define T\n.PHONY: foo\nendef\n.PHONY: foo\nfoo:\n\techo build\n"
    )
    .is_some());
    // Top-level unconditional non-hoistable `.PHONY:` targets may be duplicated by generator.
    assert_eq!(
        first_lost_line(
            ".PHONY: all clean $(CUSTOM)\nall:\n\techo 1\nclean:\n\trm -rf out\n",
            ".PHONY: all clean $(CUSTOM)\n.PHONY: all\nall:\n\techo 1\n.PHONY: clean\nclean:\n\trm -rf out\n"
        ),
        None
    );
    assert_eq!(
        first_lost_line(
            ".PHONY: b\nifdef FOO\na:\n\techo 1\nendif\nb:\n\techo 2\n",
            ".PHONY: b\nifdef FOO\na:\n\techo 1\nendif\n.PHONY: b\nb:\n\techo 2\n"
        ),
        None
    );
    // Multi-word expansions, order-only pipes, and unrelated names must not allow fabricated `.PHONY`.
    assert!(first_lost_line(
        ".PHONY: all $(if $(X), foo )\nall:\n\techo 1\n",
        ".PHONY: all $(if $(X), foo )\n.PHONY: foo\nall:\n\techo 1\n"
    )
    .is_some());
    assert!(first_lost_line(
        ".PHONY: all | bar\nall:\n\techo 1\n",
        ".PHONY: all | bar\n.PHONY: bar\nall:\n\techo 1\n"
    )
    .is_some());
    assert!(first_lost_line(
        ".PHONY: all $(CUSTOM)\nall:\n\techo 1\n",
        ".PHONY: all $(CUSTOM)\n.PHONY: evil\nall:\n\techo 1\n"
    )
    .is_some());
    assert!(first_lost_line("# only comment\n", "a:\n").is_some());
    assert!(first_lost_line(".PHONY: a\n", "b:\n\ttrue\n").is_some());
    assert!(first_lost_line(".PHONY := a  b\n", ".PHONY := a b\n").is_some());
    assert!(first_lost_line(".PHONY: a ; echo b c\n", ".PHONY: a ; echo c b\n").is_some());
    assert!(
        !changed_texts(".PHONY: a ; echo 'b \\\n  c'\n", ".PHONY: a ; echo 'b c'\n").is_empty()
    );
}

#[test]
fn test_1430_tab_include_conditional_recipe_and_phony_boundaries() {
    assert_eq!(first_lost_line("\tinclude a.mk\n", "include a.mk\n"), None);
    assert_eq!(
        first_lost_line("\tsinclude a.mk\n", "-include a.mk\n"),
        None
    );

    let cond_src = "all:\nifdef A\nV := 1\nendif\n\techo 1 # note \\\n\techo 2\n";
    let cond_lost = "all:\nifdef A\nV := 1\nendif\n\techo 1\n";
    assert!(first_lost_line(cond_src, cond_lost).is_some());

    let phony_rec_src = "a:\n\techo 1\n.PHONY: a\n\techo 2\n";
    let phony_rec_bad = ".PHONY: a\na:\n\techo 1\n\techo 2\n";
    assert!(first_lost_line(phony_rec_src, phony_rec_bad).is_some());

    let cond_phony_src = "ifdef DEBUG\n.PHONY: app\nendif\napp:\n\techo build\n";
    let cond_phony_bad = "ifdef DEBUG\nendif\n.PHONY: app\napp:\n\techo build\n";
    assert!(first_lost_line(cond_phony_src, cond_phony_bad).is_some());

    assert!(first_lost_line(
        ".PHONY: $(addprefix t-,a b)\n",
        ".PHONY: b) $(addprefix t-,a\n"
    )
    .is_some());

    // `.PHONY` followed by tab comment, empty tab, or conditional recipe must not hoist.
    assert!(first_lost_line(
        "a:\n\techo 1\n.PHONY: a\n\t# shell comment\n",
        ".PHONY: a\na:\n\techo 1\n\t# shell comment\n"
    )
    .is_some());
    assert!(first_lost_line("a:\n.PHONY: a\n\t\n", ".PHONY: a\na:\n\t\n").is_some());
    assert!(first_lost_line(
        ".PHONY: a\nifdef X\n\techo 2\nendif\n",
        "ifdef X\n\techo 2\nendif\n.PHONY: a\n"
    )
    .is_some());
    assert!(first_lost_line(
        ".PHONY: a\nifdef X\nV := 1\nelse\n\techo 2\nendif\n",
        "ifdef X\nV := 1\nelse\n\techo 2\nendif\n.PHONY: a\n"
    )
    .is_some());

    // Rule opened in `if` branch with non-rule in `else` still treats post-`endif` tab as recipe.
    assert!(first_lost_line(
        "ifdef A\nall:\nelse\nV := 1\nendif\n\techo 1 # note \\\n\techo 2\n",
        "ifdef A\nall:\nelse\nV := 1\nendif\n\techo 1\n"
    )
    .is_some());

    // `define ... endef` preserves comments/blanks/tabs, refuses `.PHONY` hoisting, and isolates `ifdef`.
    assert!(first_lost_line(
        "define S\necho 1\n# shell comment\n\necho 2\nendef\n",
        "define S\necho 1\necho 2\nendef\n"
    )
    .is_some());
    assert!(first_lost_line("define R\n\tV = 1\nendef\n", "define R\nV = 1\nendef\n").is_some());
    assert!(first_lost_line(
        "define T\n.PHONY: foo\nendef\n",
        ".PHONY: foo\ndefine T\nendef\n"
    )
    .is_some());
    assert_eq!(
        first_lost_line(
            "define DOC\nifdef FOO\nendef\na:\n.PHONY: a\n",
            ".PHONY: a\ndefine DOC\nifdef FOO\nendef\na:\n"
        ),
        None
    );

    // `.ONESHELL` heredoc survives a conditional non-rule branch.
    assert!(!changed_texts(
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef UNSET\nV := 1\nendif\n\ta \\\n\t  b\n\tEOF\n",
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef UNSET\nV := 1\nendif\n\ta b\n\tEOF\n"
    )
    .is_empty());

    // `first_lost_line` reports the earliest line number across regular lines and `.PHONY`.
    assert_eq!(
        first_lost_line(".PHONY: a\nb:\n", "").map(|l| l.number),
        Some(1)
    );

    // `.ONESHELL` shell state is isolated across `if`/`else`/`endif` branches and inner rules.
    assert!(first_lost_line(
        ".ONESHELL:\nall:\nifdef FOO\n\tmsg=\"hello\nelse\n\tmsg=\"world\nendif\n\tend\"\n\t# note \\\n\techo ran\n",
        ".ONESHELL:\nall:\nifdef FOO\n\tmsg=\"hello\nelse\n\tmsg=\"world\nendif\n\tend\"\n\t# note echo ran\n"
    )
    .is_some());
    assert!(!changed_texts(
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef SHORT\n\tEOF\nelse\n\ta \\\n\t  b\n\tEOF\nendif\n",
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef SHORT\n\tEOF\nelse\n\ta b\n\tEOF\nendif\n"
    )
    .is_empty());
    assert!(!changed_texts(
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef ALT\nalt:\n\techo alt\nendif\n\ta \\\n\t  b\n\tEOF\n",
        ".ONESHELL:\nall:\n\tcat <<EOF\nifdef ALT\nalt:\n\techo alt\nendif\n\ta b\n\tEOF\n"
    )
    .is_empty());
    // `.ONESHELL` preserves `if`-branch shell state when `else` ends outside a rule or in Command state.
    assert!(!changed_texts(
        ".ONESHELL:\nX := 1\nifdef A\nall:\n\tcat <<EOF\nelse\nV := 1\nendif\n\ta \\\n\t  b\n\tEOF\n",
        ".ONESHELL:\nX := 1\nifdef A\nall:\n\tcat <<EOF\nelse\nV := 1\nendif\n\ta b\n\tEOF\n"
    )
    .is_empty());
    assert!(first_lost_line(
        ".ONESHELL:\nX := 1\nifdef A\nall:\n\tmsg=\"hello\nelse\nV := 1\nendif\n\tend\"\n\t# note \\\n\techo ran\n",
        ".ONESHELL:\nX := 1\nifdef A\nall:\n\tmsg=\"hello\nelse\nV := 1\nendif\n\tend\"\n\t# note echo ran\n"
    )
    .is_some());
    assert!(!changed_texts(
        ".ONESHELL:\nall:\n\tEOF() { :; }\nifdef LONG\n\tcat <<'EOF'\nelse\n\techo ok\nendif\n\techo a \\\n\t  b\n\tEOF\n",
        ".ONESHELL:\nall:\n\tEOF() { :; }\nifdef LONG\n\tcat <<'EOF'\nelse\n\techo ok\nendif\n\techo a b\n\tEOF\n"
    )
    .is_empty());
    // `.ONESHELL` + non-sh `SHELL` (`other_language`) preserves branch state across `if`/`else if`/`endif`.
    assert!(first_lost_line(
        ".ONESHELL:\nSHELL := /usr/bin/python3\n.SHELLFLAGS := -c\nPY := 1\nall:\nifdef PY\n\tx = \"\"\"hello\nendif\n\t\"\"\" # note \\\n\tprint(\"ran\")\n",
        ".ONESHELL:\nSHELL := /usr/bin/python3\n.SHELLFLAGS := -c\nPY := 1\nall:\nifdef PY\n\tx = \"\"\"hello\nendif\n\t\"\"\" # note print(\"ran\")\n"
    )
    .is_some());
    assert!(first_lost_line(
        ".ONESHELL:\nSHELL := /usr/bin/python3\nall:\nifeq ($(MODE),a)\n\tmsg = \"\"\"hello\nelse ifeq ($(MODE),b)\n\tmsg = \"\"\"world\nendif\n\tend\"\"\"\n\t# note \\\n\tprint('ran')\n",
        ".ONESHELL:\nSHELL := /usr/bin/python3\nall:\nifeq ($(MODE),a)\n\tmsg = \"\"\"hello\nelse ifeq ($(MODE),b)\n\tmsg = \"\"\"world\nendif\n\tend\"\"\"\n\t# note print('ran')\n"
    )
    .is_some());
    // Tab-indented variable directives before first rule match unindented equivalents.
    assert_eq!(
        first_lost_line(
            "\texport FOO\n\tunexport BAR\n\tundefine BAZ\n\tdefine MSG\nbody\nendef\nall:\n\t@true\n",
            "export FOO\nunexport BAR\nundefine BAZ\ndefine MSG\nbody\nendef\nall:\n\t@true\n"
        ),
        None
    );
}

#[test]
fn test_1430_inline_recipe_prefix_comment_is_not_wrapped() {
    for inline in [
        "noop: ; @# do not run echo PWNED\n",
        "noop: ; -# do not run echo PWNED\n",
        "noop: ; +# do not run echo PWNED\n",
        "noop: ; @ -# do not run echo PWNED\n",
        "noop: ;@# do not run echo PWNED\n",
        "noop: dep;@# do not run echo PWNED\n",
        "t: a\\; echo x # 日 a bcd\n",
        "t: a\\; @# do not run echo PWNED\n",
    ] {
        let ast = parse_makefile(inline).expect("parse");
        let wrapped =
            generate_purified_makefile_with_options(&ast, &split_options(Some(15), false));
        assert_eq!(
            first_lost_line(inline, &wrapped),
            None,
            "broke {inline:?} -> {wrapped:?}"
        );
    }

    // Tab-indented recipes with `:` and `;` inside quotes must not be split inside quotes.
    for tab_rec in [
        "all:\n\techo 'https://example.com; foo bar baz'\n",
        "all:\n\techo \"a:b; foo bar baz\"\n",
    ] {
        let ast = parse_makefile(tab_rec).expect("parse");
        let wrapped =
            generate_purified_makefile_with_options(&ast, &split_options(Some(20), false));
        assert_eq!(first_lost_line(tab_rec, &wrapped), None);
        assert!(changed_texts(tab_rec, &wrapped).is_empty());
    }

    // Continued rule headers before `; @#` or `; @ -echo` (including `\;` on line 1 or `\t` on line 2).
    for (prereq, max_len) in [
        ("dep1 \\\n  dep2 ; @# do not run echo PWNED", 20),
        ("dep1\\; dep2 \\\n  dep3 ; @# comment echo PWNED", 20),
        ("dep1\\; dep2 \\\n  dep3 ; @ -echo one two three", 10),
        ("dep1 \\\n\tdep2 ; @# do not run echo PWNED", 20),
    ] {
        let continued_ast = crate::make_parser::MakeAst {
            items: vec![crate::make_parser::MakeItem::Target {
                name: "noop".to_string(),
                prerequisites: vec![prereq.to_string()],
                recipe: vec![],
                phony: false,
                recipe_metadata: None,
                span: crate::make_parser::ast::Span::dummy(),
            }],
            metadata: crate::make_parser::MakeMetadata::new(),
        };
        let orig =
            generate_purified_makefile_with_options(&continued_ast, &split_options(None, false));
        let wrapped = generate_purified_makefile_with_options(
            &continued_ast,
            &split_options(Some(max_len), false),
        );
        assert_eq!(first_lost_line(&orig, &wrapped), None, "broke {wrapped:?}");
        assert!(
            !wrapped.contains("@ \\\n -echo"),
            "split recipe prefix in {wrapped:?}"
        );
    }
}
