# Allowlist for Contract Builds

`bashrs gate build` and `bashrs action build` turn a YAML contract into a shell script. Before they write anything, they check each step against `contracts/gates/allowlist.yaml` in the current directory. A step may only use a program and flags that the file lists.

```yaml
schema: gate-allowlist/v1
bins:
  jq:
    flags: ["-r", "--"]
    flags_with_value: ["--arg"]
  git:
    subcommands:
      rev-parse: {flags: ["--short"]}
  sort:
    flags: ["-u"]
    flags_with_value: ["-o"]
    writes: {flags: ["-o"]}
  cp:
    flags: ["-r"]
    flags_with_value: ["-t"]
    writes: {target_flags: ["-t"], operands: last}
  dd:
    flags: []
    writes: {prefixes: ["of="]}
```

| Key | Meaning |
|-----|---------|
| `flags` | Flags without a value |
| `flags_with_value` | Flags that take the next word as their value |
| `subcommands` | A separate entry for each subcommand, instead of `flags` |
| `writes` | Which arguments name a file the program writes |

Programs that run other programs, such as `sh`, `xargs` or `env`, cannot be listed.

## Saying What a Program Writes

`writes` takes one or more of these keys:

| Key | What is written | Example |
|-----|-----------------|---------|
| `flags` | The value of the flag | `sort -o FILE` |
| `target_flags` | The value of the flag; the operands are only read | `cp -t DIR SRC` |
| `prefixes` | The rest of an operand that starts with the prefix | `dd of=FILE` |
| `operands` | `last` or `all` operands | `cp SRC FILE`, `tee FILE FILE` |

An **action** is refused if a step writes a path that its contract does not list in `side_effects.paths`. A **gate** only measures, so a step that names a marked output is always refused. A gate does not need marks, so a program without one is not checked there.

In an action, a program that exists to write files, such as `cp`, `mv`, `rm`, `tee`, `dd`, `install` or `touch`, needs a `writes` entry. Without one the build stops:

```text
step `copy`: `cp` writes files, but the allowlist does not mark how (`writes`)
```

A flag in both `flags` and `flags_with_value`, such as `--backup[=TYPE]`, takes no next word: `--backup FILE` is a flag and an operand. A flag marked in `writes` may be in `flags_with_value` only.

Three forms are read strictly:

- For a marked option with one dash, `-o=FILE` or `-ro=FILE` counts as writing both `FILE` and `=FILE`, because programs differ. Write `-o FILE` instead. Without a mark it is read as `FILE` only.
- A listed flag may not go around a marked one. With `-t` marked, `-rt` is refused when the list is read, because `cp -rt DIR` writes to `DIR`. Write `-r -t DIR` instead, or mark `-rt` too. With `--target-directory` marked, `--targ` is refused, because it is short for it.
- A parameter used as an operand of a program with `prefixes` counts as a write, because its value could start with the prefix.

## Limits

- Paths are compared as written. `cp a out/dir` needs `out/dir` declared, not `out/dir/a`.
- An entry that marks the wrong argument is not noticed.
- `target_flags` says that the operands are only read. `mv -t DIR a` also removes `a`, so for `mv` do not list `-t`; mark `operands: all`.
- An option that starts with `-o` is also read as `-o` with a value: `-out plan` counts as an output named `ut`, marked or not. Declare that name too, or use another spelling if the program has one.
- `--output`, `--output-file`, `--output-document`, `--output-directory` and shortened forms such as `--output-dir` are always read as outputs, also after `--`.
- Mark every spelling of a flag that you list. `-t` and `--target-directory` are two flags here: a mark on `-t` alone covers neither `--target-directory` nor `--targ`.
- Mark a flag by its full name. A longer option that starts with a marked name is taken for a different option (`--output-format` beside `--output`), so marking only `--targ` does not cover `--target-directory`.
- A gate does not require a `writes` entry. A program listed for a gate without one, such as `touch`, is accepted.
