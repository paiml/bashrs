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
    assert_eq!(recipe_on_the_line(r"all: a\;b"), Some((r"all: a\", "b")));
    assert_eq!(
        recipe_on_the_line(r"all: a\; echo IN_RECIPE"),
        Some((r"all: a\", " echo IN_RECIPE"))
    );
    assert_eq!(
        recipe_on_the_line(r"all: a\;b; echo hi"),
        Some((r"all: a\;b", " echo hi"))
    );
    assert_eq!(
        recipe_on_the_line(r"all: a\\; echo hi"),
        Some((r"all: a\\", " echo hi"))
    );
    assert_eq!(recipe_on_the_line(r"all: a\\\; echo hi"), None);
    assert_eq!(
        recipe_on_the_line(r"all: a\\\\\; echo hi"),
        Some((r"all: a\\\\\", " echo hi"))
    );
    assert_eq!(recipe_on_the_line(r"a\;b: dep"), None);
    assert_eq!(
        recipe_on_the_line(r"a\;b: dep; echo hi"),
        Some((r"a\;b: dep", " echo hi"))
    );
    assert_eq!(
        recipe_on_the_line(r"all: a\; echo hi # comment"),
        Some((r"all: a\", " echo hi "))
    );
    assert_eq!(
        recipe_on_the_line(r"all: \; echo 'a # b'"),
        Some((r"all: \", " echo 'a "))
    );
    assert_eq!(
        recipe_on_the_line(r"all: a\;b # c; echo hi"),
        Some((r"all: a\", "b "))
    );
    assert_eq!(
        recipe_on_the_line(r"all: a\; echo hi \# not_comment"),
        Some((r"all: a\", r" echo hi \# not_comment"))
    );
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
    assert_eq!(
        recipe_on_the_line("all: $(if ,${a,); @echo HI"),
        Some(("all: $(if ,${a,)", " @echo HI"))
    );
    assert_eq!(
        recipe_on_the_line("all: ${if ,$(a,}; @echo HI"),
        Some(("all: ${if ,$(a,}", " @echo HI"))
    );
    assert!(is_variable("$(if ,${a,FOO) := 2"));
    assert_eq!(
        strip_make_comment("FOO = $(a ${b) # comment"),
        "FOO = $(a ${b) "
    );
    assert!(is_variable("$(if ,${a(b}) : 1,FOO) := 2"));
    assert!(!is_rule("$(if ,${a(b}) : 1,FOO) := 2"));
    assert_eq!(
        recipe_on_the_line("all: $(if ,${a(b}) # 1,); @echo HI"),
        Some(("all: $(if ,${a(b}) # 1,)", " @echo HI"))
    );
    assert_eq!(
        recipe_on_the_line("all: $(if ,${a(b}); 1,); @echo HI"),
        Some(("all: $(if ,${a(b}); 1,)", " @echo HI"))
    );
    assert!(is_variable("$(if ,${a(b}) #,FOO) = 1"));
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
fn test_conditions_and_classifiers() {
    assert!(!is_rule("ifeq ($(URL),https://example.com)"));
    assert!(!is_variable("ifeq ($(OPT),a=b)"));
    assert!(is_variable("ifeq(a=b,c)"));
    assert_eq!(recipe_on_the_line("ifeq ($(A),foo:bar;baz)"), None);
}

#[test]
fn test_directives_grouped_targets_conditions_and_escapes() {
    assert!(!is_rule("vpath %.c src:lib"));
    assert_eq!(recipe_on_the_line("vpath %.c src:lib; extra"), None);
    assert!(!is_rule("sinclude C:/mk/defs.mk"));
    assert_eq!(split_at_operator("foo&:=bar"), Some(("foo&", ":=", "bar")));
    assert_eq!(split_at_operator(r"a\:=1"), Some((r"a\", ":=", "1")));
    assert_eq!(split_at_operator(r"a\=1"), Some((r"a\", "=", "1")));
    assert_eq!(
        split_at_operator(r"foo\:bar: baz"),
        Some((r"foo\:bar", ":", " baz"))
    );
    assert!(!is_condition("else(foo.o): foo.c"));
    assert!(is_rule("else(foo.o): foo.c"));
    assert!(is_variable("export = 1"));
    assert!(is_variable("override export = 1"));
    assert!(is_variable("$(strip $(VAR)) := 1"));
    assert!(!is_variable("echo FOO=1"));
    assert!(!is_directive("include += -Isrc"));
    assert!(is_variable("include += -Isrc"));
    assert!(!is_rule("all: include += a"));
    assert_eq!(recipe_on_the_line("all: include += a; b"), None);
    assert!(is_directive("include &: dep"));
    assert!(is_directive("-include : dep"));
    assert!(is_directive("vpath : src"));
    assert!(is_rule("include: dep"));
    assert_eq!(recipe_on_the_line("-include : dep; foo"), None);
    assert!(is_variable("define FOO :="));
    assert!(is_variable("override define FOO ="));
    assert!(is_directive("vpath#note"));
    assert_eq!(
        split_at_operator(r"foo\:: bar"),
        Some((r"foo\:", ":", " bar"))
    );
    assert_eq!(
        split_at_operator(r"foo\::: bar"),
        Some((r"foo\:", "::", " bar"))
    );
    assert!(is_rule("all: dep; FOO=1 echo hi"));
    assert_eq!(as_make_joins(&format!("a  {SPLIT}  b")), "a b");
    assert!(!is_rule("all: else := 1"));
    assert_eq!(recipe_on_the_line("all: else := a; b"), None);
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
    assert!(is_rule("t1 key=val: dep"));
    assert!(!is_variable("t1 key=val: dep"));
    assert_eq!(
        recipe_on_the_line("t1 key=val: dep; echo hi"),
        Some(("t1 key=val: dep", " echo hi"))
    );
    assert!(is_rule("t1 t2:=dep"));
    assert!(!is_variable("t1 t2:=dep"));
    assert!(is_variable("unexport = 1"));
    assert!(!is_variable("unexport FOO = 1"));
    assert!(!is_rule("all: define FOO = 1"));
    assert_eq!(recipe_on_the_line("all: define FOO = 1; echo hi"), None);
    assert!(!is_rule("all: define = 1"));
    for kw in ["else", "ifeq", "ifneq", "ifdef", "ifndef", "endif"] {
        assert!(!is_condition(&format!("{kw} := 1")));
        assert!(is_variable(&format!("{kw} := 1")));
    }
    assert!(is_rule("ifeq(foo.o): dep"));
    assert_eq!(
        recipe_on_the_line("ifeq(foo.o): dep; echo hi"),
        Some(("ifeq(foo.o): dep", " echo hi"))
    );
    assert!(is_variable("ifeq(foo.o) := 1"));
    assert_eq!(
        split_at_operator("foo bar &:: dep"),
        Some(("foo bar ", "&::", " dep"))
    );
    assert!(is_variable("foo&::=1"));
    assert!(!is_rule("a b &:: FOO = 1"));
    assert_eq!(recipe_on_the_line("a b &:: FOO = 1; echo hi"), None);
    for d in [
        "export a:b",
        "export : b",
        "unexport a:b",
        "undefine a:b",
        "define a:b",
        "override define a:b",
        "private define a:b",
        "export define a:b",
        "override undefine a:b",
        "private undefine a:b",
        "export undefine a:b",
    ] {
        assert!(!is_rule(d), "{d} should not be a rule");
    }
    assert_eq!(recipe_on_the_line("export a:b; echo RAN"), None);
    assert!(is_rule("export: b"));
    assert!(is_rule("override define: b"));
    assert!(is_rule("override export a:b"));
    assert!(is_rule("override unexport define a:b"));
    assert_eq!(
        recipe_on_the_line("override unexport define a:b; echo RAN"),
        Some(("override unexport define a:b", " echo RAN"))
    );
    assert!(is_rule("private unexport define a:b"));
    assert!(is_rule("override unexport undefine a:b"));
    assert!(is_rule("private unexport undefine a:b"));
    assert!(!is_rule("unexport define a:b"));
    assert!(is_rule(r"all: a\#b=1"));
    assert_eq!(
        recipe_on_the_line(r"all: a\#b=1; @echo HI"),
        Some((r"all: a\#b=1", " @echo HI"))
    );
    assert!(!is_variable(r"a\#b=1: dep"));
    assert!(is_rule(r"a\#b=1: dep"));
    assert_eq!(
        recipe_on_the_line(r"a\#b=1: dep; @echo HI"),
        Some((r"a\#b=1: dep", " @echo HI"))
    );
    assert!(!is_variable(r"a\#b = 1"));
    assert!(is_variable("$(if $(X),#,FOO) = 1"));
    assert!(!is_rule("all: undefine FOO = 1"));
    assert_eq!(recipe_on_the_line("all: undefine FOO = 1; echo hi"), None);
    assert!(!is_rule("all: private undefine FOO = 1"));
    assert!(is_variable("undefine = 1"));
    assert!(is_variable("override undefine = 1"));
    assert!(!is_variable("undefine FOO = 1"));
    assert!(is_directive("load a:b"));
    assert!(is_directive("-load a:b"));
    assert!(is_directive("-load#note"));
    assert!(!is_rule("-load a:b"));
    assert_eq!(recipe_on_the_line("-load a:b; echo RAN"), None);
    assert_eq!(recipe_on_the_line("load a:b; @echo RAN"), None);
    assert!(is_variable("load := 1"));
    assert!(is_variable("-load := 1"));
    assert!(!is_directive("load := 1"));
    assert!(!is_directive("-load := 1"));
    assert!(is_rule("load: dep"));
    assert!(is_rule("-load: dep"));
    assert_eq!(
        scan_depth_zero(r"a \|b", |at, c| (c == '|').then_some(at)),
        None
    );
    assert_eq!(
        scan_depth_zero(r"a \\|b", |at, c| (c == '|').then_some(at)),
        Some(4)
    );
    assert!(is_condition("endif\r"));
}
