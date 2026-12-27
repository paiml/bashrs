use super::read_commands;

fn found(source: &str) -> Vec<(usize, usize, String, Option<String>, bool)> {
    let reads = read_commands(source).into_iter();
    reads
        .map(|r| (r.line, r.col, r.flags, r.name, r.has_arguments))
        .collect()
}

fn flags(source: &str) -> String {
    found(source).remove(0).2
}

#[test]
fn test_1454_where_and_what() {
    let name = Some("x".to_string());
    assert_eq!(found("read x"), [(1, 1, String::new(), name.clone(), true)]);
    assert_eq!(
        found("ls\nwhile IFS= read -r x; do :; done"),
        [(2, 12, "r".into(), None, true)]
    );
    assert_eq!(found("read"), [(1, 1, String::new(), None, false)]);
    assert_eq!(
        found("a | read x"),
        [(1, 5, String::new(), name.clone(), true)]
    );
    assert_eq!(
        found("sh -c 'ls; read x'"),
        [(1, 12, String::new(), name, true)]
    );
    assert_eq!(found("read \"$x\"")[0].3, None);
}

#[test]
fn test_1454_the_word_alone_reads_nothing() {
    for source in [
        "echo read x",
        "echo 'cannot read x'",
        "chmod +read f",
        "# read x",
        "cat <<E\nread x\nE",
        "x='ls; read y'",
        "reader x",
        "yq read x",
    ] {
        assert!(found(source).is_empty(), "{source}");
    }
}

#[test]
fn test_1454_options() {
    assert_eq!(flags("read -r x"), "r");
    assert_eq!(flags("read -rs -n 1 x"), "rsn");
    assert_eq!(flags("read -n1 -r x"), "nr");
    assert_eq!(flags("read -p '-r' x"), "p");
    assert_eq!(flags("read -pr x"), "p");
    assert_eq!(flags("read -t 5 -r x"), "tr");
    assert_eq!(flags("read -- -r"), "");
    assert_eq!(flags("read x -r"), "");
}
