use super::*;

#[test]
fn test_recipe_on_the_line_ignores_comments_and_functions() {
    assert_eq!(
        recipe_on_the_line("all: dep; echo hi"),
        Some(("all: dep", " echo hi"))
    );
    assert_eq!(
        recipe_on_the_line("all: dep; echo hi # note"),
        Some(("all: dep", " echo hi # note"))
    );
    assert_eq!(recipe_on_the_line("all: dep # build; don't clean"), None);
    assert_eq!(recipe_on_the_line("all: $(if x,a;b,c)"), None);
    assert_eq!(recipe_on_the_line(r"all: a\;b"), None);
    assert_eq!(recipe_on_the_line("VAR := a;b"), None);
}

#[test]
fn test_strip_make_comment_preserves_hash_inside_make_functions() {
    assert_eq!(
        strip_make_comment("$(info Usage: make build      # compile)"),
        "$(info Usage: make build      # compile)"
    );
    assert_eq!(
        strip_make_comment("$(shell printf '%s\\n' 'key: #a    b' > gen.txt)"),
        "$(shell printf '%s\\n' 'key: #a    b' > gen.txt)"
    );
    assert_eq!(strip_make_comment("all: dep # comment"), "all: dep ");
    assert_eq!(strip_make_comment(r"all: a\#b # comment"), r"all: a\#b ");
}

#[test]
fn test_meaning_of_preserves_function_call_with_hash_and_blanks() {
    let line = "$(info Usage: make build      # compile)";
    assert_eq!(meaning_of(line), line);
}

#[test]
fn test_split_at_operator_stops_at_depth_zero_comment() {
    assert_eq!(split_at_operator("$(info size: a b) # note: check"), None);
    assert_eq!(split_at_operator("# k=v"), None);
    assert_eq!(
        split_at_operator("SHELL := /bin/bash"),
        Some(("SHELL ", ":=", " /bin/bash"))
    );
}

#[test]
fn test_scan_depth_zero_matched_delimiters_and_no_escape_inside_expansion() {
    assert_eq!(
        strip_make_comment("$(info a}b # inside)"),
        "$(info a}b # inside)"
    );
    assert_eq!(
        strip_make_comment("${info a)b # inside}"),
        "${info a)b # inside}"
    );
    assert_eq!(
        strip_make_comment("$(subst {,[,$(X)) # comment"),
        "$(subst {,[,$(X)) "
    );
    assert_eq!(
        strip_make_comment(r"$(info foo\) # comment"),
        r"$(info foo\) "
    );
    assert_eq!(strip_make_comment("all: a{b # comment"), "all: a{b ");
    assert_eq!(recipe_on_the_line("all: $(info a}b; c)"), None);
    assert_eq!(
        recipe_on_the_line("all: $(subst {,[,$(X)); echo hi"),
        Some(("all: $(subst {,[,$(X))", " echo hi"))
    );
    assert_eq!(
        recipe_on_the_line(r"all: $(info foo\); echo hi"),
        Some((r"all: $(info foo\)", " echo hi"))
    );
    assert_eq!(
        recipe_on_the_line("all: a{b; echo hi"),
        Some(("all: a{b", " echo hi"))
    );
    assert!(is_condition("  ifeq (a, b)"));
    assert!(is_condition("endif#note"));
}

#[test]
fn test_backslash_before_dollar_does_not_swallow_expansion() {
    assert_eq!(
        strip_make_comment(r"VAR := \$(info a # b)"),
        r"VAR := \$(info a # b)"
    );
    assert_eq!(
        recipe_on_the_line(r"all: \$(if x,a;b,c); echo hi"),
        Some((r"all: \$(if x,a;b,c)", " echo hi"))
    );
    assert_eq!(
        split_at_operator(r"\$(X:a=b) = 1"),
        Some((r"\$(X:a=b) ", "=", " 1"))
    );
    assert_eq!(strip_make_comment(r"all: \$$(x # comment"), r"all: \$$(x ");
    assert_eq!(
        recipe_on_the_line(r"all: \$$(x; echo hi"),
        Some((r"all: \$$(x", " echo hi"))
    );
}

