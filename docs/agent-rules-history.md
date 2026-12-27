# Agent rules history (moved out of CLAUDE.md, 2026-11-25)

Reference material cut from `CLAUDE.md` to keep the loaded chain small. Nothing was dropped:
the rules stay in `CLAUDE.md` as one-liners, and the full original text follows verbatim.
Sections below are the original headings; each is reachable from the Why/History pointers.

## Contract-First, Workflow 1/2, status
See the "CRITICAL: Contract-First Design", "Project Context" and "Workflow 1" sections of the original below.

## STOP THE LINE (Andon Cord)
The P0 ticket template, the 10-step EXTREME TDD fix process and the verification checklist are in the original below.

## CLI Testing Protocol
The assert_cmd pattern, tool-validation list and quality gates are in the original below.

## PMAT integration / coverage / mutation / unwrap policy
Measured figures (2025-11-21, 2026-03-20), lint config and enforcement notes are in the original below.

## Release Protocol
The full 5-phase release checklist with commands is in the original below.

## WebAssembly (WASM)
Toolchain, canary tests, performance baselines, browser matrix, phases are in the original below.

## Stack documentation search (batuta oracle)
Commands are in the original below.

---

# Original CLAUDE.md (verbatim, as of 75f668c8f)

## Original: Rash Development Guidelines

## CRITICAL: Contract-First Design

**NEVER write code before writing a provable contract.**

All code changes MUST have a corresponding contract (YAML in ../provable-contracts/contracts/<project>/ or .pmat-work/<TICKET>/contract.json) BEFORE implementation. This is enforced by `pmat comply` CB-1400.

- Use `pmat comply check` to verify contract coverage
- Minimum verification level: L1 (recommended L3+)
- See docs/agent-instructions/provable-contract-first-agents.md for the full workflow

## Project Context
**Rash (bashrs)** is a shell safety and purification tool:

### 🚨 IMPLEMENTATION STATUS (Updated: 2024-10-18)

**What's IMPLEMENTED (v1.4.0)**:
- ✅ **Bash → Purified Bash**: Parse bash scripts and output deterministic, idempotent POSIX sh (70% production-ready)
- ✅ **Makefile Purification**: Parse and purify Makefiles (v1.4.0)
- ✅ **Security Linter**: 8 critical security rules (SEC001-SEC008)
- ✅ **Determinism/Idempotency Rules**: 6 DET/IDEM linter rules

**What's PLANNED (v3.0+)**:
- ⏸️ **Rust → Safe Shell**: Write Rust code, transpile to shell (infrastructure partial, not production-ready)
- ⏸️ **Full Linter**: 800+ rules (current: 14 rules, 1.75% complete)

---

### PRIMARY WORKFLOW: Bash → Purified Bash (v1.4.0 - WORKING)

Ingest messy bash scripts and output purified, safe, deterministic POSIX shell.

**Purification pipeline**:
1. Parse legacy bash (with $RANDOM, timestamps, non-idempotent code)
2. Apply semantic transformations (determinism + idempotency enforcement)
3. Generate purified POSIX sh (safe to re-run, deterministic)

**Why this is valuable**:
- Clean up existing bash scripts automatically
- Remove non-deterministic patterns ($RANDOM, timestamps, process IDs)
- Make operations idempotent (mkdir -p, rm -f, ln -sf)
- Ensure POSIX compliance (passes shellcheck)
- Quote all variables for injection safety

**Current Status**: 70% production-ready (needs docs, examples, performance tuning)

---

### FUTURE WORKFLOW: Rust → Safe Shell (v3.0+ - PLANNED)

**Vision**: Write REAL Rust code, test with standard Rust tooling, then transpile to provably safe, deterministic POSIX shell scripts.

**Current State**:
- ⚠️ Partial stdlib infrastructure (function name mappings exist)
- ❌ Rust parser/analyzer not implemented
- ❌ Rust std → shell implementation incomplete
- ❌ No production examples or tests

**Estimated Work**: 12-16 weeks from current state

This workflow is **deferred to v3.0+** to focus on completing the working Bash purifier.

---

## Workflow 1: Bash → Purified Bash (PRIMARY - WORKING)

Transforms non-deterministic bash ($RANDOM, timestamps) into safe, idempotent POSIX sh with -p/-f flags.

---


---

## Code Search (pmat query)

**NEVER use grep or rg for code discovery.** Use `pmat query` instead -- it returns quality-annotated, ranked results with TDG scores and fault annotations.

```bash
# Find functions by intent
pmat query "shell ast parsing" --limit 10

# Find high-quality code
pmat query "bash builtin" --min-grade A --exclude-tests

# Find with fault annotations (unwrap, panic, unsafe, etc.)
pmat query "command execution" --faults

# Filter by complexity
pmat query "pipe handling" --max-complexity 10

# Cross-project search
pmat query "rust codegen" --include-project ../depyler

# Git history search (find code by commit intent via RRF fusion)
pmat query "fix redirect handling" -G
pmat query "fix redirect handling" --git-history

# Enrichment flags (combine freely)
pmat query "parser" --churn              # git volatility (commit count, churn score)
pmat query "builtin" --duplicates          # code clone detection (MinHash+LSH)
pmat query "command handler" --entropy             # pattern diversity (repetitive vs unique)
pmat query "shell transpilation" --churn --duplicates --entropy --faults -G  # full audit
```

