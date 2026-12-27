use super::{declared, is_name};
use crate::linter::shell_words::Script;

fn names(source: &str) -> Vec<String> {
    let mut out: Vec<String> = declared(&Script::new(source)).into_iter().collect();
    out.sort();
    out
}

#[test]
fn test_1447_declarations() {
    assert_eq!(names("a=(1 2)\nb+=(3)\nc=(\n1\n)"), ["a", "b", "c"]);
    assert_eq!(names("a[1]=x\nb[$i]=y"), ["a", "b"]);
    assert_eq!(
        names("declare -a a b=1\nlocal -A c\ntypeset -ra d"),
        ["a", "b", "c", "d"]
    );
    assert_eq!(names("readonly -a a=(1)\nexport -a b"), ["a", "b"]);
    assert_eq!(names("mapfile -t a\nreadarray b < f"), ["a", "b"]);
    assert_eq!(
        names("read -a a\nread -ra b c\nIFS=, read -r -a d"),
        ["a", "b", "d"]
    );
}

#[test]
fn test_1447_no_declarations() {
    for source in [
        "a=1",
        "a=\"(1)\"",
        "a= b",
        "a[1] (b)",
        "[ a[1] = b ]",
        "echo a:b]=c",
        "echo a (b)",
        "ids=$1",
        "declare a",
        "declare -r a=1",
        "read -r a",
        "read a",
        "read a -a",
        "read -a",
        "f() { :; }",
        "[ $a = (b) ]",
        "echo 'a=(1)'",
        "# a=(1)",
    ] {
        assert!(names(source).is_empty(), "{source}: {:?}", names(source));
    }
}

#[test]
fn test_1447_is_name() {
    assert!(["a", "_", "A_1"].iter().all(|n| is_name(n)));
    assert!(!["", "1a", "a-b", "a b", "\u{e9}"]
        .iter()
        .any(|n| is_name(n)));
}
