# How `purify` Works Inside

This page is for contributors. [What is Purification?](../concepts/purification.md) describes what `purify` does to a script.

## The Steps

1. **Parse.** `shell_parse` reads the script into a tree. Every word, part of a word and redirect knows its place in the text.
2. **Look at the whole script.** `facts` notes what later steps need to know, such as which variables the script sets and whether it uses `set -e`.
3. **Collect edits.** `source_purify` walks through the tree. For each construct it does one of three things: it leaves the text alone, it records an edit (a place in the text and what to put there), or it stops with an error that names the line and the feature.
4. **Apply the edits.** All text outside the edits stays as it was, including comments and blank lines.
5. **Check the result.** `purify` purifies its own output again. If that changes anything, it stops with an error instead of writing the script.

Nothing is printed from the tree. An earlier version did that, and lost everything the tree had no place for, such as redirects and quotes.

An edit that can change what the script does also records a warning with the line number. [What is Purification?](../concepts/purification.md) lists the exceptions, such as `mkdir -p`.

## Where Things Are

The parser is in `rash/src/bash_parser/`:

| File | What it holds |
|---|---|
| `shell_parse.rs` | The parser |
| `shell_ast.rs` | The tree: `Node`, `Kind`, `Word`, `Part`, `Span` |

The rewriting is in `rash/src/bash_transpiler/source_purify/`:

| File | What it handles |
|---|---|
| `mod.rs` | `purify_source`, warnings, errors |
| `commands.rs`, `builtins.rs`, `declarations.rs` | Commands, `echo`, `local`, `export` |
| `conditions.rs`, `arith.rs`, `loops.rs` | `[[ ]]`, `(( ))`, `for ((;;))` |
| `words.rs`, `params.rs`, `operands.rs`, `text.rs` | Quoting, `{a,b}`, `$x` and `${...}` |
| `redirects.rs` | Redirects, here-documents, `<<<` |
| `status.rs`, `variables.rs` | Places where `$?` or a variable differs between bash and `sh` |
| `looked_at.rs` | Commands whose result the script looks at, which stay without `-p` and `-f` |

`purify_source` is the entry point for the library, the command, the REPL and the browser page:

```rust,ignore
use bashrs::bash_transpiler::source_purify::purify_source;

let purified = purify_source("#!/bin/bash\n[[ -f $1 ]] && rm $1\n")?;
println!("{}", purified.code);
for warning in &purified.warnings {
    eprintln!("line {}: {}", warning.line, warning.message);
}
```

## Adding a Translation

Every form of the shell grammar has a line in `source_purify/grammar_rules.yaml`. It says whether the form is translated or refused, with example scripts:

```yaml
- {id: command.time, status: refused, names: "`time`", scripts: ["time true"]}
- {id: command.group, tree: group, status: translated, scripts: ["{ echo a; echo b; }"]}
```

1. Change the line, or add one, and write scripts that show the form in use.
2. Run `cargo test -p bashrs --lib source_purify`. It fails, because the code does not do that yet.
3. Write the code until it passes.

The tests take the scripts from that list, so a new line is tested in these ways without more code:

| Test | What it checks |
|---|---|
| `falsify_PURIFY_016` | The original under `bash` and the result under `sh` print the same and exit with the same status. A refused script names the line and the feature. A part of the grammar without a line fails the test |
| `falsify_PURIFY_018` | The same, with the form inside functions, loops, subshells and `$(...)` |
| `falsify_PURIFY_020` | A `\` with a line break at every place in the script changes nothing |
| `falsify_PURIFY_017` | Random scripts made from the grammar behave the same |

The random test uses a few fixed scripts. To search further, set a seed and a number of scripts:

```bash
PURIFY_SEARCH_SEED=7 PURIFY_SEARCH_CASES=1000 \
  cargo test -p bashrs --lib falsify_PURIFY_017
```

When in doubt, refuse. A refused script costs its author some work; a script that silently does something else costs far more.

## The Older Tree

The library still has an older parser, `BashParser`, with the types `BashAst`, `BashStmt` and `BashExpr`, and a `Purifier` that works on them. `bashrs cfg`, `:parse` and `:load` in the REPL, and `purify --type-check` use this parser. Its tree has no place for some parts of a script, such as here-documents and most redirects, so do not print a script from it. Use `purify_source` instead.

## Further Reading

- [What is Purification?](../concepts/purification.md)
- [Property Testing](./property-testing.md)
- [Mutation Testing](./mutation-testing.md)