## Development Principles

### EXTREME TDD Definition

**EXTREME TDD** is traditional Test-Driven Development enhanced with comprehensive quality gates:

**Formula**: EXTREME TDD = TDD + Property Testing + Mutation Testing + Fuzz Testing + PMAT + Examples

**Components**:
1. **TDD (RED → GREEN → REFACTOR)**: Write failing test → Implement → Clean up
2. **Property Testing**: Generative tests with 100+ cases (proptest)
3. **Mutation Testing**: Verify test quality with ≥90% kill rate (cargo-mutants)
4. **Fuzz Testing**: Automated input generation to find edge cases (when applicable)
5. **PMAT Quality Gates**: Code complexity (<10), quality score (≥9.0), TDG verification
6. **Example Verification**: `cargo run --example` must pass for all relevant examples


### Quality Targets
- Test coverage >95%, complexity <10
- Purified scripts pass shellcheck
- Performance: <100ms transpilation, <10MB memory

---

## 🚨 STOP THE LINE Protocol (Andon Cord)

**CRITICAL**: When validating GNU Bash Manual transformations (Workflow 2), **STOP THE LINE** immediately when a bug is discovered.

### When to Pull the Andon Cord

**STOP IMMEDIATELY** if you discover:
1. ❌ **Missing implementation** - Bash construct not parsed correctly
2. ❌ **Incorrect transformation** - Bash→Rust or Rust→Purified output is wrong
3. ❌ **Non-deterministic output** - Purified bash contains $RANDOM, $$, timestamps, etc.
4. ❌ **Non-idempotent output** - Purified bash not safe to re-run (missing -p, -f flags)
5. ❌ **Test failure** - EXTREME TDD test fails (RED without GREEN)
6. ❌ **POSIX violation** - Generated shell fails `shellcheck -s sh`

### STOP THE LINE Procedure

When you find a bug during Bash manual validation:

```
🚨 STOP THE LINE - P0 BUG DETECTED 🚨

1. HALT all validation work
2. Document the bug clearly
3. Create P0 ticket
4. Fix with EXTREME TDD
5. Verify fix with comprehensive testing
6. ONLY THEN resume validation
```

### P0 Ticket Creation

Create ticket following this template:

```markdown
## P0: [Short Description]

**Severity**: P0 - STOP THE LINE
**Category**: [Parser|Transformer|Emitter|Verifier]
**Found During**: GNU Bash Manual validation (Task ID: <TASK-ID>)

### Bug Description
Clear description of what's broken.

### Expected Behavior
- Input: `<bash code>`
- Rust: `<expected rust>`
- Purified: `<expected purified bash>`

### Actual Behavior
- Input: `<bash code>`
- Actual Rust: `<actual rust output>`
- Actual Purified: `<actual purified output>`
- Error: `<error message if any>`

### Reproduction
1. Step-by-step reproduction
2. Minimal test case

### Impact
How this affects Bash manual coverage and workflows.
```

### Fix with EXTREME TDD + PmaT

**MANDATORY FIX PROCESS**:

#### Step 1: RED Phase (Write Failing Test)
```rust
#[test]
fn test_<bug_description>() {
    // ARRANGE: Set up test case from bug report
    let bash_input = "<failing bash code>";

    // ACT: Run transformation
    let result = transform(bash_input);

    // ASSERT: Verify expected behavior
    assert_eq!(result.rust_code, "<expected rust>");
    assert_eq!(result.purified_bash, "<expected purified>");
    assert!(result.is_deterministic());
    assert!(result.is_idempotent());
}
```

Run test: `cargo test test_<bug_description>`
**VERIFY IT FAILS** ❌ (This is RED phase)

#### Step 2: GREEN Phase (Implement Fix)
- Fix the parser/transformer/emitter code
- Run test: `cargo test test_<bug_description>`
- **VERIFY IT PASSES** ✅ (This is GREEN phase)

#### Step 3: REFACTOR Phase
- Clean up implementation
- Extract helper functions if needed
- Ensure complexity <10
- Run full test suite: `cargo test`
- **ALL 808+ TESTS MUST PASS** ✅

#### Step 4: REPL VERIFICATION (Interactive Validation)
**NEW**: Validate feature interactively in REPL to catch integration issues

```bash
# Start bashrs REPL
$ bashrs repl

# Test the bash construct manually
bashrs> x=5
bashrs> echo $x
5

# Test edge cases interactively
bashrs> echo ${x:-default}
5
bashrs> echo ${unset:-fallback}
fallback

# Test complex scenarios
bashrs> for i in 1 2 3; do echo $i; done
1
2
3
```

**Why REPL Verification?**
- Catches integration issues unit tests miss
- Validates real-world interactive usage
- Improves developer confidence in transformations
- Documents REPL-specific edge cases

