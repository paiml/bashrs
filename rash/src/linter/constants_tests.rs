//! What proves a value constant (#1469, #1470).

use super::Constants;
use crate::linter::shell_words::Script;

/// Is `text` on the last line of `source` proven constant?
fn proven(source: &str) -> bool {
    let script = Script::new(source);
    let at = source.rfind('\n').map_or(0, |i| i + 1);
    Constants::new(&script).proves(&script, &source[at..], at)
}

fn all(expected: bool, sources: &[&str]) {
    for source in sources {
        assert_eq!(proven(source), expected, "{source}");
    }
}

#[test]
fn test_1469_constant_values() {
    all(
        true,
        &[
            "x a",
            "a=1\nx $a",
            "a=1\nx ${a}/b",
            "a='1 2'\nx \"$a\"",
            "a=1\nb=$a/c\nx $b",
            "a=1\nb=${a}\nx $b",
            "a=1\nb=/$a\nx $b",
            "a=1\na=2\nx $a",
            "a=1\na=$a/b\nx $a",
            "export a=1\nx $a",
            "readonly a=1\nx $a",
            "a=1; export a\nx \\$b",
            "f() {\n a=1\n x $a",
            "a=1\nif y; then\n x $a",
            "a=1\nsource lib.sh\nx $a",
            "d=$(cd \"$(dirname \"$0\")\" && pwd)\nx $d",
            "d=\"$(dirname \"$(readlink -f \"$0\")\")\"\nx $d",
            "d=$(cd \"$(dirname \"${BASH_SOURCE[0]}\")/..\" && pwd -P)\nx $d",
            "a=/opt\nd=$(dirname \"$a\")\nx $d",
        ],
    );
}

#[test]
fn test_1469_unproven_values() {
    all(
        false,
        &[
            "x $a",
            "x $1",
            "x $@",
            "x $(b)",
            "x `b`",
            "a=1\nx ${a:-$b}",
            "a=1\nx ${a[1]}",
            "a=1\nx $a$b",
            "a=$1\nx $a",
            "a=$b\nx $a",
            "a=$a\nx $a",
            "d=$(dirname \"$d\")\nx $d",
            "a=${b:-1}\nx $a",
            "a=1\nb=${a:-$1}\nx $b",
            "a=1\nb=${a:-`c`}\nx $b",
            "d=$(dirname \"$0\")$1\nx $d",
            "d=$(dirname \"$0\")$(b)\nx $d",
            "a=$(b)\nx $a",
            "a=`b`\nx $a",
            "a=1\na=$1\nx $a",
            "b=$1\na=$b\nx $a",
            "a=(1 2)\nx $a",
            "a=1\na+=$1\nx $a",
            "a=1\na[1]=$1\nx $a",
            "d=$(pwd)\nx $d",
            "d=$(cd .. && pwd)\nx $d",
            "d=$(realpath .)\nx $d",
            "d=$(cd \"$1\" && pwd)\nx $d",
            "d=$(cat \"$0\")\nx $d",
            "d=$(dirname \"$0\"; cat f)\nx $d",
        ],
    );
}

/// An assignment that may not have run proves nothing: the name can come from the environment.
#[test]
fn test_1469_an_assignment_must_come_first() {
    all(
        false,
        &[
            "x $a\na=1\nf() { x $a; }; x $b",
            "if y; then a=1; fi\nx $a",
            "y && a=1\nx $a",
            "(a=1)\nx $a",
            "f() { a=1; }\nx $a",
            "a=1 y\nx $a",
            "y | a=1\nx $a",
            "a=1 &\nx $a",
            "sh -c 'a=1; b'\nx $a",
        ],
    );
    // The place that counts is that of the `$`, not of the line.
    let source = "a long first line\nx $a\na=1\n";
    let script = Script::new(source);
    assert!(!Constants::new(&script).proves(&script, "x $a", 18));
    let source = "x $a\na=1\n";
    let script = Script::new(source);
    let constants = Constants::new(&script);
    assert!(!constants.proves(&script, "x $a", 0));
    assert!(constants.is_proven(&script, "a", source.len()));
}

#[test]
fn test_1469_other_ways_to_write_a_name() {
    for writer in [
        "read a",
        "read -r b a",
        "IFS= read -r a",
        "mapfile a",
        "readarray -t a",
        "getopts x a",
        "printf -v a %s x",
        "read -r \"$1\"",
        "read -r $1",
        "declare \"$1\"",
        "declare \"a=$1\"",
        "export `b`",
        "printf -v \"$1\" %s x",
        "declare -n b=a; b=$1",
        "trap \"a=\\$1\" EXIT",
        "trap \"c; a=\\$1\" EXIT",
        "trap 'c; a=$1' EXIT",
        "printf -va %s x",
        "let a=2",
        "let a++",
        "unset a",
        "for a in x; do :; done",
        "select a in x; do :; done",
        ": ${a:=x}",
        ": ${a=x}",
        "((a++))",
        "b=$((a=2))",
        "declare a",
        "local a",
        "eval x",
        "y && eval x",
    ] {
        let source = format!("a=1\n{writer}\nx $a");
        assert!(!proven(&source), "{writer}");
    }
    // `=` in an argument is no assignment.
    assert!(!proven("a=1\nenv a=2 y\necho b=2\nx $b"));
    assert!(!proven("export b\nx $b"));
    // An empty value is a value; a list is not.
    assert!(proven("a=\nx $a"));
    assert!(proven("a=b\n(c)\nx $a"));
    assert!(!proven("a=()\nx $a"));
    assert!(!proven("a=1\nb=() a=\"$1\"\nx $a"));
    assert!(!proven("a=1\nb=(1) a=\"$1\"\nx $a"));
    for other in [
        "read b",
        "printf %s a",
        "echo a",
        "printf -v b %s x",
        "printf \"$1\"",
        "trap \"b_a=\\$1\" EXIT",
        "export a",
    ] {
        let source = format!("a=1\n{other}\nx $a");
        let expected = !matches!(other, "printf %s a" | "export a");
        // `printf` and a bare `export` count as writers of every name they mention.
        assert_eq!(proven(&source), expected, "{other}");
    }
}
