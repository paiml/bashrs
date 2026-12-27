// SC2198: Arrays don't work as operands in [ ]
//
// `[ ]` compares strings. An array without an index is only its first element there, and
// "${array[@]}" is as many words as the array has.
//
// Only a declaration makes a name an array (#1447): `ids=$1; [ -n "$ids" ]` is a string.
//
// Examples (after `array=(a b)`):
// Bad:
//   [ -n "$array" ]            # Only checks the first element
//   [ -n "${array[@]}" ]       # Too many arguments
//
// Good:
//   [ -n "${array[0]}" ]       # Explicitly check first element
//   [ "${#array[@]}" -gt 0 ]   # Check array length

use crate::linter::arrays;
use crate::linter::shell_words::{Expansion, Script, ScriptCommand};
use crate::linter::{Diagnostic, LintResult, Severity, Span};
use std::collections::HashSet;

fn is_single_bracket(c: &ScriptCommand) -> bool {
    c.is_named("[") || c.is_named("test")
}

/// `$x` or `${x}` of an array, or `${x[@]}` of anything.
fn is_array_operand(e: &Expansion, arrays: &HashSet<String>) -> bool {
    let body = e.text.trim_start_matches(['$', '{']).trim_end_matches('}');
    match body.strip_prefix(e.name.as_str()) {
        Some("") => arrays.contains(&e.name),
        Some(rest) => rest.starts_with("[@]"),
        None => false,
    }
}

pub fn check(source: &str) -> LintResult {
    let mut result = LintResult::new();
    let script = Script::new(source);
    let arrays = arrays::declared(&script);

    for c in script.code().filter(|c| is_single_bracket(c)) {
        let mut operands = c.words().iter().flat_map(|w| &w.expansions);
        let Some(e) = operands.find(|e| is_array_operand(e, &arrays)) else {
            continue;
        };
        let (line, start) = script.position(e.col - 1);
        result.add(Diagnostic::new(
            "SC2198",
            Severity::Warning,
            format!(
                "Arrays don't work as scalars in [ ]. Use [ -n \"${{{0}[0]}}\" ] for first element or [ \"${{#{0}[@]}}\" -gt 0 ] for any",
                e.name
            ),
            Span::new(line, start, line, start + e.text.len()),
        ));
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sc2198_array_in_test() {
        let code = "items=(a b)\n[ -n $items ]";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "SC2198");
        assert_eq!(result.diagnostics[0].severity, Severity::Warning);
        assert!(result.diagnostics[0].message.contains("Arrays"));
    }

    #[test]
    fn test_sc2198_array_comparison() {
        let code = "files=(a b)\n[ $files = \"test\" ]";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2198_array_empty_check() {
        let code = "declare -a paths\n[ -z $paths ]";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2198_with_index_ok() {
        let code = r#"[ -n "${items[0]}" ]"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2198_with_at() {
        // As many operands as the array has elements: `[: too many arguments`.
        let code = r#"[ -n "${items[@]}" ]"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 1);
    }

    #[test]
    fn test_sc2198_double_bracket_ok() {
        let code = "items=(a b)\n[[ -n $items ]]";
        let result = check(code);
        // Double brackets handle arrays better
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2198_singular_var_ok() {
        let code = r#"[ -n $item ]"#;
        let result = check(code);
        // Singular name, likely not an array
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2198_array_length_ok() {
        let code = r#"[ ${#items[@]} -gt 0 ]"#;
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 0);
    }

    #[test]
    fn test_sc2198_multiple_arrays() {
        let code = "files=(a)\npaths=(b)\n[ -n $files ] && [ -n $paths ]\n";
        let result = check(code);
        assert_eq!(result.diagnostics.len(), 2);
    }

    /// #1447. A name says nothing about the type.
    #[test]
    fn test_1447_sc2198_names_are_no_declarations() {
        let code = "ids=$1\n[ -n \"$ids\" ]\n[ $my_array ]\n[ $data_list ]\n[ -z $paths ]\n";
        assert_eq!(check(code).diagnostics.len(), 0);
        let declared = format!("my_array=(a)\nreadarray -t data_list < f\nread -ra ids\n{code}");
        let result = check(&declared);
        let lines: Vec<_> = result
            .diagnostics
            .iter()
            .map(|d| d.span.start_line)
            .collect();
        assert_eq!(lines, [5, 6, 7]);
    }
}
