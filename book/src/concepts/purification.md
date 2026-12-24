# What is Purification?

`bashrs purify` turns a bash script into a POSIX `sh` script that does the same thing. It edits your script in place: only the text that has to change is replaced. Comments, layout and quoting that already work stay as you wrote them.

When POSIX `sh` has no equivalent for something, `purify` stops and names the line and the feature. It never writes a script that it knows behaves differently without telling you.

## An Example

```bash
#!/bin/bash
# deploy.sh - put a release in place
set -e
VERSION=$1
RELEASE=release-$VERSION

if [[ -z $VERSION ]]; then
    echo -e "usage:\tdeploy.sh VERSION" >&2
    exit 2
fi

mkdir releases/$RELEASE
rm current
ln -s releases/$RELEASE current

for part in {bin,lib}; do
    mkdir "releases/$RELEASE/$part"
done
[[ $VERSION == *-rc* ]] && echo "release candidate"
echo "Deployed $RELEASE"
```

`bashrs purify deploy.sh` writes this to standard output:

```sh
#!/bin/sh
# deploy.sh - put a release in place
set -e
VERSION="$1"
RELEASE=release-"$VERSION"

if [ -z "$VERSION" ]; then
    printf '%b\n' "usage:\tdeploy.sh VERSION" >&2
    exit 2
fi

mkdir -p releases/"$RELEASE"
rm -f current
ln -s releases/"$RELEASE" current

for part in bin lib; do
    mkdir -p "releases/$RELEASE/$part"
done
case "$VERSION" in *-rc*) true ;; *) false ;; esac && echo "release candidate"
printf '%s\n' "Deployed $RELEASE"
```

and this to standard error:

```text
deploy.sh:12: warning: `$RELEASE` is now quoted, so it is always one word
deploy.sh:12: warning: `mkdir` is now `mkdir -p`, which succeeds even if the folder exists. If the script needs the error, write `mkdir ... || exit 1`
deploy.sh:13: warning: `rm` is now `rm -f`, which succeeds even if the file is missing. If the script needs the error, write `rm ... || exit 1`
deploy.sh:14: warning: `$RELEASE` is now quoted, so it is always one word
deploy.sh:17: warning: `mkdir` is now `mkdir -p`, which succeeds even if the folder exists. If the script needs the error, write `mkdir ... || exit 1`
```

## What Changes on Purpose

These edits can change what the script does. They are the reason to run `purify`.

| In your script | Purified | Why |
|----------------|----------|-----|
| `mkdir dir` | `mkdir -p dir`, with a warning | A second run does not fail |
| `rm file` | `rm -f file`, with a warning | A second run does not fail |
| `$RANDOM` | `0`, with a warning | Every run gives the same result |
| `cmd $x` | `cmd "$x"`, with a warning | The value is always one word |
| `cmd $@` | `cmd "$@"`, with a warning | Each argument stays one word |

`mkdir -p` and `rm -f` succeed where the plain commands fail. So `purify` leaves the commands as written where it sees that the script looks at the result:

```sh
mkdir app.lock || exit 1            # only one copy may run
if ! mkdir app.lock; then wait_for_it; fi
rm old.log && echo "removed"
```

The same holds before a command that uses `$?`, and for the last command of a function whose result is looked at. `purify` does not see every way to look:

- a lock that relies on `set -e` to stop the script
- a script that reads the text of the error, as in `err=$(mkdir app.lock 2>&1)`
- a file that the script loads with `.`
- another program that looks at the exit code of the whole script

That is why each added `-p` and `-f` prints a warning. If the script needs the error, write `mkdir app.lock || exit 1`.

Check each warning. If a variable is meant to hold several words, as in `cc $CFLAGS`, quoting it is wrong. Pass the words as arguments (`"$@"`) or loop over them instead.

A variable in the list of a `for` loop stays unquoted, because splitting it is the point of the loop:

```sh
for file in $FILES; do echo "$file"; done
```

The word that names the command stays as it is too. `$SUDO rm x` has to run `rm` when `$SUDO` is empty, and `$CMD x` can hold a command with its first arguments.

## What Is Translated

These keep their meaning in plain `sh`.

