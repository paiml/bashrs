# Corpus Testing

The corpus holds 18,814 entries in three formats: Bash, Makefile and Dockerfile. Each entry has a Rust input and a text that the generated output must contain. `bashrs corpus run` transpiles all of them and prints a score.

Most of the score is about form: how many entries transpile, that the output is the same each time, and that our own linter finds no error in it. Since 8.4.0 one dimension, B3, is about results. It compares what a script does with what the Rust program does. See [What B3 compares](#what-b3-compares).

## V2 Scoring System

The corpus uses a 100-point V2 scoring system with 9 dimensions:

| Dimension | Points | Description |
|-----------|--------|-------------|
| A: Transpilation | 30 | Does the Rust input parse and transpile without error? |
| B1: Containment | 10 | Does the output contain the expected substring? |
| B2: Exact Match | 8 | Does a full output line match the expected pattern? |
| B3: Behavioral | 7 | Does the script do what the Rust program does? See below. |
| C: Coverage | 15 | Line coverage from an `lcov.info` in the current folder. Without that file, see below. |
| D: Lint Clean | 10 | Does `bashrs lint` find no error in it? SEC001 is left out, because it reports the `eval` that reads an array element. ShellCheck is not run. |
| E: Deterministic | 10 | Does the same input produce byte-identical output? |
| F: Metamorphic | 5 | Does whitespace-varied input produce equivalent output? |
| G: Cross-Shell | 5 | Does the script run without an error of the shell in both `sh` and `dash`? |

### Grading Scale

| Grade | Score |
|-------|-------|
| A+ | >= 97.0 |
| A | >= 93.0 |
| B | >= 85.0 |
| C | >= 75.0 |
| D | >= 65.0 |
| F | < 65.0 |

### What B3 compares

For a Bash entry, B3 runs the script under `sh`, in an empty folder and without network. It compares
the output, the error output and the exit code with those of the Rust program. We compiled each program with `rustc`
once and stored what it did, so a corpus run needs no compiler.

- 16,144 of the 16,970 Bash entries have such a reference. `rustc` does not
  accept the others, or they only declare a command, such as `fn helm(args: &str) {}`. For them the
  script only has to run without an error of the shell.
- An error of the shell fails the entry, also if the rest of the output is right. Up to 8.3.1 a script
  passed that stopped with a syntax error.
- A script has 10 seconds.

For a Makefile entry B3 asks only whether `make -n` can read the file. For a Dockerfile it runs nothing.

## Running the Corpus

```bash
# Full corpus run with V2 scoring
bashrs corpus run

# Show specific entry details
bashrs corpus show B-001

# Show failure analysis
bashrs corpus failures

# Score history
bashrs corpus history
```

## Entry Format

Each corpus entry in `registry.rs` uses the `CorpusEntry::new` constructor:

```rust,ignore
CorpusEntry::new(
    "B-001",                                    // id
    "hello_world",                              // name
    "Basic println transpilation",              // description
    CorpusFormat::Bash,                         // format
    CorpusTier::Basic,                          // tier
    r#"fn main() { println!("Hello"); }"#,     // rust_source (input)
    "Hello",                                    // expected_contains
)
```

- `rust_source`: The Rust code to transpile
- `expected_contains`: A line that must appear in the generated shell output (used for B1 containment and B2 exact match)

## Score

| Dimension | 8.4.0: entries | Points | 8.2.0 to 8.3.1: entries | Points |
|-----------|----------------|--------|-------------------------|--------|
| A: Transpilation | 18,524 of 18,814 | 29.5 of 30 | 18,777 | 29.9 |
| B1: Containment | 18,502 | 9.8 of 10 | 18,755 | 10.0 |
| B2: Exact match | 18,501 | 7.9 of 8 | 18,754 | 8.0 |
| B3: Behavioral | 18,237 | 6.8 of 7 | 18,537 | 6.9 |
| D: Lint clean | 18,523 | 9.8 of 10 | 18,775 | 10.0 |
| E: Deterministic | 18,524 | 9.8 of 10 | 18,777 | 10.0 |
| F: Metamorphic | 18,487 | 4.9 of 5 | 18,709 | 5.0 |
| G: Cross-shell | 18,435 | 4.9 of 5 | 18,721 | 5.0 |
| **Total** | | **83.5 of 85** | | **84.7** |

The score of 8.4.0 is lower because more programs are refused, and because B3 compares results now.
Before, B3 counted a script as good if it ended in time.

The other 15 points are for coverage, and a normal run does not measure it. Without an `lcov.info`,
the command looks for a test named after each entry. In a checkout of this repository it finds none
and gives 0 points, so it prints 83.5. Outside a checkout it cannot look and gives all 15, so it
prints 98.5. Both numbers describe the same result.

The 577 entries that fail B3:

| Entries | Why |
|---------|-----|
| 290 | `bashrs build` refuses the program |
| 206 | A Makefile that `make -n` cannot read |
| 57 | The program has no reference, and the script stops with an error of the shell |
| 16 | The program ends in a panic, such as an overflow, and the script goes on. See [Limitations](overview.md#limitations) and [#1509](https://github.com/paiml/bashrs/issues/1509) |
| 8 | The script needs about 10 seconds or more, mostly for a deep recursion |

On a busy machine a few more scripts run out of time.

## What the score does not show

- **What 826 of the programs should do.** They have no result to compare with. See [What B3 compares](#what-b3-compares).
- **What ShellCheck says.** ShellCheck 0.9.0 (`-s sh`) finds an error in 2 of the 16,680 scripts:
  SC2066, for a loop over an array with one element.
- **Anything about `purify`.** All entries start from Rust or from build files.

## The refused entries

`bashrs build` refuses 290 of the 16,970 Bash entries. 8.3.1 refused 37. Each error names the form and
says what to write instead. The largest groups:

| Entries | Form |
|---------|------|
| 163 | An index into something that is not an array of the same function, or an index that needs a `let` |
| 48 | A field of a struct |
| 17 | A function that returns a value and also prints |
| 10 | A struct |

254 of the 290 are new in 8.4.0. For 137 of them the script of 8.3.1 did something else than the
program, and `rustc` does not accept 114. The other 3 worked. One entry builds now that did not. The
refused entries stay in the corpus and count as failed. A test pins the list, so a new refusal does
not pass unseen.

## The corpus must not be empty (v7.0.2)

A corpus that loads nothing scores **0 failures out of 0 entries**, and that reads
as a clean run to every consumer of the score. Between 2026-03-25 and v7.0.1 the
corpus was exactly that: `rash/src/corpus/registry/corpus_data.rs` had been
replaced by no-op stub loaders, `CorpusRegistry::load_full()` returned an empty
registry, and `bashrs corpus run` reported:

```text
V2 Corpus Score: 0.0/100 (F)
Entries: 0 total, 0 passed, 0 failed (0.0%)
```

v7.0.1 shipped under the headline *"zero false positives on the corpus"*. The
statement was true and meant nothing.

Two things changed in v7.0.2 so this cannot recur silently.

**A gate that fails on an empty corpus.** `test_PMAT245_corpus_registry_not_empty`
asserts the registry loads at least 17,000 entries, and pins entry `B-001` with a
non-empty input and expected output so synthetic filler cannot satisfy the count
either. It runs inside the required CI check.

**The corpus ships as data.** It used to be 9,406 generated `load_*` functions
across 277,890 lines of Rust — a shape that tanks every file-level quality metric
the project tracks, which is precisely why someone was tempted to stub it out
rather than re-encode it. It is now `corpus_data.jsonl`, compiled in with
`include_str!` and parsed once on first use.

To check the corpus yourself:

```bash
bashrs corpus run       # full V2 score across all nine dimensions
bashrs corpus summary   # one line, for CI and scripts
```

If either reports 0 entries, the corpus is broken — not clean.

## The bash corpus for `purify` (v8.1.0)

The entries above start from Rust, Makefile and Dockerfile input. None of them runs
`bashrs purify`, so their score says nothing about it. `purify` has its own corpus of
bash scripts:

```bash
bashrs corpus purify                 # all scripts
bashrs corpus purify --set heldout   # only the scripts no learner may see
bashrs corpus purify --format json   # each script with its output, exit code and files
```

Each script runs under `bash` as written and under `sh` after `purify`, both in an empty
directory. It then counts as one of three:

- **same behaviour**: output, exit code, files and directories are equal. File modes and error text
  are not compared.
- **refused**: `purify` stopped, because POSIX `sh` has no equivalent.
- **wrong**: the purified script does something else.

The command fails if a script gets another result than its entry asks for. So refusing
everything does not give a good score, and one wrong script fails the test job.

The report counts two groups apart: scripts written for the corpus, many of them for a bug
found in `purify`, and random scripts that a generator made from the shell grammar.

### Real scripts

The repository also lists 23 scripts from well-known projects, by link and checksum. They are
not copied into it. Fetch them and add them to the run:

```bash
scripts/fetch-wild-bash.sh bashrs-oracle/data/wild-bash-manifest.tsv wild
bashrs corpus purify --real wild
```

`--real` takes any directory, so you can also point it at your own scripts. Real scripts
install software and change settings, so nothing runs them. They are a third
group in the report:

- **purified**: `purify` wrote a script and `sh -n` can read it. It may still do something else.
- **refused**: `purify` stopped. The report names the line and the reason.
- **sh cannot read**: a bug in `purify`. The command fails.
