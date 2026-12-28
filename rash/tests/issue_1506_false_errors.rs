//! #1506: SC1028, SC1041, SC2105 and SC2135 report no error in a correct script.
//!
//! Contract: `.pmat-work/1506/contract.json`.

use bashrs::linter::rules::lint_shell;

/// The lines that `code` reports.
fn lines(code: &str, script: &str) -> Vec<usize> {
    let found = lint_shell(&format!("#!/bin/sh\n{script}\n")).diagnostics;
    let of_code = found.iter().filter(|d| d.code == code);
    of_code.map(|d| d.span.start_line).collect()
}

#[test]
fn test_1506_correct_lines_are_quiet() {
    let correct = [
        ("SC1028", "if [ $(((i + j) % 3)) -eq 0 ]; then echo a; fi"),
        ("SC1028", "[ $(((i + j + k) % (7 - 1))) -eq 0 ] && echo a"),
        (
            "SC1028",
            "[ \"$(echo \"$(( (1 + 2) * 3 ))\")\" = 9 ] && echo a",
        ),
        ("SC1028", "[ \"$(echo \"(\")\" = \"(\" ] && echo a"),
        (
            "SC1041",
            "echo $(((val << shift | val >> 8 - shift) & 255))",
        ),
        ("SC1041", "hash=$((hash + (hash << 3 & 2147483647)))"),
        ("SC1041", "cat <<EOF > EOF.txt\na\nEOF"),
        ("SC2105", "for i in 1 2; do\ndone='1'\nbreak\ndone"),
        ("SC2105", "for i in 1 2; do\necho done\nbreak\ndone"),
        (
            "SC2105",
            "for i in 1 2; do\n[ \"$done\" = 1 ] && break\nbreak\ndone",
        ),
        (
            "SC2135",
            "out=\"$(sh '-c' 'for f in *.sh; do if [ -f \"$f\" ]; then echo \"$f\"; fi; done')\"",
        ),
        ("SC2135", "x=$(echo 'wait for it, then go')"),
    ];
    for (code, script) in correct {
        assert_eq!(lines(code, script), [0_usize; 0], "{code}: {script}");
    }
}

#[test]
fn test_1506_real_defects_are_still_reported() {
    let wrong: [(&str, &str, &[usize]); 11] = [
        ("SC1028", "[ (1) = 1 ]", &[2, 2]),
        ("SC1028", "[ $((1 + 1)) = (2) ]", &[2, 2]),
        ("SC1028", "[ $(((1 + 1) * 2)) = 4 -a (2) ]", &[2, 2]),
        ("SC1028", "[ \"$(echo \")\")\" = 1 -a (2) ]", &[2, 2]),
        ("SC1041", "cat <<EOF text EOF", &[2]),
        ("SC1041", "echo $((1 << 2)); cat <<EOF text EOF", &[2]),
        ("SC1041", "echo $(((a + (b)) * 2)); cat <<EOF EOF", &[2]),
        ("SC2105", "for i in 1; do :; done\nbreak", &[3]),
        ("SC2105", "for i in 1; do\n:\ndone > f\nbreak", &[5]),
        ("SC2105", "done='1'\nbreak", &[3]),
        ("SC2135", "sh -c 'for a in b; then c; done'", &[2]),
    ];
    for (code, script, expected) in wrong {
        assert_eq!(lines(code, script), expected, "{code}: {script}");
    }
}