#[test]
fn test_conditions_and_comments_in_meaning_and_classifiers() {
    assert_eq!(meaning_of("endif#note"), "endif");
    assert_eq!(meaning_of("ifeq (a, b) # note: x, y"), "ifeq (a,b)");
    assert_eq!(meaning_of("include foo.mk # optional"), "include foo.mk");
    assert_eq!(meaning_of("sinclude foo.mk # optional"), "-include foo.mk");
    assert_eq!(meaning_of("all: dep # note: x"), "all:dep");
    assert!(!is_rule("ifeq ($(URL),https://example.com)"));
    assert!(!is_variable("ifeq ($(OPT),a=b)"));
    assert!(!sets_one_variable("ifeq(a=b,c)"));
    assert_eq!(recipe_on_the_line("ifeq ($(A),foo:bar;baz)"), None);
    assert_eq!(meaning_of("VAR := val#note"), "VAR:=val");
    assert_eq!(meaning_of("VAR = # empty"), "VAR=");
    assert_eq!(meaning_of("VAR := val # note"), "VAR:=val ");
    assert_eq!(meaning_of("all: CFLAGS += -O2 # opt"), "all: CFLAGS+=-O2 ");
}

#[test]
fn test_directives_grouped_targets_conditions_and_escapes() {
    assert!(!is_rule("vpath %.c src:lib"));
    assert_eq!(recipe_on_the_line("vpath %.c src:lib; extra"), None);
    assert_eq!(
        meaning_of("vpath %.c src:lib:extra"),
        "vpath %.c src:lib:extra"
    );
    assert!(!is_rule("sinclude C:/mk/defs.mk"));
    assert_eq!(
        meaning_of("sinclude C:/mk/defs.mk"),
        meaning_of("-include C:/mk/defs.mk")
    );
    assert_ne!(
        meaning_of("ifeq ($(subst _, ,$(X)),foo)"),
        meaning_of("ifeq ($(subst _,,$(X)),foo)")
    );
    assert_ne!(
        meaning_of("ifeq \"$(MSG)\" \"a, b\""),
        meaning_of("ifeq \"$(MSG)\" \"a,b\"")
    );
    assert_ne!(
        meaning_of("ifeq (a  b,$(X))"),
        meaning_of("ifeq (a b,$(X))")
    );
    assert_eq!(meaning_of("foo bar &: dep"), meaning_of("foo bar&: dep"));
    assert_ne!(meaning_of("foo &: dep"), meaning_of("foo & : dep"));
    assert_eq!(split_at_operator("foo&:=bar"), Some(("foo&", ":=", "bar")));
    assert_eq!(split_at_operator(r"a\:=1"), Some((r"a\", ":=", "1")));
    assert_eq!(split_at_operator(r"a\=1"), Some((r"a\", "=", "1")));
    assert_eq!(
        split_at_operator(r"foo\:bar: baz"),
        Some((r"foo\:bar", ":", " baz"))
    );
    assert!(!is_condition("else(foo.o): foo.c"));
    assert!(is_rule("else(foo.o): foo.c"));
    assert!(sets_one_variable("export = 1"));
    assert!(sets_one_variable("override export = 1"));
    assert!(sets_one_variable("$(strip $(VAR)) := 1"));
    assert!(!sets_one_variable("echo FOO=1"));
    assert!(!is_directive("include += -Isrc"));
    assert!(is_variable("include += -Isrc"));
    assert!(sets_one_variable("include += -Isrc"));
    assert!(!is_rule("all: include += a"));
    assert_eq!(recipe_on_the_line("all: include += a; b"), None);
    assert!(is_directive("include &: dep"));
    assert!(is_directive("-include : dep"));
    assert!(is_directive("vpath : src"));
    assert!(is_rule("include: dep"));
    assert_eq!(recipe_on_the_line("-include : dep; foo"), None);
    assert!(sets_one_variable("define FOO :="));
    assert!(sets_one_variable("override define FOO ="));
    assert!(is_directive("vpath#note"));
    assert_ne!(meaning_of("foo& : dep"), meaning_of("foo &: dep"));
    assert_ne!(meaning_of("foo! = echo hi"), meaning_of("foo != echo hi"));
    assert_ne!(meaning_of("foo+ = bar"), meaning_of("foo += bar"));
    assert_ne!(meaning_of("foo? = bar"), meaning_of("foo ?= bar"));
    assert_eq!(
        split_at_operator(r"foo\:: bar"),
        Some((r"foo\:", ":", " bar"))
    );
    assert_eq!(
        split_at_operator(r"foo\::: bar"),
        Some((r"foo\:", "::", " bar"))
    );
    assert!(is_rule("all: dep; FOO=1 echo hi"));
    assert_ne!(
        meaning_of("ifeq ((a, b), (a, b))"),
        meaning_of("ifeq ((a,b), (a, b))")
    );
    assert_eq!(meaning_of("ifeq ((a,b), c)"), meaning_of("ifeq ((a,b),c)"));
    assert_eq!(meaning_of("else ifeq (a, b)"), meaning_of("else ifeq(a,b)"));
    assert_ne!(
        meaning_of("all: $(subst _,  ,$(X))"),
        meaning_of("all: $(subst _, ,$(X))")
    );
    assert_eq!(meaning_of("include"), "include");
    assert_eq!(meaning_of("sinclude"), "-include");
    assert_eq!(as_make_joins(&format!("a  {SPLIT}  b")), "a b");
    assert_ne!(meaning_of("ifeq ( a,a)"), meaning_of("ifeq (a,a)"));
    assert_ne!(meaning_of("ifeq (a,a )"), meaning_of("ifeq (a,a)"));
    assert!(!is_rule("all: else := 1"));
    assert_eq!(recipe_on_the_line("all: else := a; b"), None);
    assert_ne!(meaning_of(r"foo\ : bar"), meaning_of(r"foo\:bar"));
    assert!(is_rule(&meaning_of(r"foo\ : bar")));
    assert_eq!(meaning_of(r"foo\\ : bar"), meaning_of(r"foo\\:bar"));
    assert_eq!(
        meaning_of("a.o: %.o: key=val # note"),
        meaning_of("a.o: %.o: key=val")
    );
    assert_ne!(
        meaning_of("a.o: %.o: foo = bar"),
        meaning_of("a.o: %.o: foo=bar")
    );
    assert_ne!(meaning_of("a.o: %.o: =foo"), meaning_of("a.o: %.o:=foo"));
    assert!(is_rule(&meaning_of("a.o: %.o: =foo")));
    assert_ne!(meaning_of("a.o: %.o: :foo"), meaning_of("a.o: %.o::foo"));
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep|dir"));
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep |dir"));
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep| dir"));
    assert_eq!(meaning_of("all: | dir"), meaning_of("all: |dir"));
    assert_eq!(
        meaning_of("a.o: %.o: %.c | dir"),
        meaning_of("a.o: %.o: %.c|dir")
    );
    assert_ne!(meaning_of("all: a|b|c"), meaning_of("all: a | b | c"));
    assert_eq!(
        meaning_of("vpath  %.c   src:lib"),
        meaning_of("vpath %.c src:lib")
    );
    assert_eq!(
        meaning_of("vpath\t%.c\tsrc:lib"),
        meaning_of("vpath %.c src:lib")
    );
    assert_ne!(
        meaning_of("vpath %.c $(subst _,  ,$(X))"),
        meaning_of("vpath %.c $(subst _, ,$(X))")
    );
    assert!(is_rule("all: dep key=val"));
    assert_eq!(
        recipe_on_the_line("all: dep key=val; echo hi"),
        Some(("all: dep key=val", " echo hi"))
    );
    assert!(is_rule("all: | key=val"));
    assert_eq!(
        recipe_on_the_line("all: | key=val; echo hi"),
        Some(("all: | key=val", " echo hi"))
    );
    assert_ne!(
        meaning_of("all: dep key=val"),
        meaning_of("all: dep key = val")
    );
    assert_eq!(
        meaning_of("all: dep key=val # note"),
        meaning_of("all: dep key=val")
    );
    assert_eq!(
        meaning_of("all: dep | key=val"),
        meaning_of("all: dep| key=val")
    );
    assert!(is_rule("t1 key=val: dep"));
    assert!(!is_variable("t1 key=val: dep"));
    assert_eq!(
        recipe_on_the_line("t1 key=val: dep; echo hi"),
        Some(("t1 key=val: dep", " echo hi"))
    );
    assert!(is_rule("t1 t2:=dep"));
    assert!(!is_variable("t1 t2:=dep"));
    assert_eq!(meaning_of("t1 t2:=dep"), meaning_of("t1 t2: =dep"));
    assert!(!is_variable("echo FOO=1"));
    assert!(is_variable("unexport = 1"));
    assert!(!is_variable("unexport FOO = 1"));
    assert!(is_rule("all: define FOO = 1"));
    assert!(!is_rule("all: define = 1"));
    assert!(is_condition("endif\r"));
    assert_eq!(meaning_of("sinclude\r"), "-include");
    let many_colons = ": ".repeat(20_000);
    assert!(!meaning_of(&many_colons).is_empty());
}
