# False Positive Testing

This chapter documents bashrs's comprehensive false positive testing framework, which ensures the linter doesn't flag valid bash patterns as errors.

## What the linter refuses to guess (v6.67.0)

Most false positives in bashrs came from one habit: a rule searching a physical
line for a substring, then reporting as if it had analysed shell. v6.67.0 replaces
that habit in five places. Each is worth knowing, because each also tells you what
the linter will *not* report.

### String literals are not code

Shell-syntax rules see a copy of your script in which the *text* inside quotes has
been replaced by inert filler. So this is clean:

```bash
export PATTERN="PMAT-[0-9]{4}"   # `]` is a regex, not a test expression
grep "^Diff in" file.txt         # `in` is a word, not the for/case keyword
```

Quote characters themselves, and every expansion — `$VAR`, `${VAR}`, `$(...)`,
backticks — stay visible, because an expansion is code. In
`echo "[$(date '+%H:%M')] started"` the brackets are text while `date` is a real
command, and both are treated accordingly.

Rules that are *about* quoting (SC1003, SC1078, SC2016, SC2086, …) are excluded
from this and keep seeing your literals — otherwise fixing a false positive would
buy a false negative. If a quote never closes, the whole mask is discarded from
that point rather than silently hiding the rest of the file.

### `[` must be its own word to be a test command

SC1020 and SC1140 now require what POSIX requires. These are all clean:

```bash
if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then :; fi   # array subscript
if [[ "$line" =~ ^[[:space:]]*fn ]]; then :; fi      # character class
case "$mode" in [0-7][0-7][0-7]) :; ;; esac          # glob pattern
declare -A M; M["a|b"]="c"                           # associative array key
```

while `[ -f file.txt]` and `[ -f x ] extra` are still reported.

### SEC002 reads command position

An expansion supplying the *command word* is not reported — word splitting there
is the documented dispatcher idiom:

```bash
sh_c='sh -c'
[ "$(id -u)" -ne 0 ] && sh_c='sudo -E sh -c'
$sh_c 'docker version'     # not SEC002; shellcheck is silent here too
```

An unquoted expansion in *argument* position still is, including inside a command
substitution — a context SEC002 previously got exactly backwards.

### SEC010/SEC014 require taint, and inspect validators

A path built only from literals is not a traversal risk, so nothing is reported.
A real guard that dominates the use clears the finding:

```bash
case "$1" in ""|*..*|/*) echo "bad name" >&2; exit 2 ;; esac
OUT_DIR="build/$1"
mkdir -p "$OUT_DIR"        # clean: the guard tests traversal and aborts
```

A function counts as a validator only if its **body** tests for traversal and
aborts. Naming a no-op `validate_path` no longer silences anything.

Severity is graded by provenance: proven external input reaching an unguarded path
is an `error`; a variable the file never assigns is a guess about the environment
and reports as a `warning`, so it cannot break your build.

### DET002 follows the timestamp to its sink

The defect is a timestamp reaching a reproducible *output*, not the calling of
`date`. These are clean:

```bash
echo "[$(date '+%F %T')] started" | tee -a "$LOG_FILE"     # a log line
STAMP=$(date -u -d "@${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}" +%Y%m%d)
```

Reading `SOURCE_DATE_EPOCH` is the reproducible-builds remedy and clears the rule,
including for whatever the value then feeds. A timestamp landing in an artifact
name, a hash input or a truncating redirect is still reported, and the message now
names the sink line.

## What 7.0.3 stopped guessing

Six open issues turned out to be one defect wearing several codes: a rule read bytes the
shell never parses as shell, or read a real construct with the wrong grammar. Each fix
lives in the layer that owns the context, and each ships with a test that also asserts
the rule still fires on its true positive.