**Document findings**: Note any REPL-specific issues discovered for future reference

**VERIFY REPL BEHAVIOR MATCHES SPECIFICATION** ✅

#### Step 5: Property Testing
```rust
#[cfg(test)]
mod property_tests {
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn prop_<bug_description>_always_deterministic(
            input in "<regex pattern for valid inputs>"
        ) {
            let result = transform(&input);
            // Verify determinism property
            prop_assert!(result.is_deterministic());
        }
    }
}
```

Run: `cargo test prop_<bug_description>`
**VERIFY PROPERTY HOLDS** ✅

#### Step 6: Mutation Testing
```bash
# Run mutation testing on fixed module
cargo mutants --file src/<module>/<fixed_file>.rs

# TARGET: ≥90% kill rate
```

**VERIFY** mutation score ≥90% ✅

#### Step 7: pmat Verification
**NEW**: Verify code quality with paiml-mcp-agent-toolkit

```bash
# Verify code complexity
$ pmat analyze complexity --max 10
✅ All functions below complexity 10

# Verify overall quality score
$ pmat quality-score --min 9.0
✅ Quality score: 9.5/10

# Verify against specification (if applicable)
$ pmat verify --spec rash.spec --impl target/debug/bashrs
✅ Implementation matches specification
```

**Why pmat Verification?**
- Ensures code complexity stays manageable (<10)
- Verifies overall code quality metrics
- Catches quality issues missed by standard tooling
- Provides objective quality scoring

**Address any issues detected** before proceeding

**VERIFY PMAT QUALITY GATES PASS** ✅

#### Step 8: Example Verification
**NEW**: Verify real-world usage with example programs

```bash
# Find relevant examples
ls examples/*.rs | grep <feature>

# Run example to verify it works
cargo run --example quality_tools_demo
cargo run --example <relevant_example>

# Check example output
# - No panics
# - Expected behavior
# - Good user experience
```

**Why Example Verification?**
- Validates real-world usage patterns
- Catches API usability issues
- Ensures examples stay synchronized with code
- Provides confidence for users

**Examples to verify**:
- `quality_tools_demo` - General quality tools
- `<feature>_example` - Feature-specific examples

**VERIFY EXAMPLES RUN SUCCESSFULLY** ✅

#### Step 9: Integration Testing
```rust
#[test]
fn test_integration_<bug_description>() {
    // End-to-end test: bash → rust → purified → shellcheck
    let bash = "<original bash>";
    let rust = bash_to_rust(bash);
    let purified = rust_to_purified(&rust);

    // Verify shellcheck passes
    assert!(shellcheck_passes(&purified));

    // Verify determinism
    let purified2 = rust_to_purified(&rust);
    assert_eq!(purified, purified2);
}
```

Run: `cargo test test_integration_<bug_description>`
**VERIFY INTEGRATION WORKS** ✅

#### Step 10: Regression Prevention
- Add test to permanent test suite
- Update BASH-INGESTION-ROADMAP.yaml
- Mark task as "completed"
- Document in CHANGELOG.md

### Verification Checklist (EXTREME TDD)

Before resuming validation, verify ALL of these:

- [ ] ✅ **RED**: Failing test written and verified to fail
- [ ] ✅ **GREEN**: Implementation fixed, test passes
- [ ] ✅ **REFACTOR**: Code cleaned up, complexity <10
- [ ] ✅ **REPL VERIFICATION**: Interactive validation completed, behavior matches specification
- [ ] ✅ **All tests pass**: 17,000+ tests, 100% pass rate
- [ ] ✅ **Property test**: Property tests pass (100+ generated cases)
- [ ] ✅ **Mutation test**: ≥90% kill rate on fixed module
- [ ] ✅ **pmat VERIFICATION**: Quality gates pass (complexity <10, quality score ≥9.0)
- [ ] ✅ **Example verification**: `cargo run --example` passes for relevant examples
- [ ] ✅ **Integration test**: End-to-end workflow verified
- [ ] ✅ **Shellcheck**: Purified output passes POSIX compliance
- [ ] ✅ **Documentation**: CHANGELOG, roadmap updated
- [ ] ✅ **Ticket closed**: P0 marked as RESOLVED

### Resume Validation

**ONLY AFTER** all checklist items are ✅, you may resume GNU Bash manual validation.


---

## Critical Invariants

### Workflow 1 (Bash → Purified Bash) - PRIMARY
1. **Behavioral equivalence**: Purified bash must behave same as original
2. **Determinism**: Remove all $RANDOM, timestamps, process IDs
3. **Idempotency**: Add -p, -f flags for safe re-run (mkdir -p, rm -f, ln -sf)
4. **POSIX compliance**: Every purified script must pass `shellcheck -s sh`
5. **Safety**: All variables quoted to prevent injection
6. **Test coverage**: >85% on all parser/transformer/generator modules

