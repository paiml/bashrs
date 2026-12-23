//! A command such as `export` or `unset` whose names come from a value (#1357).

use super::option_tests::run;
use super::purify_source;

/// These do the same in both shells, whether `purify` warns or not.
const SAME: &str = r#"
export $(printf 'A=1 B=two'); echo "[$A][$B]"
export $(printf 'A=1\nB=two\n' | xargs); echo "[$A][$B]"
printf 'A=1\nB=2\n' > e; export $(<e); echo "[$A][$B]"
printf 'A=1\n# note\nB=2\n' > e; export $(grep -v '^#' e | xargs); echo "[$A][$B]"
export `printf 'A=1 B=two'`; echo "[$A][$B]"
export $(printf 'A=1 B=two') C=3; echo "[$A][$B][$C]"
export "$(echo A=1)" $(echo B=2 C=3); echo "[$A][$B][$C]"
export $(echo 'A="x y"') 2>/dev/null; echo "[$A]"
v="A=1 B=2"; export $v; echo "[$A][$B]"
v="A=1 B=2"; command export $v; echo "[$A][$B]"
v="A=1 B=2"; eval "export $v"; echo "[$A][$B]"
v="E=1 F=2"; readonly $v; echo "[$E][$F]"
f() { export "$@"; echo "[$X][$Y]"; }; f X=1 Y=2
f() { export $@; echo "[$X][$Y]"; }; f X=1 Y=2
f() { export $*; echo "[$X][$Y]"; }; f X=1 Y=2
f() { export "$*"; echo "[$X][$Y]"; }; f X=1 Y=2
f() { export "X=$@"; echo "[$X]"; }; f a b
f() { export X="$@"; echo "[$X]"; }; f a b
f() { readonly "$@"; }; f E=1 F=2; echo "[$E][$F]"
f() { local "$@"; echo "[$X][$Y]"; }; f X=1 Y=2; echo "[${X-u}]"
f() { local $1; echo "[$X][$Y]"; }; f "X=1 Y=2"; echo "[${X-u}]"
f() { local $(printf 'M=1 N=2'); echo "[$M][$N]"; }; f; echo "[${M-u}]"
f() { declare $1; echo "[$X][$Y]"; }; f "X=1 Y=2"; echo "[${X-u}]"
f() { typeset "$@"; echo "[$X][$Y]"; }; f X=1 Y=2; echo "[${X-u}]"
n=X; f() { local $n=1; echo "[$X]"; }; f; echo "[${X-u}]"
v="A B"; A=1; B=2; unset $v; echo "[${A-u}][${B-u}]"
v="A B"; A=1; B=2; unset -v $v; echo "[${A-u}][${B-u}]"
f() { :; }; g() { :; }; v="f g"; unset -f $v; command -v f || echo gone
f() { unset "$@"; }; A=1; B=2; f A B; echo "[${A-u}][${B-u}]"
A=1; B=2; unset $(echo A B); echo "[${A-u}][${B-u}]"
A=1 B=2; unset {A,B}; echo "[${A-u}][${B-u}]"
p=A; A_X=3; export ${p}_X; sh -c 'echo "[$A_X]"'
export {http,https}_proxy=http://p:1; echo "$http_proxy $https_proxy"
printf 'A=1\nB=2\n' | { while read -r l; do export $l; done; echo "$A$B"; }
k=HOSTNAME; export "$k=web1"; echo "$HOSTNAME"
export $(echo HOSTNAME=web1); echo "$HOSTNAME"
echo HOSTNAME=web1 > conf; . ./conf; echo "$HOSTNAME"
e=HOSTNAME=web1; eval "$e"; echo "$HOSTNAME"
[[ $HOSTNAME == *"$HOSTNAME"* ]] && echo yes
case $HOSTNAME in $HOSTNAME) echo yes;; esac
A=1; k=A; v='a\tb'; export "$k=$v"; echo "$A"
A=1; v='A=a\tb'; export "$v"; echo "$A"
A=1; command export A='a\tb'; echo "$A"
A=1; command read -r A <<< 'a\tb'; echo "$A"
"#;

/// These can differ, and `purify` says so.
const WARNED: &str = r#"
k=A; v="1 2"; export $k=$v 2>/dev/null; echo "[$A]"
v="A=1 a-b C=3"; export $v 2>/dev/null; echo "[$A][$C]"
v="A a-b C"; A=1; C=3; unset $v 2>/dev/null; echo "[${A-u}][${C-u}]"
v=; export $v | head -n 1 | cut -c1-7
f() { export "$@"; }; f | head -n 1 | cut -c1-7
X=1; n=X; f() { local $n; echo "[${X-u}]"; }; f
X=1; n=X; f() { local "$n"; echo "[${X-u}]"; }; f
v=; f() { local X=1; local $v; echo end; }; f
f="a b"; echo x > $f; ls; echo end
f="a b"; echo x >> $f && echo written
f="a b"; echo x &> $f; ls; echo end
f="a b"; { echo x; } > $f; ls; echo end
f="*.txt"; echo x > a.txt; echo y > $f; cat a.txt
echo x > $(echo a b); ls; echo end
f() { echo x > "$@"; ls; echo end; }; f a b
"#;

fn is_same(script: &str) -> (bool, bool) {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("w");
    let source = format!("#!/bin/bash\n{script}\n");
    let purified = purify_source(&source).unwrap_or_else(|e| panic!("{script}: {e}"));
    let same = run("bash", &source, &dir) == run("sh", &purified.code, &dir);
    (same, !purified.warnings.is_empty())
}

/// F-PURIFY-025: a list of names stays a list. Quotes would make one name of it.
#[test]
fn falsify_PURIFY_025_a_list_of_names_stays_a_list() {
    let wrong: Vec<&str> = SAME
        .trim()
        .lines()
        .filter(|script| !is_same(script).0)
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let silent: Vec<&str> = WARNED
        .trim()
        .lines()
        .filter(|script| is_same(script) != (false, true))
        .collect();
    assert!(silent.is_empty(), "not warned:\n{}", silent.join("\n"));
}

#[test]
fn test_1357_a_list_of_names_gets_no_quotes() {
    let line = |script: &str| {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n")).expect(script);
        let last = purified.code.lines().last().map(str::to_string);
        (last.expect("a line"), purified.warnings.len())
    };
    let kept = [
        ("export $(cat .env)", "command export $(cat .env)", 2),
        ("unset $names", "command unset $names", 1),
        ("export \"$name=$x\"", "command export \"$name=$x\"", 0),
        ("export $name=$x", "command export \"$name\"=\"$x\"", 2),
        ("echo a >$file", "echo a >\"$file\"", 1),
        ("echo a >\"$file\"", "echo a >\"$file\"", 0),
    ];
    for (script, expected, warnings) in kept {
        assert_eq!(line(script), (expected.to_string(), warnings), "{script}");
    }
}
