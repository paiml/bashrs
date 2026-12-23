//! Whether two scripts are the same but for their layout.

use crate::bash_parser::shell_ast::Node;
use serde_json::Value;

/// Compares the syntax trees, and the here-documents as written: the tree does
/// not hold the text of a quoted one.
pub(super) fn same_script(
    before_source: &str,
    before: &[Node],
    after_source: &str,
    after: &[Node],
) -> bool {
    // The tree shows `|&` as `|`.
    let both = |source: &str| source.matches("|&").count();
    if both(before_source) != both(after_source) {
        return false;
    }
    match (tree(before_source, before), tree(after_source, after)) {
        (Some(before), Some(after)) => before == after,
        _ => false,
    }
}

fn tree(source: &str, nodes: &[Node]) -> Option<Value> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut tree = serde_json::to_value(nodes).ok()?;
    strip(&mut tree, &lines);
    Some(tree)
}

/// Remove what the layout may change: places, and the source text of what is
/// also in the tree in parsed form.
fn strip(value: &mut Value, lines: &[&str]) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| strip(item, lines)),
        Value::Object(map) => {
            let number = |key: &str| {
                let n = map.get(key).and_then(Value::as_u64)?;
                usize::try_from(n).ok()
            };
            if let (Some(first), Some(count)) = (number("line"), number("lines")) {
                let body = lines.iter().skip(first.saturating_sub(1)).take(count + 1);
                let body: Vec<Value> = body.map(|l| Value::from(*l)).collect();
                map.insert("written".to_string(), Value::from(body));
            }
            if is_reparsed(map) {
                map.remove("raw");
            }
            for key in ["line", "end_line", "text", "wrappers", "embedded"] {
                map.remove(key);
            }
            map.iter_mut()
                .filter(|(key, _)| key.as_str() != "written")
                .for_each(|(_, item)| strip(item, lines));
        }
        _ => {}
    }
}

/// `$(...)` and `<(...)`, whose commands are laid out too
fn is_reparsed(map: &serde_json::Map<String, Value>) -> bool {
    let is = |key: &str, value: Value| map.get(key) == Some(&value);
    is("kind", "proc_subst".into())
        || (is("kind", "cmd_subst".into()) && is("backtick", false.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bash_parser::shell_parse::parse_script;

    fn same(a: &str, b: &str) -> bool {
        same_script(a, &parse_script(a).unwrap(), b, &parse_script(b).unwrap())
    }

    #[test]
    fn test_1358_layout_is_not_a_difference() {
        assert!(same("if a; then b; fi", "if a\nthen\n  b\nfi\n"));
        assert!(same("x=$(a; b)", "x=$(\n  a\n  b\n)"));
        assert!(same("cat <<'E'\n x\nE", "  cat   <<'E'\n x\nE\n"));
    }

    #[test]
    fn test_1358_any_other_change_is_a_difference() {
        for (a, b) in [
            ("echo $x", "echo \"$x\""),
            ("a >f", "a"),
            ("a &", "a"),
            ("a | b", "a |& b"),
            ("(a)", "{ a; }"),
            ("echo '$x'", "echo \"$x\""),
            ("echo $((x + 1))", "echo $((x+1))"),
            ("echo `a  b`", "echo `a b`"),
            ("cat <<'E'\n x\nE", "cat <<'E'\nx\nE"),
            ("cat <<E\n$x \nE", "cat <<E\n$x\nE"),
            ("a; b", "a && b"),
            ("[ -f x ]", "[[ -f x ]]"),
        ] {
            assert!(!same(a, b), "{a}  and  {b}");
        }
    }
}