### Workflow 2 (Rust → Shell) - FUTURE (v3.0+)
1. **POSIX compliance**: Every generated script must pass `shellcheck -s sh`
2. **Determinism**: Same Rust input must produce byte-identical shell output
3. **Safety**: No injection vectors in generated scripts
4. **Idempotency**: Operations safe to re-run
5. **Rust std mapping**: Comprehensive std::fs, std::process, std::env coverage

## Verification with paiml-mcp-agent-toolkit
```bash
# Verify bash purification (Workflow 1 - PRIMARY)
pmat verify --spec rash.spec --impl target/debug/bashrs

# Test purified scripts
pmat test --shell-matrix "sh,dash,ash" --input examples/*.sh

# Analyze purified output quality
pmat analyze complexity --max 10
pmat quality-score --min 9.0

# Future: Verify Rust → Shell transpilation (Workflow 2 - v3.0+)
# pmat test --shell-matrix "sh,dash,ash" --input examples/*.rs
```

## Documentation Standards

### Roadmap Format
**CRITICAL**: All roadmaps MUST be YAML (.yaml), not markdown. See `ROADMAP.yaml` and `docs/BASH-INGESTION-ROADMAP.yaml`.

---

---

## 🧪 CLI Testing Protocol (MANDATORY)

**CRITICAL**: All CLI testing MUST use `assert_cmd` crate. Using `std::process::Command` directly for CLI testing is a **quality defect**.

### assert_cmd Pattern (Mandatory)

```rust
// MANDATORY: Add to dev-dependencies in Cargo.toml
// [dev-dependencies]
// assert_cmd = "2.0"
// predicates = "3.0"

use assert_cmd::Command;
use predicates::prelude::*;

/// Helper function to create rash command
fn rash_cmd() -> Command {
    Command::cargo_bin("rash").expect("Failed to find rash binary")
}

#[test]
fn test_rash_parse_basic() {
    rash_cmd()
        .arg("parse")
        .arg("examples/hello.sh")
        .assert()
        .success()
        .stdout(predicate::str::contains("AST"));
}

#[test]
fn test_rash_purify_deterministic() {
    rash_cmd()
        .arg("purify")
        .arg("examples/messy.sh")
        .arg("--output")
        .arg("output.sh")
        .assert()
        .success()
        .stdout(predicate::str::contains("Purified"));
}

#[test]
fn test_rash_transpile_rust_to_shell() {
    rash_cmd()
        .arg("transpile")
        .arg("examples/install.rs")
        .assert()
        .success()
        .stdout(predicate::str::contains("#!/bin/sh"));
}
```

**Never Use**: `std::process::Command` for CLI testing.

### Test Naming Convention
**Format**: `test_<TASK_ID>_<feature>_<scenario>` (e.g. `test_PARAM_POS_001_positional_params_basic`)

### Rash CLI Tool Validation Protocol

For every new Rash CLI feature, test with ALL relevant tools:

**Core Tools** (validate EVERY feature):
1. `rash parse <file>` - Parse bash/Makefile to AST
2. `rash purify <file>` - Purify bash/Makefile
3. `rash transpile <file>` - Transpile Rust to shell
4. `rash lint <file>` - Lint bash/Makefile
5. `rash check <file>` - Type-check and validate

**Quality Tools** (validate for production features):
6. `rash ast <file>` - Output AST in JSON format
7. `rash analyze <file>` - Analyze complexity and safety

**Testing Tools** (validate test infrastructure):
8. Property tests (proptest) - 100+ cases per feature
9. Mutation tests (cargo-mutants) - ≥90% kill rate
10. Integration tests - End-to-end workflows


### CLI Testing Quality Gates

Before marking any CLI feature as "completed":

- [ ] ✅ **assert_cmd**: All CLI tests use `assert_cmd::Command`
- [ ] ✅ **Test naming**: All tests follow `test_<TASK_ID>_<feature>_<scenario>` convention
- [ ] ✅ **Tool validation**: Feature tested with all relevant Rash CLI tools
- [ ] ✅ **Success cases**: Happy path tests pass
- [ ] ✅ **Error cases**: Error handling tests pass
- [ ] ✅ **Edge cases**: Boundary conditions tested
- [ ] ✅ **Property tests**: Generative tests pass (100+ cases)
- [ ] ✅ **Mutation tests**: ≥90% kill rate on CLI-related code
- [ ] ✅ **Integration tests**: End-to-end CLI workflows verified
- [ ] ✅ **Documentation**: CLI usage documented in README/docs


---

## Tools

- `cargo test` - Test actual Rust code
- `cargo build` - Build Rust code (before transpilation)
- `cargo clippy` - Lint Rust code
- `cargo llvm-cov` - Measure coverage (we use llvm, not tarpaulin)
- `cargo mutants` - Mutation testing
- `shellcheck` - Validate generated shell output
- `pmat` - Quality analysis with paiml-mcp-agent-toolkit
- `assert_cmd` - **MANDATORY** for all CLI testing

## PMAT Integration (v2.200.0+)

**Status**: Fully integrated with paiml-mcp-agent-toolkit v2.200.0

### Quality Scoring