| Bash | POSIX `sh` |
|------|------------|
| `[[ -f $x && -n $y ]]` | `[ -f "$x" ] && [ -n "$y" ]` |
| `[[ $x == a* ]]` | `case "$x" in a*) true ;; *) false ;; esac` |
| `[^a]` in `case`, `[[ ]]` or `${x%%[^a]*}` | `[!a]` |
| `(( a > b ))` | `[ "$((a > b))" -ne 0 ]` |
| `for ((i=0; i<3; i++))` | a `while` loop |
| `{a,b}` and `{1..4}` | the words, written out |
| `cat <<< text` | a here-document; refused where a `$( )` on the same line would get a line break |
| `cmd &> file` | `cmd >file 2>&1` |
| `a \|& b` | `a 2>&1 \| b` |
| `echo -e "a\tb"` | `printf '%b\n' "a\tb"` |
| `echo "$x"` | `printf '%s\n' "$x"`, when the value may hold a backslash |
| `$HOSTNAME` | `${HOSTNAME=$(hostname)}`, until the script sets it itself |
| `$UID`, `$EUID` | `$(id -ru)`, `$(id -u)` |
| `function f { …; }` | `f() { …; }` |
| `source ./file` | `command . ./file` |
| `shift` | `command shift` |
| `export "$name=1"`, `unset "$name"` | `command export "$name=1"`, `command unset "$name"` |
| `: >file` | `true >file` |
| `x=$(a; b)` in a `set -e` script | `x=$(set +e; a; b)` |

The last five keep bash's way of handling errors. In `sh`, an error in `shift`, `.`, `:`, `exec`, `export`, `readonly` or `unset` ends the whole script, for example a `shift` with no arguments left, or an `export "$name=1"` when `name` is empty. In bash the script goes on, and `command` makes `sh` go on too. A `readonly x=1` in a loop, or in a function that is called more than once, gets a `command` for the same reason. bash also turns `set -e` off inside `$(...)`; `sh` does not. A script that starts with `#!/bin/sh` already works the `sh` way, so these five are left out.

`local` is kept. It is not in the POSIX standard, but dash, busybox and ksh all have it. The purified script gets the line `# shellcheck disable=SC3043` for it, below the comments at its top. A script with a command that reads `$0`, as in `sed -n '2,9p' "$0"`, does not get that line.

## What Is Refused

```text
Unsupported feature: No POSIX sh equivalent: line 1: the array `servers`
```

`purify` stops with an error like this one, and writes nothing, for:

- arrays
- `${x//a/b}`, `${x:1:2}`, `${x^^}`, `${!x}`, `${!#}` and `${x@Q}`
- `<(cmd)` and `>(cmd)`
- `=~`, `<` and `>` inside `[[ ]]`, and extended patterns such as `@(a|b)`
- `[^a]*` as file names, or in a variable that is used as a pattern. dash reads `[^a]` as `^` or `a` from version 0.5.12 on. Write `[!a]*`, or put quotes around it if it is text, as in `sed 's/[^a]//'`.
- `[[=a=]]`, `[[.-.]]` and `[é]` in a pattern
- `${@-none}`, `${*+some}` and the like. Without arguments, `sh` takes `$@` for set and bash does not. Write `"${@:-none}"`, with the quotes.
- `"$v$@"`, `"$@$@"` and `"${@:+x}"`. Without arguments, bash leaves the word out and `sh` passes an empty one. `"a$@"` is fine.
- `$@` without quotes in a `for` list when the script sets `IFS`, and `$*` in one here-document with `$@`.
- `"$@"` as one text, as in `x="$@"`, when the script sets `IFS`. Without an own `IFS`, both shells join the arguments with spaces.
- `read x <<<"${y:?}"`, and the same for a function or a block. If `y` is not set, bash ends the script and `sh` goes on. Test the variable first: `: "${y:?}"`.
- A redirect that sets a variable, as in `cat >out.$((n++))` or a here-document for `cat` with `${port:=80}`. bash makes the redirects of a program in a process of its own and forgets the new value, `sh` keeps it. Set the variable on a line before it. For a builtin, a function or a block, and inside a pipeline, both shells do the same.
- `x=$(cat <<E)` with the text of the here-document after the `)`. bash reads it as that text from version 5.2 on, `dash` runs it as commands. Put the text and its end line inside the `$( )`.
- `select`, `coproc`, `time`, and `case` arms that end in `;&` or `;;&`
- `! cmd &`. bash ignores the `!` when the command runs in the background, and `sh` does not. `{ ! cmd; } &` is the same in both.
- job control (`set -m`, `fg` and `bg`), which `sh` has only at a terminal
- `set -o pipefail` in a script that has a pipeline. Without a pipeline it has no effect and is dropped.
- variables that only bash sets, such as `$_`, `$LINENO` and `$SHLVL`, and `$PS1`, which `sh` sets and bash does not
- bash settings such as `TMOUT`, `GLOBIGNORE` and `OPTERR`
- `$HOSTNAME` and the like, when the script may or may not have set them by then
- `echo -n` and `echo -e` with a word that can become several words, such as `*.txt`, or with an option held in a variable
- lists that `sh` writes in another way, such as those of `export -p`, `trap`, `set` and `kill -l`
- `jobs` in a subshell, `kill %1`, `unset f` for a function (write `unset -f f`), `type` in `$(...)` (use `command -v`), `ulimit -u`, `cd -e`, `kill -n` (write `kill -s`), `getopts --` and `fc`
- `export x={a,b}`, where bash keeps only the last one, `local {a,b}`, and `command local`
- a command that `sh` needs in another form, where `purify` cannot change it: `run echo -e x` when the function `run` runs its arguments, with `"$@"` or with `cmd=$1; shift; "$cmd" "$@"`, `$E x` after `E="echo -e"`, and code with a value in it, as in `trap "[[ -f $tmp ]] && rm $tmp" EXIT`. Put such code in a function.
- `exit abc`, `break 0`, `shift 1 2`, `export a-b=1` and the like. They are errors, and only one of the two shells goes on after them.
- `if [[ a ]] then b; fi` without a `;`, which only bash 5.2 and later read
- an alias that the script uses. bash leaves aliases alone in a script, and `sh` runs them.
- `$?` where `sh` has another status: after a `$(...)` in the same command, as in `out=$(cmd) rc=$?`, after the first test of a `[[ ]]`, and at the start of a `for ((...))` loop. This includes a function that reads `$?` before it runs a command, as in `cmd || die "failed at $(date)"`, an `exit` or `return` without a number, and an `eval` of text with `$?`. Under `set -e` it also includes a `$(...)` that reads `$?` first and then runs more commands, because `sh` needs a `set +e` in front of them. Write `rc=$?` or `now=$(date)` on a line of its own.
- numbers such as `16#ff`, and numbers above 9223372036854775807
- a `\` at the end of a line in the middle of a token such as `$(`, `[[` or `+=`. Between words, inside a word and in arithmetic it is fine. In backquotes it is refused after a `'`, a `#` or `<<`: write `$(...)` there.
- quotes inside `${...}` that bash and `sh`, or two versions of bash, read differently, such as `"${x:-'}'}"`
- commands nested more than 50 levels deep, more than 300 commands joined with `&&` and `||`, and a test with more than 50 operators

Rewrite the line by hand, or keep that script in bash.

## Scripts for `sh`

When the first line names `sh` or `dash`, `purify` reads the script as dash reads it:

- `echo` without options and `printf` stay as they are.
- `$LINENO` and `$PS1` stay as they are too.
- `$HOSTNAME` and `$UID` are translated with a warning, unless the script sets them.
- bash syntax that dash does not report, such as `$'...'`, `{a,b}`, `&>` and `(( ))`, is written out as bash reads it, with a warning.

## What Is Not Changed

`purify` leaves these alone. [`bashrs lint`](../linting/determinism.md) reports the common cases, such as a date in a file name and `ln -s`.

- `$(date)` and `$$` still differ between runs.
- `ln -s`, `cp`, `mv` and `>>` are kept as written, and may not be safe to run twice.
- A purified script is not checked for security problems.

## Seeing What Changed

```bash
bashrs purify deploy.sh --diff      # a unified diff
bashrs purify deploy.sh --report    # each changed line, before and after
bashrs purify deploy.sh --verify    # also run shellcheck on the result
```

## Known Limits

The purified script can behave differently from the original in these cases. The first group prints a warning:

- An unquoted `$x`, `$*` or `$(cmd)` argument is put in quotes. When it is empty, bash passes no argument and the purified script passes an empty one. `$(seq 5)` and `$(pgrep x)` get no quotes, because they print a list. The exception is an `echo` that becomes a `printf`, as in `echo "$x" $(seq 5)`: there they get quotes and a warning, and the numbers stand on lines of their own.
- An unquoted `${x:+a b}` stays unquoted, so that it stays two words.
- `export $(cat .env)`, `local $x` and `unset $names` stay unquoted, because one value can hold several names. After a name that is not valid, sh leaves out the rest; bash goes on. Without any name, `export` prints a list, which looks different in `sh`.
- `>$file` is put in quotes. If the value holds a blank or a `*`, bash reports an ambiguous redirect and does not run the command. The purified script uses it as the name of the file.
- `>&$fd` when the value is not a number. bash writes to a file with that name, `sh` ends the script.
- A command whose name only a run of the script shows, as in `$(cat tool.txt) x`, or `"$1" x` with the first argument of the script. `purify` follows the arguments of functions and the values that the script itself sets, but not what another program prints. It cannot tell that such a command is `echo -e` or `source`, which would not work in `sh`. It warns when the arguments give it away: `"$1" -e x` and `"$1" a == b`. For `eval "$code"` and `trap "$code" EXIT` it warns.
- A file that the script reads with `.` or `source` is not changed. It now runs in `sh` too, so `purify` warns: purify that file as well.
- `$-` holds other letters in `sh`. `case $- in *i*)` works in both shells and gives no warning.
- `.*` also matches `.` and `..` in `sh`, as it did in bash before 5.2.
- `$COLUMNS` and `$LINES` come from the terminal in bash. `sh` does not set them.
- A `PS4` that holds a bash variable prints other text under `set -x`.
- `trap '...' EXIT` when a signal ends the script. bash runs the trap after Ctrl-C, `sh` does not. Add `trap 'exit 130' INT` and `trap 'exit 143' TERM`, and the trap runs in both.
- `return` outside a function. bash reports an error and goes on, `sh` ends the script.
- `getopts` in a function that does not set `OPTIND=1`. `sh` starts again at each call, bash goes on from the last one.
- `type cmd` prints other words in `sh`.
- A script that reads its own text, as in `sed -n '2,9p' "$0"`, reads the purified text. `purify` warns when the number of lines changes and the command names `$0` or `$BASH_SOURCE`. It does not see `self=$0; sed -n '2,9p' "$self"`.

The rest print no warning, unless noted:

- `[[ $x -gt 1 ]]` when `x` is not a plain decimal number. Bash evaluates it as an expression, so `010` is 8; `[` takes `010` as 10 and reports an error for `a+1`.
- `trap '...' EXIT` when the script stops inside a redirected block, as in `{ cmd; } >log`. Bash prints from the trap into `log`, `dash` to the output of the script. If the trap may print, `purify` warns and names the line.
- `$((x))` when the value of `x` is itself an expression, such as `1+2`, and `$(($x))` when `x` is empty: 0 in bash, an error in `dash`.
- An arithmetic error that comes from a value, as in `$(($total / $n))` when `total` or `n` is empty. `sh` ends the script. bash goes on, at the latest after the line, the block or the function with the error. If the error is in the text of a here-document or after `<<<`, `sh` goes on right after the command, except after a special builtin such as `:` or `export`, which ends the script.
- `cd "$dir"` when `dir` is empty. bash 5.3 reports an error. Older versions and `sh` stay where they are.
- `echo "$@"` when the first argument is `-n` or `-e`. bash takes it as an option, and the purified script prints it.
- A change to a variable that is `readonly`. It ends the script in `sh`; bash prints an error and goes on. `purify` warns when the change stands after the `readonly` in the script.
- `exit "$n"`, `return "$n"`, `break "$n"` or `shift "$n"` when `n` is not a number, or is below 0. bash prints an error and mostly goes on, `sh` ends the script. Written out, as in `exit abc` or `break 0`, it is refused.
- The exit status of a script that ends because of an error, such as an unset variable under `set -u`: 127 in bash, 2 in `dash`. A builtin or a redirect that fails, such as `shift 9` or `<missing`, can also give 2 where bash gives 1.
- Under `set -u`, a variable without a value in a here-document or after `<<<`. It ends the script in bash; `sh` goes on if a builtin, a function or a block reads the text. `purify` warns when the script never sets the variable.
- A variable without a value in the name of a file, as in `date >"${log:?}"`, or `date >"$log"` under `set -u`. `sh` ends the script. bash leaves out the program and goes on, unless `set -e` ends it. `purify` warns.
- A redirect of a block that fails under `set -e`, as in `while read -r x; do ...; done <missing`. bash ends the script. `dash` before 0.5.12 (Ubuntu 22.04, Debian 11) and busybox print the error and go on after the block. `purify` warns, unless `set` gets its `-e` from outside the script or from a command, as in `set $(options)`. Test the file first: `[ -r "$file" ] || exit 1`.
- A pattern with `[^a]` that comes from outside the script, such as from an argument or a file.
- Characters outside ASCII, such as `é`. bash counts and matches characters, `dash` bytes. So `${#x}`, `${x#?}` and `case $x in ?)` can differ.
- The order of the names that `*` matches. bash sorts them by the rules of the locale, `dash` by byte. `LC_ALL=C` makes both the same.
- `$SHELL` and `$TERM` when the environment does not set them. bash gives them a value, `dash` does not.

## How It Is Checked

- A list of every form in the shell grammar is kept in the repository, and each form is marked translated or refused. A test fails if a form is missing from the list.
- Each translated form is run twice, the original under `bash` and the purified version under `sh`. The output and exit code must match.
- Every option of every builtin is tried in both shells too. It must do the same, or be refused.
- A generator builds scripts from the same grammar and compares them in the same way.
- `purify` purifies its own result again before writing it. If that changes anything, it stops with an error.

The purified script can hold `read -p` and options such as `ulimit -n`. POSIX does not have them, dash and busybox do, and `shellcheck -s sh` reports them as SC3045.

These are tests, not a proof. Read the diff, and try the purified script somewhere safe before you rely on it.

## Further Reading

- [Determinism](./determinism.md)
- [Idempotency](./idempotency.md)
- [POSIX Compliance](./posix.md)
- [Security Linting](../linting/security.md)