- `$(( ))` is arithmetic expansion, one word that never splits. SC2046 no longer reports
  it, and no longer reports an assignment RHS, a word inside double quotes or a
  `case $(uname) in` word, where the shell performs no field splitting (#237, #262).
- A `$(` opens a fresh quoting context. In `[ "$(echo "$x >= 80" | bc)" -eq 1 ]` the
  `$x` is quoted twice over; the quoting check (SC2086) asks the shared word analysis instead of counting
  quotes on the line (#241).
- Inside `"…"` a backslash escapes exactly `$`, backtick, `"` and `\`. An escaped
  backtick in a `--body "…"` argument is text, so SC2006, SC2046 and SC2099 stay quiet;
  a real backtick inside double quotes is still code and still reported (#252).
- A here-document body is data for text-matching rules: SC1109 joins SC2104 and SC2188
  in reading the masked copy (#242). `cat <<EOF` to stdout or to a redirect is not a
  useless cat; SC2276 reports only a cat whose heredoc feeds a pipe.
- A Makefile line that is not a recipe never reaches a shell rule, so the word `local`
  in a `## help` comment is no longer a shell declaration (#255).
- SC1012 means what shellcheck's SC1012 means: an unquoted `\t`, `\n` or `\r` the shell
  would drop. Nothing inside single quotes is reported, so `printf 'fmt\n'` is clean
  (#261).

Two older fixes are pinned as regressions in the same test module: an apostrophe inside
a double-quoted string (#235) and a trailing `#` comment after `]` (#258). The contract
is `contracts/linter-lexer-context-v1.yaml`.

## What 7.0.4 stopped guessing

Five rules changed in 7.0.4, each on an issue filed from real use and each
measured on the released 7.0.3 binary before the fix:

- **MAKE010** (#256, #257) now reads the *command word* of each simple command
  in a recipe — never a word inside a quoted string, never a subcommand such
  as the `install` of `cargo install`, and never a plain recipe line where
  make itself stops on failure. A command that already carries a tolerant
  flag (`rm -f`, `rm -rf`, `mkdir -p`, `ln -sf`, `cp -f`) is not "missing
  error handling"; a bare `cp b a` inside an `if` body still is.
- **SEC011** (#264) recognises the early-return guard `[ -n "$WORK" ] || exit 1`
  and `test -n "$WORK" || exit 1` above `rm -rf "$WORK"/…`, exactly as it
  already recognised the `if` and `&&` spellings. An unguarded `rm -rf "$X"/…`
  is still an error.
- **DET002** (#263) detects a *bare* `date` whose stdout reaches a reproducible
  sink — `date > VERSION`, `date >> log`, `date | tee file` — not only the
  `$(date)` substitution form. `date` printed to the terminal is still not a
  determinism finding (a compared timestamp is #232's DET005, a later release).
- **SC2188** (#249) reports a redirection with no command when the line starts
  with a file-descriptor digit: a lone `2>&1` is now reported like a lone `>&2`.
  `cmd 2>&1`, `exec 2>&1`, heredoc bodies and comments are untouched.
- **SC1009 / BRS0001** (#238) no longer reports a comment that merely *leads*
  a non-empty block; a block whose body is only comments is still reported.

The regression tests are `test_PMAT251_gh25{6,7}_*`, `test_PMAT251_gh26{3,4}_*`,
`test_PMAT251_gh249_*` and `test_PMAT251_gh238_*`; the contracts are the
`F-MAKE010-GH25*`, `F-SEC011-GH264-*`, `F-DET002-GH263-*`, `F-SC2188-GH249-*`
and `F-SC1009-GH238-*` falsification entries under `contracts/`.

## What 7.4.2 stopped guessing

7.4.2 carries fifteen fixes, and thirteen of them are linter rules that reported
correct scripts. They fall into three groups, and each group also tells you what
the linter will now *not* report. Every fix keeps its true positive firing.

**Quoted and commented text is not code.** A single-quoted awk or jq program, a
comment and an English sentence are text the shell never runs as shell.

- SC2086 and SC2154 no longer report `$name` inside `'...'` or after a trailing
  `#`: both are linted against the copy with inert text masked (#362). A bare
  `echo $x` is still SC2086.
- Eight rules read a single-quoted awk program as shell: SC2204, SC1075, SC2297,
  SC2102 and SC1099, and SC1012, SC2025 and SC2112 at info level. They join
  `QUOTE_SENSITIVE_RULES`, the rules that read the masked copy (#364).
- SC1087 no longer reads `$s[0]` in a single-quoted jq program as an array
  expansion (#375). `echo "$arr[0]"` is still reported.
- SC1066 no longer reads `$h=` inside a double-quoted string such as
  `s="$s $h=UP"` as an assignment (#388), and SC2242 no longer reads the words
  "case" and "break" in a quoted sentence as a `case` and a `break` (#355). Both
  join `QUOTE_SENSITIVE_RULES`. `$VAR=hello` as a command is still SC1066.
- SC2075 no longer reads `'\\'` followed by another single-quoted string as
  one string with an escaped quote: inside `'...'` a backslash is literal and
  the next quote closes the string, so `tr -d '\\' | grep -ix '…'` is clean
  (#441). `echo 'don\'t'` is still reported.

**A word is found by its place in the command, not by a substring or a line
regex.**

- SEC005 counts a provider prefix such as `sk-`, `ghp_` or `gho_` only at the
  start of a token, so `ci-disk-watch.timer` is not an OpenAI key (#351). A real
  `sk-proj-…` key is still reported; the boundary is the `F-SEC005-BOUNDARY`
  row in `provable-contracts/contracts/linter-security-rules-v1.yaml`.
- SEC012, which reports `eval` of jq output, needs `eval` as a whole shell word,
  so `.eval_count` in a jq filter is not `eval` (#375). `eval "$(jq …)"` behind
  `sudo`, `env X=1`, `command` or `timeout` still fires.
- SEC012 also follows the payload through a variable: `X=$(yq …)` on one line
  and `eval "$X"` on a later one fires, naming the assignment line (#430). A
  literal string or a reassignment clears the name.
- SC2210 and SC2225 find an assignment by word position, so the `pid=` of
  `ps -o pid= --ppid "$$"` is not an assignment (#370). SC2058 takes `test` or
  `[` only as the name of a simple command, so `cargo test -q` is not the `test`
  builtin (#371).
- SC2107 blanks the inside of `$( )`, `$(( ))` and backticks before it looks
  for `||` and `&&`, so `[ "$(stat -c %a "$f" || stat -f %Lp "$f")" = 644 ]`
  is clean (#366). `[ "$a" = x || "$b" = y ]` is still reported.

**DET002 reads the command, not the physical line.**

- A `\`-continued command is one logical line. DET002 resolves the sink across
  the continuation, so a command is judged exactly like its one-line form: a
  timestamp appended to `"$audit_log"` over two lines is clean, as it is on
  one, and a continued command that truncates a file still fires at the
  `date`'s own line (#376).
- `date -d`, `date -r` and `date -f` convert a time they are given (a date
  string, a file's modification time, each line of a file) and read no clock,
  so they are not reported (#386). `date -u +%s > epoch.txt` still is.

Two fixes outside these groups: SC2242 counts `case` and loop nesting instead of
flagging it (#332, closes #331), and the unused x86_64-only `renacer`
dev-dependency is gone, so the crate builds on aarch64 again (#353).

The quoted payloads are pinned in `rash/tests/quoting_literal_payload_guard.rs`,
and the DET002 fixtures are `det002_tests_gh376.rs` and `det002_tests_gh386.rs`.

## What 8.3.0 stopped guessing

Twenty-one reports from real scripts (#1456) had two causes. Most rules read one line at a
time and took text for commands. The others had a wrong idea of the defect they were named
after.

### The file is read once, as commands

`linter::shell_words::Script` splits the whole file into the commands that the shell runs. It
knows quotes, comments, here-documents, `case` patterns and pipelines that go over several
lines. It also knows text that runs later, such as the string in `sh -c '…'` or `eval '…'`.

These lines are clean now:

```bash
echo "Install: curl https://example.com/i.sh | sh"   # SEC008, SEC015: it only prints a pipe
trap 'rm -rf "$tmp"' EXIT                             # REL001: nothing can follow it
echo "guard: cannot read $f" >&2                      # SC2162, BRS0023, REL003: no `read` runs
yq eval '.a' file.yaml                                # SEC001, SEC012: `eval` is an argument
printf 'x\n' || { exit 1; }                           # SC1083: `{` opens a group
[ "$(echo "$a/$b")" = x ]                             # SC2086: both variables are quoted
grep -o '"a":[0-9]*,"b":[0-9]*' f                     # SC2062, SC2140: one quoted pattern
printf '```\n'                                        # BRS0002: Markdown, not backticks
```

A string is data only if the command does not run its arguments, no variable keeps the string,
and the output goes neither to a shell nor to a file. In doubt, the security rules see it. So
these are still reported:

```bash
curl -s https://example.com/i.sh | sh
echo 'curl https://example.com/i.sh | sh' | sh
ssh host 'curl https://example.com/i.sh | sh'
cmd='curl https://example.com/i.sh | sh'
```

The view also finds what the old rules missed: `eval` in backticks (SEC001), and an unquoted
variable in a substitution in double quotes, `"$(dirname $file)"` (SC2086).

### A rule reports what its name says

- **SC2198** needs a declaration. `ids=$1; [ -n "$ids" ]` is a string, whatever its name (#1447).
- **BRS0019** reports `case $x in $y)`, where `$y` is read as a pattern. The word after `case` is
  neither split nor expanded to file names (POSIX 2.9.4.3), so it needs no quotes (#1453).
- **SC2295** is about patterns. `${v#$p}` reads `$p` as a glob; `${v:-$d}` does not (#1450).
- **BRS0018** and **SC2297** need a pipe: `||` is none, and `cat f | sort > out` is ordinary
  shell. SC2297 reports `cat f | sort < other`, where the piped input is lost (#1448).
- **SC2026** reports a word right after a single-quoted string, `'ls 'foo' bar'`. The shell does
  not split `a=b=c` (#1458).
- **SC2086** is silent for a variable that holds only plain text in the whole file,
  `pid=/var/run/x.pid`: the shell has nothing to split. It reports the argument in `x=$(cat $f)`
  and in `LC_ALL=C sort $f` (#1291).
- **SC2320** reports `dd if=$1`, an argument. The value in `file=$1` is not split (#1459).
- **PERF002** reports a substitution that gives the same text on each pass of the loop. One that
  reads a name the loop changes cannot move out of it, and the loop ends at its `done`, also
  when that stands behind other text (#1460).
- **SC2153** accepts `${OUT:-.}`: the script says that `OUT` may be unset (#1467).
- **SC2154** knows that `printf -v name` sets `name` (#1466).

### A constant is not an input

SEC009, SEC010 and SEC020 are about values that somebody else can choose. They now accept a
value that the file proves constant (#1469, #1470, #1471):

```bash
here=$(cd "$(dirname "$0")" && pwd)
exec "$here/tool" "$@"            # SEC020: the program is beside the script

table=users
psql -c "SELECT * FROM $table"    # SEC009: one constant value

case $1 in
    02 | 05) ;;
    *) exit 1 ;;
esac
cp "$1" out/                      # SEC010: only `02` and `05` come this far
```

For a constant, each assignment in the file must be constant, one must always run before the
use, and nothing else may write the name: no `read`, no `eval`, no `printf -v`, no loop, no
`declare "$1"`. `$(pwd)` alone is no proof, because the caller chooses it.

For the `case`, it must stand at the top level and always run, each pattern but the last must
be a plain name, and the last must be `*` and `exit`. It proves nothing when an arm, a loop or
a function can change the value: with `shift` in a later loop, SEC010 reports `$1` again.

Otherwise the finding stays. One thing is not checked: a file that `source` reads can change a
constant.

## Overview

bashrs uses a **Popper Falsification** methodology - every valid bash pattern must pass the linter without triggering false positives. The test suite currently covers **230 structured tests** across two categories:

- **Falsification Tests (F-codes)**: 130 tests for valid patterns that must NOT trigger warnings
- **Simulation Tests (S-codes)**: 100 tests for edge cases that must NOT cause panics

## Running the Tests

```bash
# Run falsification tests (130 F-code tests)
cargo test -p bashrs --test falsification_probar_testing

# Run simulation tests (100 S-code tests)
cargo test -p bashrs --test simulation_probar_testing

# Run bug hunt tests (aggressive edge case discovery)
cargo test -p bashrs --test linter_bug_hunting -- --nocapture

# Run all
cargo test -p bashrs --test falsification_probar_testing --test simulation_probar_testing --test linter_bug_hunting
```

## Falsification Test Categories (F-codes)

### 6.1 Sudo and Permissions (F001-F010)

These tests ensure sudo patterns don't trigger SC2024 false positives:

```bash
# F001: Sudo redirect wrapped - MUST NOT trigger SC2024
sudo sh -c 'echo 1 > /etc/file'

# F002: Sudo tee pattern - MUST NOT trigger SC2024
echo 1 | sudo tee /etc/file

# F003: Sudo tee with output redirect
echo 1 | sudo tee /etc/file >/dev/null
```

### 6.2 Redirection and Pipes (F011-F020)

Valid redirect patterns that must not trigger SC2069:

```bash
# F011: Stdout/stderr order
cmd 2>&1 | other

# F012: Silence pattern
cmd >/dev/null 2>&1

# F013: Bash shorthand
cmd &> file
```

### 6.3 Quoting and Heredocs (F021-F030)

Quoting patterns that must not trigger SC2016 or SC2035:

```bash
# F021: Single quote heredoc is literal
cat << 'EOF'
$var  # This is literal, not expanded
EOF

# F029: Find name glob - MUST NOT trigger SC2035
find . -name '*.json'

# F030: Grep regex pattern
grep -r '*.c' .
```

### 6.4 Variables and Parameters (F031-F045)

Safe parameter expansion patterns:

```bash
# F031: Safe parameter expansion - MUST NOT trigger SC2086
echo "${var:-default}"

# F035: Array count is numeric
echo ${#arr[@]}

# F036: Arithmetic context
(( var++ ))

# F037: Test context - no word splitting in [[ ]]
[[ -n $var ]]
```

### 6.5 Control Flow (F046-F060)

Control structure patterns:

```bash
# F046: Inline if
if true; then echo yes; fi

# F047: Case with default - variable is defined in all branches
case $x in
  a) y=1 ;;
  *) y=2 ;;
esac
echo $y  # y is always defined

# F048: C-style for loop - i is numeric
for ((i=0; i<10; i++)); do
  echo $i  # MUST NOT trigger SC2086
done
```

### 6.6 Builtins and Environment (F061-F070)

Bash builtin variables that must not trigger SC2154:

```bash
# F061: EUID is a bash builtin
echo $EUID

# F063: BASH_VERSION is builtin
echo $BASH_VERSION

# F065: RANDOM is builtin
echo $RANDOM
```

### 6.7 Subshells and Command Substitution (F071-F080)

```bash
# F071: Subshell scope
( cd dir && cmd )

# F079: Block inside command substitution
x=$( { cmd; } )

# F080: Backticks in assignment context
x=`cmd`  # Legacy but valid in assignments
```

### 6.8 Traps and Signals (F081-F090)

```bash
# F081: Trap with single quotes (correct usage)
trap 'rm $tmpfile' EXIT

# F082: Trap with double quotes (intentional early expansion)
trap "echo $v" INT  # User chose double quotes intentionally
```

### 6.9 Parsing and Formatting (F091-F100)

```bash
# F096: Regex operator
[[ $x =~ ^[a-z]+$ ]]

# F098: Brace expansion
echo {1..10}

# F100: ANSI-C quoting
echo $'\t'
```

### 6.10 Arrays (F101-F110)

```bash
# F101: Array index access
arr=(a b c); echo ${arr[0]}

# F103: Associative array
declare -A map; map[key]=val

# F106: Array iteration (properly quoted)
for i in "${arr[@]}"; do echo "$i"; done

# F109: Array indices
echo ${!arr[@]}
```

### 6.11 String Operations (F111-F120)

```bash
# F111: Substring extraction
echo ${var:0:5}

# F112: Pattern substitution
echo ${var/old/new}

# F114: Lowercase transform
echo ${var,,}

# F116: String length
echo ${#var}
```

### 6.12 Arithmetic (F121-F130)

```bash
# F121: Basic arithmetic
echo $((1+2))

# F123: Increment operator
(( i++ ))

# F128: Hex literal
echo $((16#FF))

# F130: Ternary operator
echo $((x<y ? x : y))
```

## Simulation Test Categories (S-codes)

Simulation tests verify that bashrs handles edge cases without panicking.

### S1xx: Unicode and Encoding

```bash
# S101: Latin extended
echo 'héllo wörld'

# S103: Emoji
echo '🚀🔥💻'

# S104: RTL Arabic
var='مرحبا'; echo $var
```

### S2xx: Boundary Conditions

```bash
# S201: 10KB variable
x=aaaa...  # 10,000 characters

# S207: 500-line heredoc
cat << EOF
line 1
...
line 500
EOF

# S208: 20 nested expansions
echo ${x:-${x:-${x:-...}}}
```

### S3xx: Deep Nesting

```bash
# S301: 10 nested ifs
if true; then if true; then ... fi; fi

# S307: 10 nested command substitutions
$($($(...)))
```

### S5xx: Malformed Syntax (Graceful Errors)

```bash
# S501: Unclosed brace - should error gracefully
echo ${

# S503: Missing fi - should error gracefully
if true; then
```

## Adding New Tests

### Adding a Falsification Test

```rust,ignore
// In rash/tests/falsification_probar_testing.rs
// Add to the appropriate category test function
("F131", "your_code_here", "SC2086"),  // Must NOT trigger SC2086
```

### Adding a Simulation Test

```rust,ignore
// In rash/tests/simulation_probar_testing.rs
// Add to the appropriate category test function
("S1011", "code_here", "Description"),  // Must NOT panic
```

## Bug Hunt Tests

Bug hunt tests aggressively probe edge cases and **report** bugs without failing tests.
This allows continuous discovery of potential issues.

### Core Bug Hunt

```bash
cargo test -p bashrs --test linter_bug_hunting -- --nocapture
```

Categories:
- **Unicode Edge Cases**: Japanese, emoji, RTL, combining diacriticals
- **Extreme Nesting**: 5-100 levels of command/param substitution
- **Large Inputs**: 100-50000 character variables, arrays
- **False Positives**: Edge cases that might trigger false warnings
- **Malformed Syntax**: Graceful error recovery testing
- **Escape Sequences**: Hex, octal, ANSI-C escapes

### TUI/Pixel Bug Hunt

```bash
cargo test -p bashrs --test linter_tui_bug_hunting -- --nocapture
```

Categories:
- **Frame Rendering**: TUI frame construction and box drawing
- **Unicode Rendering**: Width consistency with unicode content
- **Snapshot Stability**: Deterministic output verification
- **Frame Sequences**: Multi-frame transition testing
- **Pixel Alignment**: Vertical character alignment
- **Diagnostic Formatting**: Warning/error message display
- **Frame Assertions**: expect_frame() validation
- **Content Truncation**: Long content handling

## Quality Gates

| Test Suite | Count | Target |
|------------|-------|--------|
| Falsification | 130 | 100% pass |
| Simulation | 100 | 100% pass |
| Core Bug Hunt | 6 categories | Report bugs |
| TUI Bug Hunt | 8 categories | Report bugs |
| **Total** | **230+** | **100%** |

All tests must pass before any release.

## See Also

- [Linting Rules Reference](../reference/rules.md)
- [Configuration Reference](../reference/configuration.md)


## What 7.1.0 changed

- **One-line loops.** `for m in a b; do [[ $m == b ]] && { x=1; break; }; done` no longer reports SC2105; the rule follows the loop, not the line. A `break` outside any loop is still reported.
- **Durations are not timestamps.** `elapsed=$(( end - start ))` no longer reports DET002. A wall-clock value in a branch condition is now DET005, a warning, never both.
- **Directive namespaces.** `# shellcheck disable=DET002` is reported (BASHRS001) instead of silently honoured: shellcheck cannot parse a non-SC code and abandons the file. Use `# bashrs disable-line=DET002`.

## Fixed in 7.2.0

Ten false positives and misses found by running bashrs over real scripts, each fixed with a companion test that proves the rule still fires on a true positive, and each pinned by a falsification test the contract verifier checks exists:

| rule | what was wrong |
|---|---|
| SC2046 | fired on a command substitution in an assignment right-hand side when it spanned several lines (a 7.1.0 regression) |
| IDEM002 | read the letters `rm` inside a quoted sentence as an `rm` command |
| PERF002 | reported an arithmetic expansion inside a loop as a command substitution that forks |
| SC2317 | read the word `exit` inside a quoted argument as an exit statement, and missed a real `exit 0` |
| SC2035 | reported a quoted glob passed to `git ls-files` as a shell glob |
| SC2041 | reported a `read` with its own input redirection as consuming the loop's stdin |
| suppression | a `# shellcheck disable=` placed after `set -e` silenced the whole file |
| DET005 | not reported when the same value also reached a DET002 sink |

The two transpiler defects in the same release, an unlowerable method call emitted as `:` and `items.len()` lowering to the string `unknown`, are the same shape: output that runs and is wrong. They now fail loudly.

## A code that meant the wrong thing (7.3.0)

bashrs shipped a rule under the code `SC2106` whose message was "Consider using pgrep instead of grepping ps output". That check is shellcheck's `SC2009`. Shellcheck's `SC2106` is a different rule entirely: a `break` or `continue` inside a subshell leaves only the subshell, so the enclosing loop keeps going.

The consequence was worse than a wrong label. A script carrying `# shellcheck disable=SC2106`, written against shellcheck, silenced bashrs's ps-grep rule instead, and the case shellcheck actually warns about was not implemented at all.

In 7.3.0 the ps-grep check moved to `SC2009` and `SC2106` reports what shellcheck reports. **This is breaking for suppressions**: change `SC2106` to `SC2009` where you meant the ps-grep check.

```sh
# fires SC2009, not SC2106
ps aux | grep my-process

# fires SC2106: the break leaves the subshell, not the loop
for f in *; do
  ( break )
done
```

A rule code is part of a user's committed scripts, so a rename is a real cost. It was weighed against keeping a code that means two different things depending on which tool reads it, and the rename won.


## What 7.4.4 stopped guessing

Five fixes in 7.4.4 change what a rule or the transpiler reports; each ships with a test that also asserts the true positive still fires.

### SEC010 verdict follows taint, not the command

SEC010 decides on provenance. A variable proven to carry external input into an unguarded path is reported. Only when provenance is not proven does the name heuristic apply, and it now reads the **interpolated variable names**, not the whole line. Before 7.4.4 the heuristic searched the entire line, so the command after `cd` changed the verdict: `cargo` contains `ARG`, and a line was graded as if its variable were an argument for that reason alone (#359, #485).

### SC2086 inside unquoted heredoc bodies

In an unquoted heredoc, plain text is not word-split, so a bare `$name` in the body is not an SC2086 finding. A `$( )` or backtick command substitution in the body is a real splitting context and is still checked, including one that spans several body lines. Arithmetic `$(( ))` and an escaped opener stay quiet. A quoted heredoc (`<<'EOF'`) is data and is not scanned (#524, #529):

```bash
cat <<EOF
home is $HOME
files: $(ls $dir)
EOF
```

The `$HOME` line is not reported; `$dir`, inside the substitution, is.

### A heredoc opener is not a shift

The quoting scanner no longer opens a phantom heredoc for `<<` in arithmetic such as `(( (1 << n) ))`, nor for `<<` inside `${...}` or quotes. It also waits for the end of the logical opener line (a `\` continuation, a multi-line `$(` or `${`, an open quote) before it starts the body, so rules that read the masked copy no longer treat script lines as heredoc text (#522, #523).

### The transpiler names the unsupported expression

When Rust source uses an expression the transpiler cannot lower, the error now names the kind and the line instead of the bare "Unsupported expression type". For example `let x = foo()?;` on line 2 reports ``Unsupported expression type: `?` (try operator) at line 2``. The `Unsupported expression type` prefix is unchanged, so anything that matches on it keeps working (#521, #525).

### SC2105 only drops certain non-commands

SC2105 reports `break` or `continue` outside a loop. It no longer fires when the word is not a command: part of a larger word (`escaped-line-break-fails`), the value of a whole-command assignment, or a plain `echo`/`printf` argument. Every other `break` or `continue` outside a loop is still reported (#535, #539).

## What 8.1.0 stopped guessing

### SC2105: an argument is no command

A `break` or `continue` that another command gets as its argument is not reported: `[ "$o" = continue ]`, `log "$x" break`, `echo a > break`. One behind `command`, `builtin`, an assignment or a redirection still is (#1382).

### SC2317: a one-line block may not run

The line after `[ -r "$f" ] || { echo no; exit 1; }`, `ok() { return 0; }`, `if x; then exit 1; fi` or a `case` arm is no longer called unreachable, and an `exit 1` in a here-document or an awk program is text. An `exit N` or `return N` that always runs still makes the next line unreachable, whatever else is on its own line: `echo a; exit 1` or `{ echo a; exit 1; } >&2` (#1382).

Three cases are no longer found:

- `if x; then exit 1; else exit 2; fi` on a single line. Written on several lines it never was.
- a `{` on one line with `exit 1; }` on a later one.
- an `exit 1` below a line that ends in `\|`, which the rule takes for a pipe.

## What 8.3.1 reads as one unit

8.3.1 repairs 13 more reports. A quoted string with a command in it is one unit, and so is
`$(( … ))`. These lines are clean now:

```bash
[ "$(sqlite3 :memory: "select 1+1")" = 2 ]            # SEC009: the query is fixed
[ "$(wc -c < "$f")" != 0 ]                            # SC1106, SC1079
[ $((SECONDS - a[$s])) -gt 1500 ]                     # SC1020, BRS0010: a subscript
case $1 in *[!0-9]*) exit 1 ;; esac; [ "${#1}" = 32 ] # BRS0010: a pattern
curl -s "$url" | sha256sum                            # SEC008, SEC015: no shell
true # wait while it loads, then go on                # SC2135: a comment
```

These are still errors:

```bash
sqlite3 db "select * from t where a = $x"
[ "$x" = 32]
curl -s "$url" | sh
```

SEC022 is a warning, not an error, for a key that the script itself holds and adds only once:

```bash
key="ssh-ed25519 AAAA me"
grep -qxF "$key" ~/.ssh/authorized_keys || printf "%s\n" "$key" >> ~/.ssh/authorized_keys
```

If the key comes from an argument, a file or the network, or if nothing looks for it first, it
stays an error.
