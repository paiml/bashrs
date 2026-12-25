# Configuration

bashrs has no configuration file that applies to all commands. You set things with options on the command line. A few commands also read a file of their own.

## Configuration files

| File | Read by | What it sets |
|---|---|---|
| `.bashrs-fmt.toml` | `bashrs format` | The layout, see below |
| `.bashrsignore` | `bashrs lint` | Files and rules to skip, see [Ignore File](./ignore-file.md) |
| `.pmat-gates.toml` | `bashrs gate` | Which quality gates run, and their limits |
| `.bashrs/comply.toml` | `bashrs script comply` | Which files are checked against which rules |
| `installer.toml` | `bashrs installer` | The steps of an installer, see [Installer](../installer/overview.md) |

A missing file means the default settings. `bashrs gate` and `bashrs installer` need theirs.

### `.bashrs-fmt.toml`

`bashrs format` looks for this file next to the script, then in the current folder.

```toml
indent_width = 2
use_tabs = false
normalize_functions = true
inline_then = true
space_before_brace = true
preserve_blank_lines = true
max_blank_lines = 2
ignore_patterns = []
```

These are the defaults. A setting that you leave out keeps its default.

| Setting | Effect |
|---|---|
| `indent_width` | Spaces for each level |
| `use_tabs` | Indent with tabs instead |
| `normalize_functions` | Write `function f()` and `function f` as `f()` |
| `inline_then` | Put `then` and `do` on the line of the `if` or the loop |
| `space_before_brace` | Write `f() {` instead of `f(){` |
| `preserve_blank_lines` | Keep blank lines |
| `max_blank_lines` | Most blank lines in a row |
| `ignore_patterns` | Files that `format` leaves as they are, for example `["vendor/**", "*.bats"]`. Paths are resolved (following symlinks) relative to the folder of `.bashrs-fmt.toml`; a pattern without a `/` matches the resolved file name anywhere |

`quote_variables` and `use_double_brackets` are accepted, but have no effect. `format` only changes the layout. To quote variables, use `bashrs purify`.

## Options for building from Rust

These options come before the command. They apply to `bashrs build`, `bashrs compile` and `bashrs verify`, which make a shell script from Rust code. The other commands accept and ignore them.

| Option | Values | Default |
|---|---|---|
| `--validation` | `none`, `minimal`, `strict`, `paranoid` | `minimal` |

```bash
bashrs --validation strict build install.rs -o install.sh
```

`--target`, `--verify` and `--strict` are accepted before the command too, but have no effect yet: every script is POSIX sh.

`bashrs <command> --help` lists the options of each command.

## Environment variables

| Variable | Effect |
|---|---|
| `NO_COLOR` | Any value turns colors in error messages off. `TERM=dumb` does the same |
| `SOVEREIGN_DISABLE_UPDATE_CHECK` | Set to `1` to stop bashrs from looking for a newer version. In CI, where `CI` is set, it never looks |
| `BASHRS_HISTORY_PATH` | Where `bashrs repl` keeps its history. The default is `~/.bashrs_history` |
| `RASH_DEBUG` | Any value prints the causes of an error below it |

## See also

- [CLI Commands](./cli.md)
- [Exit Codes](./exit-codes.md)
- [Ignore File](./ignore-file.md)
