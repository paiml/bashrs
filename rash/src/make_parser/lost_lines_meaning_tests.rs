use super::super::lost_lines_parse::is_rule;
use super::*;

#[test]
fn test_meaning_of_preserves_function_call_with_hash_and_blanks() {
    let line = "$(info Usage: make build      # compile)";
    assert_eq!(meaning_of(line), line);
}

#[test]
fn test_meaning_of_conditions_comments_and_variables() {
    assert_eq!(meaning_of("endif#note"), "endif");
    assert_eq!(meaning_of("ifeq (a, b) # note: x, y"), "ifeq (a,b)");
    assert_eq!(meaning_of("include foo.mk # optional"), "include foo.mk");
    assert_eq!(meaning_of("sinclude foo.mk # optional"), "-include foo.mk");
    assert_eq!(meaning_of("all: dep # note: x"), "all:dep");
    assert_eq!(meaning_of("VAR := val#note"), "VAR:=val");
    assert_eq!(meaning_of("VAR = # empty"), "VAR=");
    assert_eq!(meaning_of("VAR := val # note"), "VAR:=val ");
    assert_eq!(meaning_of("all: CFLAGS += -O2 # opt"), "all: CFLAGS+=-O2 ");
    for kw in ["else", "ifeq", "ifneq", "ifdef", "ifndef", "endif"] {
        assert_eq!(
            meaning_of(&format!("{kw} := 1")),
            meaning_of(&format!("{kw}:=1"))
        );
        assert_ne!(
            meaning_of(&format!("{kw} := val # note")),
            meaning_of(&format!("{kw} := val"))
        );
    }
    assert_ne!(
        meaning_of("all: define FOO := 1 # comment"),
        meaning_of("all: define FOO := 1")
    );
    assert_ne!(
        meaning_of("all: undefine FOO := 1 # comment"),
        meaning_of("all: undefine FOO := 1")
    );
}

#[test]
fn test_meaning_of_directives_grouped_targets_pipes_and_escapes() {
    assert_eq!(
        meaning_of("vpath %.c src:lib:extra"),
        "vpath %.c src:lib:extra"
    );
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
    assert_ne!(meaning_of("foo& : dep"), meaning_of("foo &: dep"));
    assert_eq!(meaning_of("foo&:: dep"), meaning_of("foo &:: dep"));
    assert_ne!(meaning_of("foo&:: dep"), meaning_of("foo& :: dep"));
    assert_ne!(meaning_of("foo! = echo hi"), meaning_of("foo != echo hi"));
    assert_ne!(meaning_of("foo+ = bar"), meaning_of("foo += bar"));
    assert_ne!(meaning_of("foo? = bar"), meaning_of("foo ?= bar"));
    assert_ne!(
        meaning_of("ifeq ((a, b), (a, b))"),
        meaning_of("ifeq ((a,b), (a, b))")
    );
    assert_eq!(meaning_of("ifeq ((a,b), c)"), meaning_of("ifeq ((a,b),c)"));
    assert_eq!(
        meaning_of("else ifeq (a, b)"),
        meaning_of("else  ifeq (a,b)")
    );
    assert_ne!(
        meaning_of("all: $(subst _,  ,$(X))"),
        meaning_of("all: $(subst _, ,$(X))")
    );
    assert_eq!(meaning_of("include"), "include");
    assert_eq!(meaning_of("sinclude"), "-include");
    assert_eq!(meaning_of("sinclude\r"), "-include");
    assert_ne!(meaning_of("ifeq ( a,a)"), meaning_of("ifeq (a,a)"));
    assert_ne!(meaning_of("ifeq (a,a )"), meaning_of("ifeq (a,a)"));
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
    assert_eq!(meaning_of("a.o: %.o: :foo"), meaning_of("a.o: %.o::foo"));
    assert_ne!(meaning_of("a.o: %.o:: %.c"), meaning_of("a.o: %.o::%.c"));
    assert_ne!(
        meaning_of("a.o& : %.o&: %.c"),
        meaning_of("a.o& : %.o &: %.c")
    );
    assert_eq!(
        meaning_of("a.o& : %.o&: %.c"),
        meaning_of("a.o& : %.o& : %.c")
    );
    assert_ne!(
        meaning_of("a.o& : %.o&:: %.c"),
        meaning_of("a.o& : %.o&::%.c")
    );
    assert_ne!(
        meaning_of("a.o& : %.o&:: %.c"),
        meaning_of("a.o& : %.o &:: %.c")
    );
    assert_ne!(
        meaning_of("ifeq (${(}, ${)}, $(X))"),
        meaning_of("ifeq (${(},${)}, $(X))")
    );
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep|dir"));
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep |dir"));
    assert_eq!(meaning_of("all: dep | dir"), meaning_of("all: dep| dir"));
    assert_eq!(meaning_of("all: | dir"), meaning_of("all: |dir"));
    assert_eq!(
        meaning_of("a.o: %.o: %.c | dir"),
        meaning_of("a.o: %.o: %.c|dir")
    );
    assert_ne!(meaning_of("all: a|b|c"), meaning_of("all: a | b | c"));
    assert_ne!(meaning_of(r"all: a \|b"), meaning_of(r"all: a \| b"));
    assert_eq!(
        meaning_of(r"all: a \| b | dir"),
        meaning_of(r"all: a \| b |dir")
    );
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
    assert_eq!(meaning_of("t1 t2:=dep"), meaning_of("t1 t2: =dep"));
    assert_ne!(meaning_of("export a:b"), meaning_of("export a : b"));
    let many_colons = ": ".repeat(20_000);
    assert!(!meaning_of(&many_colons).is_empty());
}
