# Release notes

One section per release. `release-lint` rule R5 reads the headings: every tag that has been cut keeps its section, and every version open work names has one before the tag is cut.

Sections for releases before v7.1.0 carry the tag's own annotated message, which is the record that exists for them. From v7.1.0 the full notes live in `CHANGELOG.md` and the section here points at it.

## v7.6.0

A minor (197 commits since v7.5.0): uniform CLI grammar (`bashrs script comply|score`, `bashrs surface` with intents, `comply --self-test`), `sovereign-update` dispatch (#647), purify equivalence & ShellCheck drift harness (#850, #852), `SC2156 -> BRS0037` rename (#1048), ShellCheck 0.8.0 parity & config/make/dockerfile/bench fixes, WASM load-time tensor validation, unified `[profile.ci]` (#1043), and DP-1/DP-5 stable-only release workflow (#1045). Full notes in `CHANGELOG.md`.

## v7.5.0

A minor: `bashrs parse --format json` (#548), the build commit in `--version` (#557), `bashrs update --check` and the once-per-day update notice (#377, #567, #570); shellcheck-parity fixes for SC2086, SC2046 and ten more rules (#236, #526); DET001/DET002/SEC010 fixes; `jugar-probar` dropped for RUSTSEC-2026-0543 (#563). Full notes in `CHANGELOG.md`. The forjar-parity phases (PMAT-253) and the remaining #236 gaps (SC2154 on a sourced variable, SC1004 across a multi-line quoted argument) are carried to the next release.

## v7.4.5

A patch: SC1078 no longer fires on a `$` before the closing quote inside `"$(...)"` (#546, #547); the gnu release binaries are built against a glibc 2.31 floor and the build checks it (#527, #531); one CI action bump (#549). Full notes in `CHANGELOG.md`.

## v7.4.4

A patch: SEC010 verdict keyed on taint (#485); heredoc opener not opened by arithmetic shifts, `${...}` or continued lines (#523); SC2086 only fires inside command substitutions in unquoted heredoc bodies (#529); the parser's unsupported-expression error names the expression kind and line (#525); SC2105 drops only certain non-commands, and path guards in the repo's own shell files turn the self-lint gate green (#539); gate unit tests no longer run the real `cargo deny check` (#541); `aprender-train` 0.72.6 with the RUSTSEC-2026-0459 ignore dropped (#520); PR Gate on `pull_request` (#491); root README as a pv SHACL-checked artifact (#518); one CI action bump (#530). Full notes in `CHANGELOG.md`.

## v7.4.3

A patch: a tagged release now gets its binaries, with the aarch64 targets built natively (#505, #507); SC2168/SC2151/SC2152 fire only in command position (#438, #486); SEC010 severity no longer depends on an unrelated earlier line (#359, #482); SC1044 no longer reads an arithmetic shift as a heredoc (#474); BRS0009 (SC2096) counts redirection operators, not `>` characters (#431, #434); `batuta-common` is dropped and `aprender`/`entrenar` move to 0.72, clearing the zip and zstd advisories (#466, #469); three CI action bumps (#446, #447, #448) and the cargo-deny entry for RUSTSEC-2024-0449 (#455), and `rash/build.rs` no longer reads `binding.yaml` through `serde_yaml_ng`, so `bashrs` itself no longer pulls `unsafe-libyaml` (#452). The other look-ahead fixes (#440, #349) had not merged and move to the next release. Full notes in `CHANGELOG.md`.

## v7.4.2

A patch release with fifteen fixes. It was first cut on 2026-09-20 with the four below and was not tagged before eleven more merged, so the tag carries all fifteen.

SEC005 read `sk-` inside a word as a hardcoded OpenAI key (#351). The provider prefixes were matched as bare substrings, so `TIMER="ci-disk-watch.timer"` was reported as a secret and forjar's `ci-disk-watch-timer-enable` failed its apply-gate on every intel and gx10 converge — bashrs refusing a script bashrs ships. A prefix now counts only at a token start; property tests assert both directions and `F-SEC005-BOUNDARY` makes the boundary a contract row.

The unused `renacer` dev-dependency broke every aarch64 build (#353). It is x86_64-only and nothing linked it. Dropped.

SC2242 counted case/loop nesting instead of flagging it (#332, closes #331).

SC2242 then reported an English sentence as an error (#355). Counting was right for code and made the literal case worse: `echo "could not break the matcher — this case discriminates nothing"` opens a case depth on the word "case" and finds `break` in "break the matcher", so prose became a diagnostic. The rule joins `QUOTE_SENSITIVE_RULES`, which hands it the masked copy — the parser-free answer the module's own comment asked for. It is also wired into the allowlist's `(code, check_fn)` pair list: without that the rule was declared quote-sensitive and the property test never ran it, which is bashrs#266's root cause again (two hand-maintained lists with nothing tying them together) and is what bashrs's own `test_GH226_quoting_allowlist_names_only_rules_that_exist` caught. `test_PMAT355_sc2242_fires_on_the_unmasked_sentence` is the negative control: the rule must report the raw sentence and be silent once masked, so the silence is the masking working and not a rule that fires on nothing.

The nine that merged after the first cut are all linter rules that reported correct scripts. SC2086 and SC2154 fired on `$name` inside `'...'` and after a trailing `#` (#362). Eight rules, among them SC2204, SC1075 and SC2297, read a single-quoted awk program as shell (#364). SC1087 read `$s[0]` in a single-quoted jq program as an array expansion, and SEC012 read `.eval_count` as `eval` (#375). SC2107 read `[ "$(a || b)" = x ]` as `[ a || b ]` (#366). SC2210 and SC2225 found assignments, and SC2058 found the `test` builtin, by line regex instead of by word position, so `ps -o pid= --ppid` read as an assignment and `cargo test -q` as the `test` builtin (#370, #371). SC1066 read `$h=` inside a double-quoted string as an assignment (#388). DET002 lost the destination of a `\`-continued command (#376), and reported `date -d`, `date -r` and `date -f`, which convert a time they are given and read no clock (#386).

Two more merged after the second cut. SC2075 read `'\\'` followed by another single-quoted string as one string with an escaped quote and reported an Error on a correct script, so forjar's I8 gate refused a completion check that strips the backslashes nmcli prints in a MAC (`tr -d '\\' | grep -ix '…'`); `echo 'don\'t'` still fires (#439, #441). And SEC012 missed `eval "$X"` when `X` was assigned from `$(yq …)`, `$(jq …)` or `$(curl …)` a line earlier; it now remembers the assignment and fires on the later `eval`, naming the line (#428, #430).

The nightly build changed too. Its Linux assets were built on Ubuntu 24.04 and needed glibc 2.39; both Linux legs now build on glibc 2.31 and are checked to run on Ubuntu 22.04's 2.35, and an aarch64-linux asset ships (#380, #385). It builds whenever the `nightly` tag is not at HEAD, instead of when a commit landed in the last 24 hours, a window that never retried a failed build on a quiet day (#397).

Full notes: the `[7.4.2]` section of `CHANGELOG.md`.

## v7.4.1

A patch release with four fixes.

`bashrs fix` rewrote working scripts into different programs (#335). SC2081 and SC2016 paired single quotes across the whole line, so `' PASS "$TD/append.yaml" '` read as one string, and SC2081's fix, marked safe, rewrote it in double quotes without escaping. Five arguments became two, and a `trap` body began expanding when the trap was set. Quotes are now paired inside the words the shell lexer delimits. SC2081's fix is safe-with-assumptions, applied only with `--assumptions`. `apply_fixes` also refuses any fix, from any rule, whose result merges two words of a command, adds or removes a command, or adds an unquoted expansion.

The security gate read a missing `cargo-deny` as a security violation (PMAT-266). It now tells an absent tool, a clean run and real violations apart.

The keyring tests raced on the process environment, and `keyring init` wrote nothing (#339, #341). Path resolution read `$BASHRS_KEYRING` and `$HOME` from the process while the tests set them per-PROCESS, so the module passed alone and 61 of the binary's 150 tests failed together, differently each run. Resolution is a pure function of its two arguments now, and `keyring init` saves the file it reports creating. 61/150 failures before, 0/150 after.

`corpus-score`'s sandbox masked the repository it was told to run from (#340). `bwrap` mounted a tmpfs over `/tmp` and then executed `$(PWD)/target/debug/bashrs`, so from any checkout under `/tmp` the release gate could not start. `$(PWD)` is re-exposed READ-ONLY, which is what `--ro-bind / /` already granted outside `/tmp`.

Full notes: the `[7.4.1]` section of `CHANGELOG.md`.

## v7.4.0

Tagged 2026-09-12, published to crates.io, verified with `cargo install bashrs --version 7.4.0`.

The required check lints the whole workspace (#233): `ci / lint` and `make release-gate` both ran a clippy scoped to the root stub package, and now name the workspace; making the tree clean under it took six kinds of fix, including an orphan test fragment in bashrs-wasm whose tests had never compiled. A nightly workflow runs `cargo test --workspace` — the integration targets, doctests and examples the required check skips. The self-lint is gate S, with a per-file ratchet (`make dogfood-selflint`, PMAT-253 decision D4). `std::env::var` is an environment read again rather than a command substitution of a command that does not exist, its Result methods have exact POSIX spellings, an `unwrap_or` default is spelled for the expansion it sits in, and arithmetic inside a `capture()` string is no longer read as command substitution (PMAT-265). 222 corpus entries (18,592 to 18,814) and a release bar that ratchets to the last shipped count.

Measured at the gate: 15,693 library tests, coverage 95.08 percent, corpus 18,814 entries at 99.4/100 (A+) with 0 failures, GATE S PASS, `pv lint contracts` gate 4 at 86 of 86.

Full notes: the `[7.4.0]` section of `CHANGELOG.md`.

## v7.3.0

Tagged 2026-09-12.

Three deferred decisions taken by blind quorum and implemented. **Breaking:** the rule bashrs called `SC2106` was shellcheck's `SC2009` and has moved there; `SC2106` now reports a `break` or `continue` inside a subshell. Change `# shellcheck disable=SC2106` to `SC2009` if you suppressed the ps-grep check.

Added: `len()` on a string lowers to `${#var}`, `to_string()` is the value, and `unwrap_or` lowers to the unset-only default `${var-d}` so a set-but-empty value survives. Methods with no honest POSIX spelling still fail the transpile naming the method.

Fixed: the corpus runner sandboxes itself, so a corpus run cannot write into the repository or the real home directory.

Full notes: the `[7.3.0]` section of `CHANGELOG.md`.

## v7.2.0

Tagged 2026-09-11.

v7.2.0 — ten dogfooding fixes, pv from theatre to gate, coverage at 95, a Pareto PR gate

Full notes: the `[7.2.0]` section of `CHANGELOG.md`.

## v7.1.0

Tagged 2026-09-11.

v7.1.0 - transpiler and directive fixes, DET005, dogfood gates, publish from a tag, +225 corpus entries

Full notes: the `[7.1.0]` section of `CHANGELOG.md`.

## v7.0.4

Tagged 2026-09-10.

v7.0.4 - false-positive fixes, dependency refresh, corpus growth

Full notes: the `[7.0.4]` section of `CHANGELOG.md`.

## v7.0.3

Tagged 2026-09-10.

v7.0.3 - six lexer-context false positives fixed; SC1012 takes shellcheck's meaning

Full notes: the `[7.0.3]` section of `CHANGELOG.md`.

## v7.0.2

Tagged 2026-09-09.

v7.0.2 - the corpus is back: 17,942 entries, measured 84.4/100 (B)

Full notes: the `[7.0.2]` section of `CHANGELOG.md`.

## v7.0.1

Tagged 2026-08-30.

bashrs 7.0.1 — zero false positives on the corpus, with every SEC finding intact

Full notes: the `[7.0.1]` section of `CHANGELOG.md`.

## v7.0.0

Tagged 2026-08-30.

bashrs 7.0.0 — SCxxxx is ShellCheck's namespace, and five lexer false positives are gone

Full notes: the `[7.0.0]` section of `CHANGELOG.md`.

## v6.68.0

Tagged 2026-08-21.

bashrs 6.68.0

## v6.67.0

Tagged 2026-08-18.

v6.67.0         v6.67.0 — the linter stops pattern-matching text

## v6.66.3

Tagged 2026-08-12.

bashrs 6.66.3

## v6.66.1

Tagged 2026-04-27.

v6.66.1 - CI fixes for binary-release multi-target builds

## v6.66.0

Tagged 2026-04-08.

v6.66.0 — Quality & Coverage Release

## v6.65.0

Tagged 2026-02-27.

v6.65.0 - Coverage milestone: 95.04% line coverage

## v6.64.0

Tagged 2026-02-15.

v6.64.0 — COMPLY system, gradual types, 30+ parser fixes, 99.2/100 A+

## v6.63.0

Tagged 2026-02-13.

v6.63.0 — corpus expansion, transpiler improvements, linter hardening

## v6.62.0

Tagged 2026-02-10.

v6.62.0 — Variable shadowing, 15,106 corpus entries

## v6.61.0

Tagged 2026-02-10.

v6.61.0 — 2 P0 transpiler fixes, 14,712 corpus entries

## v6.60.0

Tagged 2026-02-07.

v6.60.0 - Corpus Expansion & CLI Test Coverage

## v6.57.0

Tagged 2026-01-20.

docs(book): add DSL built-in functions reference

## v6.56.0

Tagged 2026-01-18.

v6.56.0 - Issue Triage Release

## v6.55.0

Tagged 2026-01-18.

Release v6.55.0 - Fix SC2128, SC2031, SC2154 false positives (Issue #132)

## v6.52.0

Tagged 2026-01-12.

release: v6.52.0 - Linter Enhancements & Dependency Updates

## v6.50.0

Tagged 2026-01-06.

v6.50.0 - Logic Extraction for EXTREME TDD

## v6.49.0

Tagged 2026-01-04.

v6.49.0 - 95% Test Coverage Achieved

## v6.48.0

Tagged 2025-12-30.

v6.48.0 - Test Coverage Improvements

## v6.47.0

Tagged 2025-12-29.

v6.47.0 - Lint fixes and test stabilization

## v6.46.0

Tagged 2025-12-21.

v6.46.0 - Probar Integration + Examples

## v6.45.0

Tagged 2025-12-21.

v6.45.0 - FP018 stderr redirect fix

## v6.44.0

Tagged 2025-12-16.

v6.44.0 - Complete Parser Bug Fixes

## v6.43.0

Tagged 2025-12-15.

v6.43.0 - TUI Module & WASM Cleanup

## v6.42.0

Tagged 2025-12-07.

v6.42.0 - ML-Powered Quality Gates

## v6.41.0

Tagged 2025-11-27.

v6.41.0 - bashrs-oracle Integration

## v6.40.0

Tagged 2025-11-27.

v6.40.0 - Fast Coverage Tests

## v6.39.0

Tagged 2025-11-25.

v6.39.0 - Verificar Integration & Parser Improvements

## v6.36.1

Tagged 2025-11-24.

v6.36.1 - Dependency Optimization

## v6.36.0

Tagged 2025-11-23.

v6.36.0 - Quality fixes and linter enhancements

## v6.35.0

Tagged 2025-11-15.

v6.35.0 - Complete bashrs Book with 100+ Examples

## v6.34.0

Tagged 2025-11-12.

v6.34.0 - Issue #1: Fix auto-fix invalid syntax bug

## v6.33.0

Tagged 2025-11-07.

v6.33.0 - Critical Auto-fix Bug Fix

## v6.32.1

Tagged 2025-11-07.

v6.32.1 - Fix SC2154 false positives for loop variables

## v6.32.0

Tagged 2025-11-07.

v6.32.0 - Dockerfile Linting & MAKE010 False Positive Fix

## v6.31.2

Tagged 2025-11-06.

v6.31.2 - Clippy Fixes and Documentation Streamlining

## v6.31.0

Tagged 2025-11-04.

v6.31.0 - Major Documentation Release + SEC Batch Testing

## v6.30.1

Tagged 2025-11-03.

v6.30.1 - Critical Parser Bug Fix

## v6.29.0

Tagged 2025-11-03.

v6.29.0 - Rule Registry 100% Complete

## v6.28.0-dev-snapshot

Tagged 2025-11-02.

v6.28.0-dev Development Snapshot - Shell-Specific Filtering Foundation

## v6.28.0

Tagged 2025-11-03.

v6.28.0 - Memory Measurement for Benchmarking

## v6.27.1

Tagged 2025-11-02.

v6.27.1 - Complete Linter Integration for Zsh

## v6.27.0

Tagged 2025-11-02.

v6.27.0 - Shell Type Detection for Zsh Compatibility

## v6.26.0

Tagged 2025-11-02.

v6.26.0 - Memory Measurement for Benchmarking

## v6.25.0

Tagged 2025-11-01.

v6.25.0 - Scientific Benchmarking Command

## v6.24.3

Tagged 2025-11-01.

v6.24.3 - Code Complexity Reduction via EXTREME TDD

## v6.24.2

Tagged 2025-10-31.

v6.24.2 - 7 SC Linter Ignored Test Fixes

## v6.24.1

Tagged 2025-10-31.

v6.24.1 - Linter Rule Bug Fixes

## v6.24.0

Tagged 2025-10-31.

v6.24.0 - ZERO Clippy Warnings (100% Clean)

## v6.23.0

Tagged 2025-10-31.

v6.23.0 - REPL DevEx Improvements & Quality Validation

## v6.22.0

Tagged 2025-10-30.

v6.22.0 - REPL Debugging Enhancements

## v6.21.0

Tagged 2025-10-30.

v6.21.0 - REPL Purification & Explanation

## v6.20.0

Tagged 2025-10-29.

v6.20.0 - REPL File Completion and Multi-line Input

## v6.19.0

Tagged 2025-10-29.

v6.19.0 - Interactive REPL Enhancements

## v6.18.1

Tagged 2025-10-29.

v6.18.1 - Code Quality Cleanup

## v6.18.0

Tagged 2025-10-29.

v6.18.0 - File Type-Aware Quality Scoring

## v6.17.1

Tagged 2025-10-29.

v6.17.1 - Critical Fix: Empty Function Builtin Shadowing

## v6.17.0

Tagged 2025-10-29.

v6.17.0 - Formatter Complete (15/15 tests passing)

## v6.16.2

Tagged 2025-10-29.

v6.16.2 - Function shorthand syntax + formatter improvements

## v6.16.1

Tagged 2025-10-29.

v6.16.1 - Complete test expression string equality support

## v6.16.0

Tagged 2025-10-29.

v6.16.0 - Parser improvements for test expressions

## v6.15.0

Tagged 2025-10-28.

v6.15.0 - Formatter Status Clarification

## v6.14.0

Tagged 2025-10-28.

v6.14.0 - Bash Script Formatting (INITIAL Release)

## v6.13.0

Tagged 2025-10-28.

v6.13.0 - Coverage Tracking (Bash Quality Tools)

## v6.12.0

Tagged 2025-10-28.

v6.12.0 - Comprehensive Quality Audit

## v6.11.0

Tagged 2025-10-28.

v6.11.0 - Bash Quality Scoring

## v6.10.0

Tagged 2025-10-28.

v6.10.0 - Bash Quality Tools MVP

## v6.9.0

Tagged 2025-10-28.

v6.9.0 - A+ Grade Quality Achievement

## v6.8.0

Tagged 2025-10-28.

v6.8.0 - A Grade Quality Achievement

## v6.7.0

Tagged 2025-10-28.

v6.7.0 - REPL Interactive Features

## v6.6.0

Tagged 2025-10-27.

v6.6.0 - REPL State + Sprint 32 Makefile Assessment

## v6.5.0

Tagged 2025-10-26.

v6.5.0 - Hybrid Workflow Documentation Complete

## v6.4.0

Tagged 2025-10-26.

v6.4.0 - REPL Foundation Release

## v6.3.0

Tagged 2025-10-26.

v6.3.0 - Production Quality Release with Critical Bug Fixes

## v6.2.0

Tagged 2025-10-22.

v6.2.0 - Major Documentation Release

## v6.1.0

Tagged 2025-10-22.

v6.1.0 - Shell Configuration Management

## v6.0.0

Tagged 2025-10-22.

v6.0.0 - 🏆 100% ShellCheck Coverage MILESTONE! 🏆

## v5.0.0

Tagged 2025-10-22.

v5.0.0 - 80% ShellCheck Coverage Milestone

## v4.8.0

Tagged 2025-10-21.

v4.8.0 - Sprint 114: 70% Milestone (Array Safety & Test Expressions)

## v4.3.0

Tagged 2025-10-21.

v4.3.0 - 50% ShellCheck Coverage MILESTONE! 🎉

## v4.2.0

Tagged 2025-10-21.

v4.2.0 - Sprints 106-107: 10 New Linter Rules

## v4.1.0

Tagged 2025-10-21.

v4.1.0 - Sprint 100 Milestone: Grep/Trap Safety

## v4.0.0

Tagged 2025-10-21.

v4.0.0 - Major Release: 84 Total Rules

## v3.1.0

Tagged 2025-10-20.

v3.1.0 - ShellCheck Phase 2: 15 New Linter Rules

## v3.0.0

Tagged 2025-10-20.

v3.0.0 - Phase 1 Complete: Makefile World-Class

## v2.1.1

Tagged 2025-10-19.

v2.1.1 - Sprint 80 FAST Validation + Bug Fixes

## v2.1.0

Tagged 2025-10-19.

v2.1.0 - Fix Safety Taxonomy

## v2.0.1

Tagged 2025-10-19.

v2.0.1 - Critical Auto-Fix Bug Fix (Issue #1)

## v2.0.0

Tagged 2025-10-19.

Release v2.0.0 - Makefile Linting + Book Accuracy + CLI Integration

## v1.4.0

Tagged 2025-10-18.

Release v1.4.0: CLI Integration for Makefile Purification (Sprint 69)

## v1.3.0

Tagged 2025-10-14.

v1.3.0: Mutation Testing Excellence - 100% kill rate on is_string_value

## v1.2.1

Tagged 2025-10-11.

fix: Priority-based conflict resolution for auto-fix (v1.2.1)

## v1.2.0

Tagged 2025-10-11.

feat: Add auto-fix capability with --fix flag (v1.2.0)

## v1.1.0

Tagged 2025-10-10.

examples: Add practical Bash→Rust purification workflow demonstration

## v1.0.0-rc3

Tagged 2025-10-10.

Release v1.0.0-rc3: Automatic Test Generator

## v1.0.0-rc2

Tagged 2025-10-09.

v1.0.0-rc2: Mutation Testing Excellence - Sprint 25 Day 2

## v1.0.0-rc1

Tagged 2025-10-04.

Release v1.0.0-rc1: First release candidate

## v1.0.0

Tagged 2025-10-10.

Release v1.0.0 - Rash Stable Release

## v0.9.3

Tagged 2025-10-03.

Release v0.9.3: Expanded Standard Library

## v0.9.2

Tagged 2025-10-03.

v0.9.2 - Property Test Enhancement (Sprint 23)

## v0.9.1

Tagged 2025-10-03.

v0.9.1 - Mutation Testing Analysis (Sprint 24)

## v0.9.0

Tagged 2025-10-03.

v0.9.0 - Standard Library Release

## v0.8.0

Tagged 2025-10-03.

v0.8.0 - While Loops Release

## v0.7.0

Tagged 2025-10-03.

docs: Add mutation testing specification

## v0.6.0

Tagged 2025-10-03.

v0.6.0: Match expressions with POSIX case statements

## v0.5.0

Tagged 2025-10-02.

Release v0.5.0 - For Loops (Sprints 16-18)

## v0.4.0

Tagged 2025-10-02.

Release v0.4.0 - Production Ready (Sprints 1-11)

## v0.3.3

Tagged 2025-07-07.

feat: Add comprehensive crates.io metadata

## v0.3.2

Tagged 2025-07-07.

chore: bump version to 0.3.2 for crates.io release

## v0.3.1

Tagged 2025-06-05.

feat: Include compile and playground features by default in v0.3.1

## v0.3.0

Tagged 2025-06-05.

Release v0.3.0 - Binary Compilation, Interactive Playground & Formal Verification

## v0.2.1

Tagged 2025-06-05.

feat: Simplify RASH CI/CD workflow by removing edge case jobs

## v0.2.0

Tagged 2025-06-04.

Release v0.2.0: Major Technical Debt Reduction & Code Quality Improvements

## v0.1.0

Tagged 2025-06-04.

Release v0.1.0 - Initial release with multi-platform support
