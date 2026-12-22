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
deploy.sh:14: warning: `$RELEASE` is now quoted, so it is always one word
```

## What Changes on Purpose

These edits can change what the script does. They are the reason to run `purify`.

| In your script | Purified | Why |
|----------------|----------|-----|
| `mkdir dir` | `mkdir -p dir` | A second run does not fail |
| `rm file` | `rm -f file` | A second run does not fail |
| `$RANDOM` | `0`, with a warning | Every run gives the same result |
| `cmd $x` | `cmd "$x"`, with a warning | The value is always one word |
| `cmd $@` | `cmd "$@"`, with a warning | Each argument stays one word |

Check each warning. If a variable is meant to hold several words, as in `cc $CFLAGS`, quoting it is wrong. Pass the words as arguments (`"$@"`) or loop over them instead.

A variable in the list of a `for` loop stays unquoted, because splitting it is the point of the loop:

```sh
for file in $FILES; do echo "$file"; done
```

## What Is Translated

These keep their meaning in plain `sh`.

| Bash | POSIX `sh` |
|------|------------|
| `[[ -f $x && -n $y ]]` | `[ -f "$x" ] && [ -n "$y" ]` |
| `[[ $x == a* ]]` | `case "$x" in a*) true ;; *) false ;; esac` |
| `(( a > b ))` | `[ "$((a > b))" -ne 0 ]` |
| `for ((i=0; i<3; i++))` | a `while` loop |
| `{a,b}` and `{1..4}` | the words, written out |
| `cat <<< text` | a here-document |
| `cmd &> file` | `cmd >file 2>&1` |
| `a \|& b` | `a 2>&1 \| b` |
| `echo -e "a\tb"` | `printf '%b\n' "a\tb"` |
| `echo "$x"` | `printf '%s\n' "$x"`, when the value may hold a backslash |
| `function f { …; }` | `f() { …; }` |
| `source ./file` | `command . ./file` |
| `shift` | `command shift` |
| `: >file` | `true >file` |
| `x=$(a; b)` in a `set -e` script | `x=$(set +e; a; b)` |

The last four keep bash's way of handling errors. In `sh`, an error in `shift`, `.`, `:` or `exec` ends the whole script, for example a `shift` with no arguments left. In bash the script goes on, and `command` makes `sh` go on too. bash also turns `set -e` off inside `$(...)`; `sh` does not. A script that starts with `#!/bin/sh` already works the `sh` way, so these four are left out.

`local` is kept. It is not in the POSIX standard, but dash, busybox and ksh all have it. The purified script carries a `# shellcheck disable=SC3043` line for it.

## What Is Refused

```text
Unsupported feature: No POSIX sh equivalent: line 1: the array `servers`
```

`purify` stops with an error like this one, and writes nothing, for:

- arrays
- `${x//a/b}`, `${x:1:2}`, `${x^^}`, `${!x}` and `${x@Q}`
- `<(cmd)` and `>(cmd)`
- `=~`, `<` and `>` inside `[[ ]]`, and extended patterns such as `@(a|b)`
- `select`, `coproc`, `time`, and `case` arms that end in `;&` or `;;&`
- `set -o pipefail` in a script that has a pipeline. Without a pipeline it has no effect and is dropped.

Rewrite the line by hand, or keep that script in bash.

## What Is Not Changed

`purify` leaves these alone. Use [`bashrs lint`](../linting/determinism.md) to find them.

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

The purified script can behave differently from the original in these cases. Unless noted, there is no warning:

- `[[ $x -gt 1 ]]` when `x` is not a plain decimal number. Bash evaluates it as an expression, so `010` is 8; `[` takes `010` as 10 and reports an error for `a+1`.
- `trap '...' EXIT` when the script stops inside a redirected block, as in `{ cmd; } >log`. Bash prints from the trap into `log`, `dash` to the output of the script. If the trap may print, `purify` warns and names the line.
- `$((x))` when the value of `x` is itself an expression, such as `1+2`.

## How It Is Checked

- A list of every form in the shell grammar is kept in the repository, and each form is marked translated or refused. A test fails if a form is missing from the list.
- Each translated form is run twice, the original under `bash` and the purified version under `sh`. The output and exit code must match.
- A generator builds scripts from the same grammar and compares them in the same way.
- `purify` purifies its own result again before writing it. If that changes anything, it stops with an error.

These are tests, not a proof. Read the diff, and try the purified script somewhere safe before you rely on it.

## Further Reading

- [Determinism](./determinism.md)
- [Idempotency](./idempotency.md)
- [POSIX Compliance](./posix.md)
- [Security Linting](../linting/security.md)