```bash
# Rust project quality score (0-134 scale)
pmat rust-project-score --path . --verbose
# Current: 127.0/134 (94.8%, Grade A+)

# Repository health score (0-100 scale)
pmat repo-score --path .
# Current: 84.5/100 (Grade B+)
```

### Pre-commit Hooks

**MANDATORY**: Pre-commit hooks are installed for automatic quality enforcement.

```bash
# Install pre-commit hooks (PMAT-managed)
pmat hooks install

# Check hook status
pmat hooks status

# View hook configuration
cat .git/hooks/pre-commit
```

**Pre-commit Quality Gates**:
- Complexity analysis (max cyclomatic: 30, cognitive: 25)
- SATD (Self-Admitted Technical Debt) detection
- Auto-enforced on every commit

### Workflow Prompts

PMAT provides pre-configured workflow prompts for EXTREME TDD development:

```bash
# List available workflow prompts
pmat prompt show --help

# Code coverage enforcement (>85% target)
pmat prompt show code-coverage --format text

# Debug with Five Whys root cause analysis
pmat prompt show debug --format text

# Quality gate enforcement (12 gates)
pmat prompt show quality-enforcement --format text

# Security audit and fixes
pmat prompt show security-audit --format text
```

### Code Quality Analysis

```bash
# Complexity analysis
pmat analyze complexity --path rash/src/

# Technical debt grading (TDG)
pmat analyze tdg --path rash/src/

# Self-admitted technical debt (SATD)
pmat analyze satd --path .

# Dead code detection
pmat analyze dead-code --path .
```

### Quality Gates Configuration

Workspace lints are configured in `Cargo.toml`:

```toml
[workspace.lints.rust]
unsafe_op_in_unsafe_fn = "deny"
unreachable_pub = "warn"
missing_docs = "warn"
rust_2018_idioms = "warn"

[workspace.lints.clippy]
# Cloudflare-class defect prevention (2025-11-18 outage)
# Measured posture (Cargo.toml, 7.0.4): both are `allow` — CI runs -D warnings and the
# pre-existing calls are tracked as long-term remediation; `deny` is the target, not the gate.
unwrap_used = { level = "allow", priority = 1 }
expect_used = { level = "allow", priority = 1 }
checked_conversions = "warn"
dbg_macro = "warn"
todo = "warn"
unimplemented = "warn"
```

### Known Issues (Tracked)

**CRITICAL** (Cloudflare-class defect):
- unwrap() calls in production code are pre-existing debt (rust-project-score counted 289; the Cargo.toml comment says 649; the September 2026 quality report counted 998 in non-test `.rs`) — the figures disagree and none is a gate
- Workspace lints are `allow` for `unwrap_used`/`expect_used` (see above); `deny` is the target once the debt is paid
- Long-term remediation tracked in separate issue
- See Cloudflare outage 2025-11-18: unwrap() panic caused 3+ hour outage

**Dependency Health**:
- 2 unmaintained dependencies (fxhash, instant) via pforge-runtime
- Non-critical warnings, no security vulnerabilities

### Test Coverage Metrics (2026-03-20)

**Current Coverage**: ~91% (target: 95%) ⚠️

```bash
# Run coverage analysis
make coverage

# Results (17,000+ tests):
# - Coverage: ~91% (last measured 2025-11-21)
# - Functions: ~96% coverage
# - Regions: 90.66% coverage
```

**Coverage by Category**:
- Core linter rules: 95-100% (excellent)
- REPL modules: 90-99% (excellent)
- Parser modules: 80-90% (good)
- Test infrastructure: 95-100% (excellent)
- Low coverage areas (needs improvement):
  - `bash_parser/semantic.rs`: 47.06% (complex semantic analysis)
  - `test_generator/core.rs`: 54.84% (test generation logic)
  - `wasm/api.rs`: 55.46% (WASM bindings, Phase 0)

### Mutation Testing (EXTREME TDD)

**Status**: Tooling installed and configured, ready for use ✅

```bash
# Run mutation testing on entire project (30-60 min)
cargo mutants

# Run on specific file (faster, ~5-10 min)
cargo mutants --file rash/src/linter/rules/det001.rs

# Run with specific tests only
cargo mutants --file rash/src/linter/rules/det001.rs -- --test det001
```

