//! Every builtin with every option: `purify` refuses it, or `sh` does what bash does (#1357).

use super::purify_source;
use assert_cmd::Command;
use std::path::Path;

/// A builtin, its options, and what comes after each of them
const OPTIONS: [(&str, &str, &str); 27] = [
    ("read", "r e s a", "v"),
    (
        "ulimit",
        "S H a b c d e f i k l m n p q r s t u v x P R T",
        "",
    ),
    ("ulimit", "c d f n s t v", "1000000"),
    ("cd", "L P e @", ".."),
    ("pwd", "L P", ""),
    ("command", "p v V", "ls"),
    ("export", "a p f n", "v"),
    ("readonly", "a A f", "v"),
    ("unset", "a f v n", "v"),
    ("hash", "l r", ""),
    ("hash", "d t", "ls"),
    ("jobs", "l n p r s", ""),
    ("kill", "9 TERM SIGTERM L", "9999999"),
    ("kill", "s n", "9 9999999"),
    ("set", "a b e f h k m n p t u v x B C E H P T", ""),
    (
        "set",
        "o_allexport o_braceexpand o_emacs o_errexit o_errtrace o_functrace o_hashall \
         o_histexpand o_history o_ignoreeof o_keyword o_monitor o_noclobber o_noexec o_noglob \
         o_nolog o_notify o_nounset o_onecmd o_physical o_pipefail o_posix o_privileged \
         o_verbose o_vi o_xtrace",
        "",
    ),
    ("trap", "l p", ""),
    ("type", "a f t p P", "ls"),
    ("umask", "p S", ""),
    ("wait", "f n", ""),
    ("alias", "p", ""),
    ("exec", "a_x c l", "ls"),
    ("echo", "n e E", "a"),
    ("[", "a b c d e f g h k p r s t u w x G L N O S", "in ]"),
    (
        "[[",
        "a b c d e f g h k p r s t u w x G L N O S v R",
        "in ]]",
    ),
    ("getopts", "-_ab a", "v"),
    ("fc", "l s", ""),
];

