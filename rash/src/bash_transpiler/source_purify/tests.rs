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
