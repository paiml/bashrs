//! F-PURIFY-026: commands that the script does not spell out.
//!
//! `$SUDO rm x` and `$E x` get the command from a value, `run rm x` with
//! `run() { "$@"; }` or `run() { cmd=$1; shift; "$cmd" "$@"; }` runs it later,
//! and `eval` and `trap` hold it in a string.

use super::option_tests::run;
use super::{purify_source, SourceError};

/// The purified script does the same. One script on each line, with `\n` for a new line.
const SAME: &str = r##"
run() { "$@"; }; run echo a "b  c"; run; echo "$?"
run() { $@; }; run echo a "b  c"
run() { $*; }; run echo a "b  c"
run() { "$*"; }; run echo 2>/dev/null; echo "$?"
run() { "$1" x; }; run echo
run() { $1 x; }; run echo
run() { $1 x; }; run "echo a"
run() { "$@" && echo ok || echo no; }; run true; run false; run
run() { if "$@"; then echo ok; else echo no; fi; }; run true; run false; run
run() { ! "$@"; }; run true; echo "$?"; run; echo "$?"
run() { x=$("$@"); echo "[$x] $?"; }; run echo a; run false; run
run() { "$@" | cat; }; run echo a; run
run() { "$@" > out; cat out; }; run echo a; run; echo "$?"
run() { command "$@"; }; run echo a; run; echo "$?"
run() { ( exec "$@" ); echo "$?"; }; run echo a; run false; run
run() { env "$@" | head -n 1 >/dev/null; echo "$?"; }; run true; run
run() { X=1 "$@"; }; run sh -c 'echo "$X"'; X=5; run; echo "$X"
run() { X=1 "$@"; echo "[$X]"; }; X=0; run true; run; run :
run() { "$@" 2>/dev/null || echo "failed $?"; }; run nosuchcmd; run
run() { eval "$@"; }; run 'echo a;' 'echo b'; run; echo "$?"
run() { eval "$*"; }; run 'echo a;' 'echo b'
cmd=echo; $cmd a b; "$cmd" a b
cmd="echo -n"; $cmd a; echo
cmd=; $cmd echo a
cmd=; "$cmd" echo a 2>/dev/null; echo "$?"
$(echo echo) a b
$(echo) echo a
`echo echo` a b
$(true) ; echo "$?"
$(false) ; echo "$?"
$(exit 3); echo "$?"
x= $(false); echo "$?"
x=$(exit 4) $(exit 5); echo "$?"
cmd=true; if $cmd; then echo yes; fi
dry=echo; $dry rm x
dry=; $dry echo rm x
sudo=; $sudo echo a
${DRY_RUN:+echo} printf '%s\n' a
DRY_RUN=1; ${DRY_RUN:+echo} printf '%s\n' a
: "$@"; echo "$?"
"echo" a; 'echo' b; \echo c; e""cho d
e='export'; $e A=1; echo "$A"
e='shift'; set -- a b; $e; echo "$1"
e='exit'; (  $e 3 ); echo "$?"
e='set'; $e -- a b; echo "$1$2"
e='read'; $e -r a <<< "x y"; echo "$a"
e='cd'; $e /; pwd
e='eval'; $e 'echo hi'
e='.'; echo 'echo in' > s.sh; $e ./s.sh
e='trap'; $e 'echo bye' EXIT
f() { echo "in $1"; }; e=f; $e a
command let x=1+2; echo "$x"
command echo -e 'a\tb'
exec echo -e 'a\tb'
run() { "$@"; }; run type cat >/dev/null; echo "$?"
E="echo -n"; $E a; $E b
S=; $S read -p x v <<< a; echo "$v"
S=; $S type cat > /dev/null; echo "$?"
t=x; trap "rm -f $t; echo done" EXIT
eval echo -e '"a\tb"'
eval 'echo -e' '"a\tb"'
eval "echo -e" "'a\\tb'"
eval 'echo a' '| cat'
eval '[[ a == a ]]' '&& echo yes'
x=1; eval echo '$x'
x=1; eval 'echo $x' "$x"
n=v; eval "$n=5"; echo "$v"
n=v; v=3; eval "echo \$$n"
n=v; v=3; eval "y=\$$n"; echo "$y"
n=v; v=3; eval "y=\"\${$n}\""; echo "$y"
c='echo hi'; eval "$c"
c='echo hi'; eval $c
c='echo hi'; trap "$c" EXIT
eval "$(echo 'x=1')"; echo "$x"
eval $(echo 'x=1'); echo "$x"
rc=3; trap "exit $rc" TERM; kill $$
n=2; set -- a b c; eval "shift $n"; echo "$1"
n=2; eval "f$n() { echo f$n; }"; f2
for i in 1 2; do eval "v$i=$i"; done; echo "$v1$v2"
eval "$@"
eval
eval ''
eval "echo a" b
printf 'x=1\n' > lib.sh; source ./lib.sh; echo "$x"
H=$1; [ -n "$H" ] && $H history x; echo end
n=v; v=3; eval "y=\${$n}"; echo "$y"
n=v; v=3; eval "y=\${$n:-none}"; echo "$y"
n=v; v=3; eval y='$'$n; echo "$y"
n=v; v=3; eval "echo \"\$$n\""
n=v; v=3; eval echo '$'$n
n=1; v_1=3; eval "echo \$v_$n"
n=1; v_1=3; eval "echo \${v_$n}"
n=1; v_1=3; eval "v_$n=\$((v_$n + 1))"; echo "$v_1"
n=1; eval "v_$n=\"a b\""; echo "$v_1"
n=2; set -- a b c; eval "echo \$$n"
n=2; set -- a b c; eval "echo \${$n}"
n=v; eval "export $n=5"; echo "$v"
n=v; eval "local_$n() { echo hi; }" 2>/dev/null; echo "$?"
n=v; v=1; eval "unset $n"; echo "${v-unset}"
n=v; eval "read $n" <<< "5"; echo "$v"
t=$(mktemp); trap "rm -f \"$t\"" EXIT; ls "$t" >/dev/null && echo made
t=x; trap "rm -f $t" EXIT INT TERM; echo a
t=x; trap "kill $$" INT; echo a
t=x; trap "{ rm -f $t; }" EXIT; echo a
t=x; trap "rm -f $t; exit 1" INT; echo a
run() { "$@" || echo "failed: $*"; }; run test 1 = 2; run [ -d / ] && echo dir
run() { "$@"; }; run echo "$HOME" >/dev/null; echo ok
run() { "$@"; }; run echo "$1"
run() { "$@"; }; run echo -n x; echo
run() { "$@"; }; run cd /; pwd
run() { "$@"; }; run export A=1; echo "$A"
run() { echo "+ $*"; "$@"; }; run mkdir d; ls
SUDO=; command -v nosuch >/dev/null || SUDO=; $SUDO mkdir -p a/b && ls a
SUDO=; $SUDO rm -rf a; $SUDO ln -sf x y; ls
CC="cc -O2"; echo $CC; $CC --version >/dev/null 2>&1; echo "$?"
LS="ls -a"; $LS > /dev/null && echo ok
A=1 ; B="echo $A"; $B x
x=5; CMD="test $x -gt 3"; if $CMD; then echo big; fi
v="A=1 B=2"; eval "export $v"; echo "[$A][$B]"
k=A; run() { "$@"; }; run export "$k=1"; echo "$A"
m='a\nb'; trap "echo \"$m\"" EXIT; echo x
m='a b'; trap "echo \"$m\"" EXIT; echo x
m='a\nb'; eval "echo \"$m\""
m='a\nb'; eval "echo '$m'"
m='a\nb'; eval "echo \"\$m\""
m='a\nb'; n=m; eval "echo \"\$$n\""
f="a b"; eval "echo x >$f"; ls
f="a b"; eval "echo x >\"$f\""; ls
f="a b"; trap "echo x >$f" EXIT; ls
d=3; eval "exec $d>f"; echo hi >&3; cat f
d=3; eval "exec $d>f"; echo hi >&"$d"; cat f
s="set -e"; eval "$s"; false; echo after
s=e; eval "set -$s"; false; echo after
x=HOSTNAME; eval "echo \${$x}" | wc -l
x=5; eval "[ $x = 5 ]" && echo same
x=5; eval "test $x -gt 3 -a $x -lt 9" && echo same
x='a b'; eval "set -- $x"; echo "$#"
x='a b'; eval "set -- $x"; echo "$2"
x='"a b" c'; eval "set -- $x"; echo "$1"
x='"a b" c'; eval "set -- $x"; for i; do echo "$i"; done
args=; for a in "x y" z; do args="$args '$a'"; done; eval "set -- $args"; echo "$1"
args=; for a in "x y" z; do args="$args '$a'"; done; eval "printf '<%s>' $args"; echo
cmd='echo a | tr a b'; eval "$cmd"
cmd='echo a &> f'; eval "$cmd"; cat f
out=$(eval "echo \$HOME"); [ "$out" = "$HOME" ] && echo same
eval "$(printf 'f() { echo "in f"; }')"; f
r() { "${1}" x; }; r 'echo'; r true
p='C:\new'; r() { local cmd=$1; shift; "$cmd" "$@"; }; r echo "$p"
set -- echo x; "$@"
set -- -e x; echo "$#"
f() { set -- printf '%s\n' "$@"; "$@"; }; f x y
f() { "$1" -e x; }; f true
f() { $1 x; }; f 'echo'
: "${G:=echo}"; $G x
r() { local label=$1; shift; echo "== $label"; "$@"; }; r build echo x
r() { local label="$1"; shift; echo "== $label"; "$@"; }; r "test a == a" true
r() { while [ "$1" = -q ]; do shift; done; "$@"; }; r -q -q echo x
r() { local cmd="$*"; echo "+ $cmd"; $cmd; }; r printf '%s\n' x
r() { eval "$@"; }; r "test a = a && echo yes"
on_exit() { trap "$1" EXIT; }; on_exit 'echo bye'
try() { local n=$1; shift; run "$@"; }; run() { "$@"; }; try 3 echo x
main() { local sub=$1; shift; "cmd_$sub" "$@"; }; cmd_build() { echo "$@"; }; main build a b
f() { [ $# -gt 3 ] && return; f x "$@"; }; f a; echo done
k=a; eval "f_$k() { echo dyn; }"; f_a
v=i; eval "for $v in 1 2; do echo \"\$$v\"; done"
r() { exec "$@"; }; r echo -e x
SUDO=sudo; [ -n "$SUDO" ] && echo yes
LINT=true; $LINT .
$LINTER_NOT_SET . 2>/dev/null; echo done
r() { local cmd=$1; cmd=true; shift; "$cmd" "$@"; }; r echo -e x
r() { "$1"; }; r 'echo -e'; echo "$?"
E="echo -e"; "$E" x; echo "$?"
E=/bin/echo; $E -e x
f() { "$2" "$1"; }; f x
f() { "${2:-true}" "$1"; }; f '-e'
f() { "${10}" x; }; f 1 2 3 4 5 6 7 8 9 echo
f() { shift $#; "$@"; echo "$?"; }; f echo -e x
f() { if [ "$1" = -q ]; then shift; "$@" >/dev/null; else "$@"; fi; }; f -q echo -e x
f() { for arg; do case $arg in -*) ;; *) "$arg" -e x;; esac; done; }; f true
f() { set -- "$@" x; "$@"; }; f echo
f() { local a=$1; g() { "$1" x; }; g "$a"; }; f 'echo'
CMDS="true echo"; for c in $CMDS; do $c x; done
for c in "echo" true; do $c x; done
f() { eval "$1=\"\$2\""; }; f v "a b"; echo "$v"
f() { eval "$1 x"; }; f echo
f() { trap "rm -f $1" EXIT; }; f a.txt; echo x
f() { "$@" <<< "x"; }; f cat
f() { env "$@"; }; f echo -e x
f() { local c=$1; shift; "$c" -n "$@"; }; f echo x
f() { local c=$1; shift; "$c" -ne "$@"; }; f printf x 2>/dev/null; echo "$?"
f() { local x; for x in "$@"; do "$x"; done; }; g() { echo -e a; }; f g
f() { [ $# -gt 40 ] && return; f x "$@"; "$@"; }; f true 2>/dev/null; echo done
hanoi() { [ "$1" -eq 0 ] && return; hanoi "$(($1 - 1))" "$2" "$4" "$3"; echo "$2 $3"; hanoi "$(($1 - 1))" "$4" "$3" "$2"; }; hanoi 2 a b c
walk() { for w in "$1"/*; do [ -d "$w" ] && walk "$w"; done; echo "$1"; }; mkdir -p d/e; walk d
f() { set -- "$@" x; "$@"; }; f printf '%s '
f() { set -- -x "$@"; echo "$@"; }; f a
"##;

/// sh can do something else, and `purify` says so.
const WARNED: &str = r##"
e='shift'; set --; $e 5; echo "after $?"
command source ./s.sh 2>/dev/null; echo "$?"
c='[[ a == a ]] && echo yes'; eval "$c"
c='echo -e "a\tb"'; eval "$c"
c="echo -e 'a\tb'"; eval $c
c='echo hi'; trap $c EXIT 2>/dev/null; echo end
c='[[ 1 ]] && echo hi'; trap "$c" EXIT
eval "$(echo '[[ 1 ]] && x=1')"; echo "$x"
printf '[[ a == a ]] && x=1\n' > lib.sh; source ./lib.sh; echo "$x"
printf '[[ a == a ]] && x=1\n' > lib.sh; . ./lib.sh; echo "$x"
S=$1; $S echo -e 'a\tb'
E=shift; set --; $E 5; echo "$?"
run() { "$@"; }; run . ./nofile; echo "$?"
opts="-n x"; echo $opts
k=a-b; eval "export $k=1"; echo end
k=a-b; run() { "$@"; }; run export "$k=1"; echo end
k=a-b; eval "readonly $k=1"; echo end
k=a-b; eval "unset $k"; echo end
k=a-b; run() { "$@"; }; run unset "$k"; echo end
d=x; eval "echo hi >&$d"; ls
eval "$(printf 'f() { local -a x=(1); echo "in f"; }')"; f
$(command -v echo) -e x
f() { "$@"; }; f "$(printf echo)" -e x
r() { while [ "$1" = -q ]; do shift; done; "$@"; }; r -q -q echo -e x
r() { while [ $# -gt 0 ]; do "$1" -e x; shift; done; }; r true echo
r() { for c in "$@"; do "$c" -e x; done; }; r true echo
r() { for c; do $c x; done; }; r true "echo -e"
r() { (shift; "$@"); }; r a echo -e x
r() { local cmd=$1; shift; set -- -e "$@"; "$cmd" "$@"; }; r echo x
r() { local opts=-e; "$1" $opts x; }; r echo
p='C:\temp'; r() { local cmd=$1; shift; "$cmd" "$@"; }; r echo "$p"
f() { "${2:-echo}" "$1"; }; f '-e'
f() { shift "$1"; "$@"; }; f 1 echo -e x
f() { while getopts q o; do :; done; shift $((OPTIND - 1)); "$@"; }; f -q echo -e x
f() { if [ "$1" = -q ]; then shift; "$@" >/dev/null; else "$@"; fi; }; f echo -e x
f() { set -- "$@" x; "$@"; }; f echo -e
f() { set -- echo; set -- "$@" -e x; "$@"; }; f
x="echo -e"; y=x; eval "\$$y z"
f() { local c; read -r c <<< "$1"; shift; "$c" "$@"; }; f echo -e x
"##;

/// `purify` names what sh cannot do.
const REFUSED: &str = r##"
e='echo'; "$e" -e 'a\tb'
e='echo'; $e 'a\tb'
e='printf'; $e '%q\n' 'a b'
e='test'; $e a == a && echo same
e='['; $e a == a ] && echo same
e='local'; f() { $e x=1; echo "$x"; }; f
e='source'; echo 'echo in' > s.sh; $e ./s.sh
e='let'; $e 'x=1+2'; echo "$x"
e='declare'; $e x=5; echo "$x"
builtin echo -e 'a\tb'
run() { "$@"; }; run echo -e 'a\tb'
run() { "$@"; }; run test a == a && echo same
run() { "$@"; }; run [ a == a ] && echo same
run() { "$@"; }; run let x=1+2; echo "$x"
run() { "$@"; }; run declare -i n=3; echo "$n"
run() { "$@"; }; run local x=3
run() { "$@"; }; run source ./nofile; echo "$?"
run() { "$@"; }; run printf '%q\n' 'a b'
run() { "$@"; }; run read -a arr <<< "1 2"; echo "$?"
run() { "$@"; }; run pushd / >/dev/null; pwd
run() { "$@"; }; run set -o pipefail; echo "$?"
run() { "$@"; }; run shopt -s nullglob; echo "$?"
run() { "$@"; }; run kill -SIGTERM $$
E="echo -e"; $E 'a\tb'
E="echo -e"; $E "x"
E=echo; $E 'a\tb'
E=echo; "$E" -e 'a\tb'
E='printf %q\n'; $E 'a b'
E=source; echo 'echo in' > s.sh; $E ./s.sh
S=; $S echo -e 'a\tb'
S=; $S test a == a && echo same
S=; $S let x=1+2; echo "$x"
S=; $S kill -SIGTERM $$; echo end
S=; $S source ./nofile; echo "$?"
t=x; trap "[[ -n $t ]] && echo bye" EXIT
t=x; trap "echo -e 'a\tb' $t" EXIT
t=x; eval "[[ $t == x ]] && echo yes"
n=2; eval "f$n() { local x=(1 2); echo f$n; }"; f2
i=1; eval "echo \${a[$i]}"
eval -- 'echo a'
for c in "echo -e" ls; do $c "a\tb" 2>/dev/null; done
a=1 b=3; eval "echo {$a..$b}"
a=1 b=3; eval echo {$a..$b}
a=1 b=3; for i in $(eval "echo {$a..$b}"); do echo "$i"; done
a=x b=y; eval "echo {$a,$b}"
n=v; eval "$n+=5"; echo "$v"
t=x; trap "rm -f $t &> /dev/null" EXIT; echo a
t=x; trap "source $t" EXIT; echo a
t=x; trap "function f { rm $t; }; f" EXIT; echo a
run() { "$@"; }; run command echo -e 'a\tb'
run() { command "$@"; }; run echo -e 'a\tb'
try() { run "$@"; }; run() { "$@"; }; try echo -e 'a\tb'
retry() { shift; "$@"; }; retry 3 echo -e 'a\tb'
s=pipefail; eval "set -o $s"; false | true; echo "$?"
x=5; eval "[ $x == 5 ]" && echo same
r() { local cmd=$1; shift; "$cmd" "$@"; }; r test x == x && echo yes
r() { local cmd=$1; shift; "$cmd" "$@"; }; r echo -e x
r() { local cmd=$1; shift; $cmd "$@"; }; r echo -e x
r() { c=$1; shift; "$c" "$@"; }; r echo -e x
r() { "$1" "$2" "$3" "$4"; }; r test a == a; echo "$?"
r() { local cmd=$1; shift; "$cmd" "$@"; }; r echo "a\tb"
command_line() { command -- "$@"; }; command_line echo -e x
set -- echo -e x; "$@"
set -- test a == a; "$@" && echo yes
f() { set -- echo -e "$@"; "$@"; }; f x
E=echo; E="$E -e"; $E x
E=echo; E+=" -e"; $E x
E="echo -e"; F=$E; $F x
f() { "$1" -e x; }; f echo
f() { $1 x; }; f 'echo -e'
F=${F:-"echo -e"}; $F x
: ${G:="echo -e"}; $G x
${H:-"echo -e"} x
r() { local label=$1; shift; echo "== $label"; "$@"; }; r build echo -e x
r() { local n=$1; shift; while [ "$n" -gt 0 ]; do "$@"; n=$((n - 1)); done; }; r 2 echo -e x
r() { local cmd="$*"; $cmd; }; r echo -e x
r() { eval "$1"; }; r "echo -e x"
r() { eval "$*"; }; r echo -e x
r() { eval "$@"; }; r "[[ a == a ]] && echo yes"
on_exit() { trap "$1" EXIT; }; on_exit 'echo -e bye'
try() { run "$@"; }; run() { "$@"; }; try echo -e x
try() { local n=$1; shift; run "$@"; }; run() { "$@"; }; try 3 echo -e x
main() { local sub=$1; shift; "cmd_$sub" "$@"; }; cmd_build() { "$@"; }; main build echo -e x
main() { local sub=$1; shift; cmd_"$sub" "$@"; }; cmd_build() { "$@"; }; main build test a == b; echo "$?"
f() { f2 "$1" "$2"; }; f2() { "$1" "$2" x; }; f echo -e
f() { shift; [ $# -gt 0 ] && f "$@"; "$@"; }; f a echo -e x 2>/dev/null
r() { "$@" || echo "failed: $*"; }; r [ 1 == 1 ]
r() { local -; "$@"; }; r echo x
r() { local out; out=$("$@"); echo "$out"; }; r echo -e "a b"
r() ( "$@" ); r echo -e x
r() { "$@"; } 2>&1; r echo -e x
k=a; eval "f_$k() { echo -e dyn; }"; f_a
r() { command "$@"; }; r echo -e x
C="$A $B"; A=echo; B=-e; C="$A $B"; $C x
r() { local cmd=$1 arg=$2; "$cmd" "$arg" x; }; r echo -e
r() { local cmd=${1:-true}; shift; "$cmd" "$@"; }; r echo -e x
E="ec"; "${E}ho" -e x
E="ec"; ${E}ho -e x
r() { "$@" x; }; r echo -e
r() { local cmd=$1; shift; case $cmd in b) "$@";; *) "$cmd" "$@";; esac; }; r b echo -e x
v=i; eval "for $v in 1 2; do echo -e x; done"
f() { "$1" "$2"; }; f echo '\t'
f() { "$2" "$1"; }; f '\t' echo
f() { "${10}" -e x; }; f 1 2 3 4 5 6 7 8 9 echo
f() { shift 2; "$@"; }; f a b echo -e x
f() { local a=$1 b=$2; shift 2; "$b" "$a" "$@"; }; f -e echo x
f() { local a=$1; g() { "$1" -e x; }; g "$a"; }; f 'echo'
CMDS="true echo"; for c in $CMDS; do $c -e x; done
for c in "echo -e" true; do $c x; done
f() { eval "$1 -e x"; }; f echo
f() { trap "echo -e $1" EXIT; }; f a.txt; echo x
f() { "$@" 2>&1 | cat; }; f echo -e x
f() { time "$@"; }; f true 2>/dev/null
f() { ! "$@"; }; f test a == b; echo "$?"
f() { [ -n "$2" ] && "$1" "$2"; }; f echo -e
f() { local c; c=$1; shift; "$c" "$@"; }; f echo -e x
f() { local c; c="$1"; shift; "$c" "$@"; }; f echo -e x
f() { readonly c=$1; shift; "$c" "$@"; }; f echo -e x
f() { local IFS=,; "$@"; }; f echo -e x
a() { b "$@"; }; b() { c "$@"; }; c() { d "$@"; }; d() { "$@"; }; a echo -e x
a() { b "$@"; }; b() { c "$@"; }; c() { d "$@"; }; d() { e "$@"; }; e() { g "$@"; }; g() { h "$@"; }; h() { i "$@"; }; i() { j "$@"; }; j() { k "$@"; }; k() { "$@"; }; a echo -e x
a() { a2 "$@"; a2 "$@"; }; a2() { a3 "$@"; a3 "$@"; }; a3() { "$@"; "$@"; }; a echo -e x
"##;

/// What becomes of a script. "silent" is what may not happen: sh does something else,
/// and `purify` does not say so.
pub(super) fn outcome(line: &str) -> &'static str {
    let script = format!("#!/bin/bash\n{}\n", line.replace("\\n", "\n"));
    let purified = match purify_source(&script) {
        Ok(purified) => purified,
        Err(SourceError::Unsupported { .. }) => return "refused",
        Err(_) => return "not read",
    };
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("w");
    let same = run("bash", &script, &dir) == run("sh", &purified.code, &dir);
    match (same, purified.warnings.is_empty()) {
        (true, _) => "same",
        (false, false) => "warned",
        (false, true) => "silent",
    }
}

/// The scripts whose outcome is another one than the list says
pub(super) fn others(lists: &[(&str, &str)]) -> Vec<String> {
    let mut others = Vec::new();
    for (expected, scripts) in lists {
        for line in scripts.trim().lines() {
            let found = outcome(line);
            if found != *expected {
                others.push(format!("{found}, not {expected}: {line}"));
            }
        }
    }
    others
}

/// F-PURIFY-026
#[test]
fn falsify_PURIFY_026_a_command_from_a_value_is_the_same_or_named() {
    let lists = [("same", SAME), ("warned", WARNED), ("refused", REFUSED)];
    let others = others(&lists);
    assert!(others.is_empty(), "{}", others.join("\n"));
}

#[test]
fn test_1357_the_word_that_names_the_command_keeps_its_form() {
    let line = |script: &str| {
        let purified = purify_source(&format!("#!/bin/bash\n{script}\n")).expect(script);
        let last = purified.code.lines().last().map(str::to_string);
        (last.expect("a line"), purified.warnings.len())
    };
    let kept = [
        "$SUDO mv a b",
        "$CMD",
        "${CMD:-ls} a",
        "$(cmd) a",
        "$1 a",
        "$@ a",
        "$* a",
        "\"$CMD\" a",
        "exec $CMD a",
        "command $CMD a",
        "if $CMD; then a; fi",
        "FOO=1 $CMD a",
    ];
    for script in kept {
        assert_eq!(line(script), (script.to_string(), 0), "{script}");
    }
    let quoted = [
        ("`cmd` a", "$(cmd) a", 0),
        ("$DIR/bin/cmd a", "\"$DIR\"/bin/cmd a", 1),
        ("$CMD $ARGS", "$CMD \"$ARGS\"", 1),
        ("sudo $CMD a", "sudo \"$CMD\" a", 1),
        ("IFS=,; $@ a", "IFS=,; \"$@\" a", 1),
    ];
    for (script, expected, warnings) in quoted {
        assert_eq!(line(script), (expected.to_string(), warnings), "{script}");
    }
}