/// Forms that are no option, one on a line
const OTHER_FORMS: &str = r#"
read
read v w
read -d x v
read -i a -e v
read -n 1 v
read -N 1 v
read -p "a: " v
read -rp "a: " v
read -t 1 v
read -u 3 v
ulimit -Sn 1000000
ulimit -Hn
ulimit unlimited
cd
cd .; cd -
command -v ls cat
kill -l
kill -l 9
kill -s SIGTERM 9999999
kill -n9 9999999
set
set -o
set +o
set --
set -- a -m
set a b
set -euo pipefail
trap 'echo a' SIGINT
trap 'echo a' int
trap 'echo a' ERR
trap 'echo a' DEBUG
trap 'echo a' RETURN
trap 'echo a' 0
trap - EXIT
trap '' HUP
umask 022
umask u=rwx,g=
wait -p v
printf -v x a
printf '%q' a
printf '%(%Y)T' 1
printf '%b' 'a\tb'
printf -- '%s' a
alias a=b
unalias -a
times
exec 3>out
exec 10>out
exec {fd}>out
echo a 10>out
echo a 3>out 4>&3
[ 1 \< 2 ]
[ 2 \> 10 ]
[ in -nt out ]
[ in -ot out ]
[ in -ef in ]
[ a -a b ]
[ a -o '' ]
[ ! a ]
[ \( a \) ]
[ a == b ]
[[ 1 < 2 ]]
[[ in -nt out ]]
[[ a =~ b ]]
[[ -o errexit ]]
[ -o errexit ]
getopts ab: v
shift
shift 2
return 1
exit 1
eval 'echo a'
. ./code
. ./code a b
source ./code
source code
builtin echo a
let v=1
declare v=1
typeset v=1
local v=1
caller
history
bind -p
complete -F a b
compgen -c
dirs
pushd /
popd
disown
enable
help
logout
mapfile v
readarray v
shopt -s nullglob
suspend
fg
bg
time ls
coproc ls
select x in a; do break; done
ls & wait
ls |& cat
ls >& out
ls &> out
ls &>> out
ls >| out
cat <> in
echo $((2**3))
echo $((16#ff))
echo $((v++))
echo $((v+=1))
echo $((1,2))
echo $[1+2]
echo [^a]*
echo [!i]*
echo @(in|b)
echo ~+
echo ~-
"#;

/// Each form as a command in a function, so that `local` and `return` work too.
fn commands() -> Vec<String> {
    let mut commands = Vec::new();
    for (name, options, after) in OPTIONS {
        for option in options.split_whitespace() {
            let option = option.replace('_', " ");
            commands.push(format!("{name} -{option} {after}").trim_end().to_string());
        }
    }
    let others = OTHER_FORMS.lines().filter(|line| !line.is_empty());
    commands.extend(others.map(str::to_string));
    commands
}

/// The purified script for each command that `purify` does not refuse
fn purified_commands() -> Vec<(String, String, String)> {
    let result = |command: String| {
        let script = format!(
            "#!/bin/bash\nf() {{\n  {command}\n  case $? in 0) echo ok ;; *) echo failed ;; esac\n}}\n\
             f <in\necho \"${{v-unset}} ${{PWD##*/}}\"\n"
        );
        let purified = purify_source(&script).ok()?;
        Some((command, script, purified.code))
    };
    commands().into_iter().filter_map(result).collect()
}

/// What a script prints, and whether it succeeds. The messages and the numbers
/// of errors are not the same in both shells.
pub(super) fn run(shell: &str, script: &str, dir: &Path) -> (String, bool) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir(dir).unwrap();
    std::fs::write(dir.join("in"), "one two\nthree\n").unwrap();
    std::fs::write(dir.join("code"), "echo \"code $#\"\n").unwrap();
    let output = Command::new(shell)
        .args(["-c", script])
        .current_dir(dir)
        .env_remove("OLDPWD")
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (text, output.status.success())
}

/// F-PURIFY-021
#[test]
fn falsify_PURIFY_021_every_builtin_option_does_the_same_or_is_refused() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("w");
    let all = commands().len();
    let purified = purified_commands();
    let mut wrong = Vec::new();
    for (command, before, after) in &purified {
        let (bash, sh) = (run("bash", before, &dir), run("sh", after, &dir));
        if bash != sh {
            wrong.push(format!("{command}: {bash:?} became {sh:?}"));
        }
    }
    eprintln!("{} of {all} commands are not refused", purified.len());
    assert!(purified.len() > 100 && all - purified.len() > 100);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// F-PURIFY-011: what POSIX sh lacks and dash has is `read -p` and the options of `ulimit`.
#[test]
fn falsify_PURIFY_011_only_two_builtins_keep_an_option_that_posix_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let purified = purified_commands();
    for (n, (_, _, code)) in purified.iter().enumerate() {
        std::fs::write(dir.path().join(format!("{n}.sh")), code).unwrap();
    }
    let files = (0..purified.len()).map(|n| format!("{n}.sh"));
    let found = Command::new("shellcheck")
        .args(["-s", "sh", "-f", "gcc"])
        .args(files)
        .current_dir(dir.path())
        .output()
        .expect("shellcheck must be installed to check the contract");
    let found = String::from_utf8_lossy(&found.stdout);
    let mut kept = 0;
    for finding in found.lines().filter(|line| line.contains("[SC3")) {
        let n: usize = finding.split('.').next().unwrap().parse().unwrap();
        let (command, _, _) = &purified[n];
        let reads = command.starts_with("read -") && command.contains("p ");
        let known = finding.contains("[SC3045]") && (reads || command.starts_with("ulimit "));
        assert!(known, "{command}: {finding}");
        kept += 1;
    }
    assert!(kept > 0, "shellcheck finds nothing at all");
}