**Configuration**: `.cargo/mutants.toml`
- Test package: bashrs only (for the server: `cargo mutants -p rash-mcp --test-package rash-mcp`)
- Timeout multiplier: 2.0x (for property tests)
- Excludes: tests/*, benches/*, *_test.rs

**Tooling**: cargo-mutants v25.3.1 ✅

**Target**: ≥80% mutation score (EXTREME TDD standard)

**Note**: Full mutation testing is long-running. Use focused mutation tests on modified files during development.

### Recent Improvements (2025-11-21)

- ✅ **Workspace lints configured**: Rust and Clippy lints enabled
- ✅ **Pre-commit hooks installed**: PMAT-managed automatic quality checks
- ✅ **Quality score improved**: 118.0/134 → 127.0/134 (+9 points, +6.7%)
- ✅ **Grade improved**: A+ (88.1%) → A+ (94.8%)
- ✅ **Tooling category**: 52.5/130 → 61.5/130 (+9 points, +6.9%)
- ✅ **Coverage measured**: 91.23% line coverage (exceeds 85% target)
- ✅ **Coverage tooling**: cargo-llvm-cov v0.6.21 operational
- ✅ **Mutation testing**: cargo-mutants v25.3.1 installed and configured

## Quality Standards

All outputs must meet:
- ✅ 100% shellcheck compliance (POSIX)
- ✅ 100% determinism tests pass
- ✅ 100% idempotency tests pass
- ✅ >95% code coverage
- ✅ Complexity <10
- ✅ Mutation score >90% (updated target)
- ✅ Zero defects policy
- ✅ **NEW**: All CLI tests use `assert_cmd`
- ✅ **NEW**: All tests follow `test_<TASK_ID>_<feature>_<scenario>` naming
- ⏳ **TARGET**: Zero unwrap() in production code (Cloudflare-class defect prevention) — not yet enforced; see the unwrap() Policy below

### unwrap() Policy (Cloudflare-Class Defect Prevention)

**CRITICAL**: unwrap() causes production panics. See Cloudflare outage 2025-11-18.

**Rules**:
1. **Production code (lib)**: BANNED - use `expect()` with descriptive messages
2. **Tests**: ALLOWED - use `#![allow(clippy::unwrap_used)]` at module level
3. **Examples**: ALLOWED - for brevity in educational code

**Enforcement** (measured, 7.0.4):
- Workspace lint: `unwrap_used = { level = "allow", priority = 1 }` — NOT enforced today; flipping it to `deny` reds CI until the pre-existing calls are removed
- Makefile `lint-check`: denies `clippy::unwrap_used` explicitly (the only place the rule is enforced; run it before adding new calls)
- Pre-commit: clippy runs, but with the workspace `allow`

**Rationale**:
- unwrap() panics on None/Err → production crashes
- expect() provides context → easier debugging
- Tests can use unwrap() for simplicity (known-valid inputs)

---

## 📦 Release Protocol (MANDATORY)

**CRITICAL**: Every release MUST be published to both GitHub AND crates.io. Following Toyota Way principles, releasing is NOT complete until both distribution channels are updated.

### 📅 Release Schedule (Any Day — Gate-Driven)

**Releases ship on ANY day, as soon as the quality gates are green.** There is no
day-of-week restriction on crates.io publishes.

**Why gate-driven rather than calendar-driven?**
1. **The gate is the signal, not the calendar.** A release is safe when the checks
   that prove it safe are green — Friday adds nothing a passing gate does not.
2. **Fixes reach users when they are ready.** Holding a verified P0 fix for a
   calendar slot leaves users on the defect for up to six days.
3. **Batching is a risk multiplier.** A weekly window encourages several changes
   per release; smaller, more frequent releases are easier to bisect and revert.
4. **Revert is cheap and always available.** `cargo yank` plus a patch release is
   the real safety net, and it works on any day.

**The bar for any release, any day** — all of these, no exceptions:
- Every item in the Release Checklist below passes.
- `required_check` (`gate`) is green on the merge commit, not just on the branch.
- `bashrs corpus run` reports **>= 17,942 entries** and its score is recorded in
  the CHANGELOG. A corpus that loads nothing scores 0 failures out of 0 entries
  and reads as a clean run — see #284, which shipped through v7.0.1 that way.
- The release notes state what was measured, not what was assumed.

**Rollback**: `cargo yank --vers <version>` immediately, then fix forward with a
patch release. Yanking does not break existing lockfiles.

### Release Checklist

**MANDATORY steps for ALL releases** (major, minor, patch):

#### Phase 1: Quality Verification (STOP THE LINE if any fail)
- [ ] ✅ **All tests pass**: `cargo test --lib` (100% pass rate required)
- [ ] ✅ **Integration tests pass**: All CLI and end-to-end tests
- [ ] ✅ **Clippy clean**: `cargo clippy --all-targets -- -D warnings`
- [ ] ✅ **Format check**: `cargo fmt -- --check`
- [ ] ✅ **No regressions**: All existing features still work
- [ ] ✅ **Shellcheck**: All generated scripts pass `shellcheck -s sh`
- [ ] ✅ **Book updated**: `./scripts/check-book-updated.sh` (enforces book examples pass and book is updated)

#### Phase 2: Documentation (Required before release)
- [ ] ✅ **CHANGELOG.md updated**: Complete release notes with:
  - Version number and date
  - All bug fixes with issue numbers
  - All new features
  - Breaking changes (if any)
  - Migration guide (if needed)
  - Quality metrics (tests passing, coverage, etc.)
- [ ] ✅ **README.md updated**: If new features added
- [ ] ✅ **Version bumped**: Update `Cargo.toml` workspace version
- [ ] ✅ **Book updated**: New features documented in `book/` with tested examples
  - Run `mdbook test book` to verify all examples compile and pass
  - Update relevant chapters (getting-started, concepts, linting, config, etc.)
  - Add new examples for significant features
  - **CRITICAL**: Cannot release without book update (enforced by `./scripts/check-book-updated.sh`)

#### Phase 3: Git Release
- [ ] ✅ **Commit created**: `git add` all changes, create commit with:
  ```bash
  git commit -m "release: v<version> - <brief description>

  <detailed release notes>

  🤖 Generated with Claude Code
  Co-Authored-By: Claude <noreply@anthropic.com>"
  ```
- [ ] ✅ **Git tag created**: Annotated tag with release notes
  ```bash
  git tag -a v<version> -m "v<version> - <description>

  <release notes summary>"
  ```
- [ ] ✅ **Pushed to GitHub**: Both commit and tags
  ```bash
  git push && git push --tags
  ```

#### Phase 4: crates.io Release (MANDATORY - DO NOT SKIP)

**Any day, gate-driven** (see Release Schedule above): publish as soon as Phase 1-3 are green.

- [ ] ✅ **Verify the gates, not the calendar**: `gate` green on the merge commit
- [ ] ✅ **Dry run verification**: Test the publish process
  ```bash
  cargo publish --dry-run
  ```
- [ ] ✅ **Review package contents**: Verify what will be published
  ```bash
  cargo package --list
  ```
- [ ] ✅ **Publish to crates.io**: Actually publish the release
  ```bash
  cargo publish
  cargo publish -p bashrs-runtime  # If multi-crate workspace
  ```
- [ ] ✅ **Verify publication**: Check https://crates.io/crates/bashrs
- [ ] ✅ **Test installation**: Verify users can install
  ```bash
  cargo install bashrs --version <version>
  ```

#### Phase 5: Verification (Post-Release)
- [ ] ✅ **GitHub release visible**: Check https://github.com/paiml/bashrs/releases
- [ ] ✅ **crates.io listing updated**: Verify version on crates.io
- [ ] ✅ **Installation works**: Test `cargo install bashrs`
- [ ] ✅ **Documentation builds**: Check docs.rs/bashrs
- [ ] ✅ **Public site updated** (#1386): the book and the `purify` page, from a clean checkout of the tag
  ```bash
  make site
  git worktree add ../bashrs-pages gh-pages
  cp -R target/site/. ../bashrs-pages/
  cd ../bashrs-pages
  git add -A
  git commit -m "site: v<version>"
  git push origin gh-pages
  ```
  - Never force-push `gh-pages`: to undo, revert the commit and push
  - Read it back after some minutes. Both comparisons must print nothing, then purify a script on the page:
    ```bash
    curl -s https://paiml.github.io/bashrs/print.html | cmp - target/site/print.html
    curl -s https://paiml.github.io/bashrs/showcase/ | cmp - target/site/showcase/index.html
    ```

### Release Types (SemVer)
- **MAJOR**: Breaking changes
- **MINOR**: New features (backward compatible)
- **PATCH**: Bug fixes only

---


## 🌐 WebAssembly (WASM) Development

**Status**: Phase 0 Complete - Feasibility Demonstrated
**Target**: NASA-level quality for WOS and interactive.paiml.com deployment

### WASM Philosophy: Mission-Critical Quality

bashrs WASM provides shell script analysis in browsers for production systems:
- **WOS (Web Operating System)**: Real-time shell script linting
- **interactive.paiml.com**: Educational bash tutorials
- **Production websites**: Config file validation

**Zero tolerance for failure** - users depend on these tools.

### Tools (NEVER use Python!)

**Primary: Ruchy (WASM-optimized HTTP server)**
```bash
# Ruchy is verified by bashrs and optimized for WASM
cd rash/examples/wasm
ruchy serve --port 8000 --watch-wasm

# Why Ruchy?
# ✅ Correct MIME types for .wasm (application/wasm)
# ✅ CORS headers for local development
# ✅ Watch mode for auto-rebuild
# ✅ Verified by bashrs (not Python!)
# ✅ Zero configuration needed
```

**Alternative: Pure Bash**
```bash
# If ruchy unavailable, bash works too
cd rash/examples/wasm
bash -c 'while true; do printf "HTTP/1.1 200 OK\nContent-Type: text/html\n\n$(cat index.html)" | nc -l 8000; done'
```

**❌ NEVER use Python**:
```bash
# ❌ WRONG - Do not use python3 -m http.server
# ❌ WRONG - bashrs doesn't depend on Python
# ✅ RIGHT - Use ruchy or bash
```

### WASM Testing Standards

**Test Harnesses** (4 required):
1. Browser Canary Tests (40 tests): B01-B40 covering analysis, I/O, errors, cross-browser
2. Unit Tests: `#[wasm_bindgen_test]`
3. Property-Based Tests: Fuzzing with proptest
4. Mutation Testing: >90% kill rate

**What exists today** (#1361): the tests of the packages `bashrs-wasm` and `bashrs-showcase`, and browser tests of every
control of the `bashrs showcase` page in Chrome, Firefox and WebKitGTK. They fail above 5 s to load, 100 ms for 1 KB and
10 MB of memory. The numbered tests B01-B40, the streaming tests and mutation testing are not written yet.

### Performance Baselines (MANDATORY)

All operations must meet these targets:

| Operation | Target | Test |
|-----------|--------|------|
| WASM load | <5s | B01 |
| Config analysis (1KB) | <100ms | B02-B05 |
| Stream 10MB | <1s, >10 MB/s | B11-B12 |
| Callback latency | <1ms avg | B13 |
| Memory per analysis | <10MB | B14 |

Tests automatically **FAIL** if performance degrades.

### Cross-Browser Matrix (REQUIRED)

| Browser | Version | Tests | Status |
|---------|---------|-------|--------|
| Chromium | Latest | All 40 | Required |
| Firefox | Latest | All 40 | Required |
| WebKit/Safari | Latest | All 40 | Required |
| Mobile Chrome | Latest | B31-B35 | Required |
| Mobile Safari | Latest | B31-B35 | Required |

### Quality Gates

**Before Commit**:
```bash
# The page in Chrome
make wasm-canary

# The code still builds for the browser
cargo check -p bashrs-wasm --target wasm32-unknown-unknown

# Tests without a browser
cargo test -p bashrs-wasm -p bashrs-showcase
```

**Before Release**:
```bash
# Build the page from the code of the release, and commit it if it changed
make showcase-bundle

# The page in Chrome, Firefox and WebKit. It also prints the times and the memory (`make wasm-bench` is the same run).
# Where WebKitWebDriver is not installed, add WEBKIT_DRIVER=$PWD/bashrs-showcase/e2e/webkit/driver.sh
make wasm-canary-all

# Tests without a browser
cargo test -p bashrs-wasm -p bashrs-showcase
```

### Deployment Targets

**1. WOS (Web Operating System)**
- URL: https://wos.paiml.com
- Integration: bashrs as system linter
- Requirements: <5s load, works offline, <1MB binary

**2. interactive.paiml.com**
- URL: https://interactive.paiml.com
- Integration: Real-time shell tutorials
- Requirements: <100ms feedback, educational errors


### Building WASM

```bash
# The page of `bashrs showcase`, written to rash/assets/showcase
make showcase-bundle

# Look at it
cargo run -p bashrs -- showcase --serve
```

### WASM Testing Commands

```bash
make wasm-canary                    # Chrome only
make wasm-canary-all                # Chrome, Firefox and WebKit
make showcase-e2e SHOWCASE_ONLY=firefox   # one browser: chrome, firefox or webkit
```

### Anomaly Testing (CRITICAL)
Test all failure modes: OOM, storage full, network failure, tab suspension, malformed input. Every anomaly must have a test.

### WASM Phases

**Phase 0** (COMPLETE): Feasibility Study
- ✅ WASM builds successfully
- ✅ Config analysis works (CONFIG-001 to CONFIG-004)
- ✅ Basic browser demo
- ⏳ Streaming benchmarks (pending browser testing)
- ⏳ Go/No-Go decision (pending performance validation)

**Phase 1** (FUTURE): Production Ready
- [ ] All 40 canary tests pass
- [ ] Cross-browser compatibility validated
- [ ] Performance baselines met
- [ ] Integrated with WOS
- [ ] Integrated with interactive.paiml.com
- [ ] Zero defects in production

**Phase 2** (FUTURE): Advanced Features
- [ ] Offline support (Service Worker)
- [ ] Incremental analysis
- [ ] Syntax highlighting integration
- [ ] LSP server in WASM

### Critical WASM Reminders
- ❌ NEVER use Python (use ruchy or bash)
- ✅ Run canary tests before commit
- ✅ Test cross-browser before release
- ✅ Verify performance baselines
- ✅ Handle all anomalies gracefully

---


## Stack Documentation Search

**IMPORTANT: Proactively use the batuta RAG oracle when:**
- Looking up patterns from other stack components (trueno SIMD, aprender ML, realizar inference)
- Finding cross-language equivalents (Shell → Rust transpilation patterns, Python → Rust from depyler)
- Understanding how other transpilers handle AST/IR lowering (decy C→Rust, depyler Python→Rust)
- Researching determinism and idempotency patterns across the stack

```bash
# Index all stack documentation (run once, persists to ~/.cache/batuta/rag/)
batuta oracle --rag-index

# Search across the entire stack
batuta oracle --rag "your question here"

# Bashrs-specific examples
batuta oracle --rag "shell script idempotency patterns"
batuta oracle --rag "AST to IR lowering in transpilers"
batuta oracle --rag "security linting rules implementation"
batuta oracle --rag "POSIX shell compatibility validation"
batuta oracle --rag "transpiler test generation strategies"
```

The RAG index (341+ docs) includes CLAUDE.md, README.md, and source files from all stack components plus Python ground truth corpora for cross-language pattern matching.

Index auto-updates via post-commit hooks and `ora-fresh` on shell login.
To manually check freshness: `ora-fresh`
To force full reindex: `batuta oracle --rag-index --force`
