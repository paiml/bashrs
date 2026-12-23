//! A command such as `export` or `unset` whose names come from a value (#1357).

use super::handed_on_tests::others;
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

/// F-PURIFY-025: a list of names stays a list. Quotes would make one name of it.
#[test]
fn falsify_PURIFY_025_a_list_of_names_stays_a_list() {
    let others = others(&[("same", SAME), ("warned", WARNED)]);
    assert!(others.is_empty(), "{}", others.join("\n"));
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

/// `$(seq 5)` and `$(pgrep x)` print a list. As arguments they keep their form.
const PRINTED_SAME: &str = r#"
printf 'a%.0s' $(seq 1 5); echo
s="$(printf 'a%.0s' $(seq 1 5))"; echo "$s"
printf 'a%.0s' `seq 1 5`; echo
echo $(seq 3)
echo $(seq 3) $(seq 2)
echo "x" $(seq 3)
set -- $(seq 4); echo $#
f() { echo "$#"; }; f $(seq 4)
f() { echo "$#"; }; f $(seq 0)
f() { "$@"; }; f echo $(seq 3)
IFS=,; f() { echo "$#"; }; f $(seq 3)
IFS=,; echo $(seq -s, 3)
kill $(pgrep no-such-program) 2>/dev/null; echo $?
[ $(seq 1) -eq 1 ] && echo yes
[ -n $(pgrep no-such-program) ] && echo yes
x=$(seq 3); echo "$x"
x="$(seq 3)"; echo "$x"
local_() { local x=$(seq 3); echo "$x"; }; local_
export x=$(seq 3); echo "$x"
for i in $(seq 3); do echo "$i"; done
case $(seq 1) in 1) echo one;; esac
seq() { echo 'a\tb'; }; echo $(seq)
printf '%s\n' $(seq 3 | cat)
printf '%s\n' $(seq 3; seq 2)
printf '%s\n' $(command seq 3)
printf '%s\n' $(FOO=1 seq 3)
cat <<< $(seq 3)
echo $(seq 3) > $(seq 1); cat 1
printf '%s\n' $(seq 3) "$HOME" | wc -l
echo $(seq "$(echo -e '3')")
f() { echo $(seq "$1"); }; f 3
"#;

/// Here they get quotes, and `purify` says so.
const PRINTED_WARNED: &str = r#"
echo -n $(seq 3)
echo -e "x\t" $(seq 3)
echo x$(seq 3)
seq() { echo '*'; }; echo > a; echo $(seq)
printf '%s ' $(seq 2){a,b}; echo
echo -e "x\t" `seq 2`
x='a\tb'; echo "$x" $(seq 3)
echo $(seq 3) "$(date +%Y | cut -c1)"
echo -n "$(seq 3)" $(seq 2)
echo $(seq 3)$(seq 2)
"#;

#[test]
fn test_1357_a_list_that_a_command_prints_stays_a_list() {
    let others = others(&[("same", PRINTED_SAME), ("warned", PRINTED_WARNED)]);
    assert!(others.is_empty(), "{}", others.join("\n"));
    let line = |script: &str| {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n")).expect(script);
        let last = purified.code.lines().last().map(str::to_string);
        (last.expect("a line"), purified.warnings.len())
    };
    for (script, expected, warnings) in [
        ("printf 'a%.0s' $(seq 5)", "printf 'a%.0s' $(seq 5)", 0),
        ("kill `pgrep x`", "kill $(pgrep x)", 0),
        ("echo $(seq 5)", "echo $(seq 5)", 0),
        ("kill $(pidof x)", "kill \"$(pidof x)\"", 1),
    ] {
        assert_eq!(line(script), (expected.to_string(), warnings), "{script}");
    }
}
