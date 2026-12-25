use super::*;
use crate::make_parser::generators::{
    generate_purified_makefile_with_options, MakefileGeneratorOptions,
};
use crate::make_parser::{generate_purified_makefile, parse_makefile};

fn written(source: &str) -> String {
    generate_purified_makefile(&parse_makefile(source).expect("a Makefile"))
}

fn lost(source: &str) -> Option<usize> {
    first_lost_line(source, &written(source)).map(|line| line.number)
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

#[test]
fn test_1430_comment_continuation_after_heredoc_or_other_shell_is_lost() {
    let cases = [
        (
            ".ONESHELL:\nall:\n\tcat <<EOF\n\thi\n\tEOF\n\t# note \\\n\techo ran\n",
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
