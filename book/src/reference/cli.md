# CLI Commands

This is the reference for all bashrs CLI commands.

## `bashrs bench` - Scientific Benchmarking

Benchmark shell scripts with scientific rigor, measuring execution time and optionally memory usage.

### Usage

```bash
bashrs bench [OPTIONS] <SCRIPT>...
```

### Arguments

- `<SCRIPT>...` - Shell script(s) to benchmark

### Options

- `-w, --warmup <N>` - Number of warmup iterations (default: 3)
- `-i, --iterations <N>` - Number of measured iterations (default: 10)
- `-o, --output <FILE>` - Output results to JSON file
- `-s, --strict` - Enable quality gates (lint + determinism checks)
- `--verify-determinism` - Verify script produces identical output
- `--show-raw` - Show raw iteration times
- `-q, --quiet` - Suppress progress output
- `-m, --measure-memory` - Measure memory usage (requires `/usr/bin/time`)

### Examples

Basic benchmark:
```bash
bashrs bench script.sh
```

With memory measurement:
```bash
bashrs bench script.sh --measure-memory
```

Custom iterations and warmup:
```bash
bashrs bench script.sh --iterations 20 --warmup 5
```

Compare multiple scripts:
```bash
bashrs bench fast.sh slow.sh --measure-memory
```

JSON output for automation:
```bash
bashrs bench script.sh --output results.json --quiet
```

With quality gates:
```bash
bashrs bench script.sh --strict --verify-determinism
```

### Output

The bench command provides:
- **Statistical metrics**: Mean, median, standard deviation, min, max
- **Memory statistics** (with `-m`): Mean, median, min, max, peak RSS in KB
- **Environment metadata**: CPU, RAM, OS, hostname
- **Console display**: Formatted output with results
- **JSON export**: Machine-readable format for automation

### Memory Measurement

When using `--measure-memory` / `-m`, bashrs measures the maximum resident set size (RSS) during script execution using `/usr/bin/time`. This provides accurate memory profiling:

```text
💾 Memory Usage
  Mean:    3456.00 KB
  Median:  3456.00 KB
  Min:     3456.00 KB
  Max:     3456.00 KB
  Peak:    3456.00 KB
```

**Requirements**:
- `/usr/bin/time` must be available (standard on Linux/Unix systems)
- Memory measurement adds negligible overhead (~1-2%)

### Quality Gates

Use `--strict` to run bashrs linter before benchmarking:
- Ensures scripts follow best practices
- Catches common errors before performance testing
- Fails benchmark if lint errors are found

Use `--verify-determinism` to check output consistency:
- Runs script multiple times
- Compares output across runs
- Fails if non-deterministic behavior detected (e.g., $RANDOM, timestamps)

## `bashrs build` - Transpile Rust to Shell Script

Transpiles Rust source code to deterministic POSIX shell scripts.

### Usage

```bash
bashrs build <INPUT> [OPTIONS]
```

### Arguments

- `<INPUT>` - Input Rust file

### Options

- `-o, --output <FILE>` - Output shell script file (default: `install.sh`)
- `--emit-proof` - Generate formal verification proof file
- `--no-optimize` - Disable code optimizations

### Examples

Basic transpilation:
```bash
bashrs build src/main.rs -o install.sh
```

With verification proof:
```bash
bashrs build src/install.rs -o install.sh --emit-proof
```

Without optimizations (for debugging):
```bash
bashrs build src/deploy.rs --no-optimize -o deploy.sh
```

### Output

The build command produces:
- **Shell script**: POSIX-compliant shell script at specified output path
- **Verification proof** (with `--emit-proof`): `.proof` file with formal verification evidence
- **Determinism**: Same Rust input always produces identical shell output
- **Safety**: No injection vectors in generated scripts

---

## `bashrs check` - Verify Rust Compatibility

Checks if Rust source is compatible with Rash transpiler (no unsupported features).

### Usage

```bash
bashrs check <INPUT>
```

### Arguments

- `<INPUT>` - Input Rust file to check

### Examples

Check compatibility:
```bash
bashrs check src/install.rs
```

Verify multiple files:
```bash
for f in src/*.rs; do bashrs check "$f"; done
```

### Output

- **Success**: "✓ Compatible with Rash transpiler"
- **Error**: List of incompatible features found with line numbers
- **Exit codes**: 0 for compatible, 1 for incompatible

---

## `bashrs init` - Initialize New Rash Project

Scaffolds a new Rash project with Cargo.toml and basic structure.

### Usage

```bash
bashrs init [PATH] [OPTIONS]
```

### Arguments

- `[PATH]` - Project directory (default: current directory `.`)

### Options

- `--name <NAME>` - Project name (defaults to directory name)

### Examples

Initialize in current directory:
```bash
bashrs init
```

Create new project:
```bash
bashrs init my-installer --name my-app
```

Initialize with custom name:
```bash
mkdir bootstrap && cd bootstrap
bashrs init --name deployment-tool
```

### Created Files

- `Cargo.toml` - Configured for Rash with proper dependencies
- `src/` - Source directory
- `src/main.rs` - Example Rust source file
- `.gitignore` - Standard Rust gitignore

---

## `bashrs verify` - Verify Shell Script Against Rust Source

Ensures generated shell script matches original Rust source behavior.

### Usage

```bash
bashrs verify <RUST_SOURCE> <SHELL_SCRIPT>
```

### Arguments

- `<RUST_SOURCE>` - Original Rust source file
- `<SHELL_SCRIPT>` - Generated shell script to verify

### Examples

Verify generated script:
```bash
bashrs build src/install.rs -o install.sh
bashrs verify src/install.rs install.sh
```

Verify with strict mode:
```bash
bashrs verify src/deploy.rs deploy.sh --strict
```

### Output

Verification report showing:
- **Behavioral equivalence**: Whether outputs match
- **Determinism check**: Whether script is deterministic
- **Safety validation**: Security issues detected
- **Discrepancies**: Any differences found with line numbers

---

## `bashrs inspect` - Generate Formal Verification Report

Generates detailed verification inspection report from AST.

### Usage

```bash
bashrs inspect <INPUT> [OPTIONS]
```

### Arguments

- `<INPUT>` - AST file (JSON) or inline AST specification

### Options

- `--format <FORMAT>` - Output format: `markdown`, `json`, `html` (default: `markdown`)
- `-o, --output <FILE>` - Output file (defaults to stdout)
- `--detailed` - Include detailed trace information

### Examples

Inspect AST:
```bash
bashrs build src/install.rs --emit-proof
bashrs inspect ast.json --format html -o report.html
```

Detailed markdown report:
```bash
bashrs inspect ast.json --detailed -o inspection.md
```

JSON output for automation:
```bash
bashrs inspect ast.json --format json -o report.json
```

### Output Sections

- **AST Analysis**: Abstract syntax tree structure
- **Verification Traces**: Detailed execution paths
- **Safety Checks**: Security validation results
- **Determinism Proof**: Mathematical proof of determinism
- **Transformation Log**: All applied transformations

---

## `bashrs compile` - Compile to Standalone Binary

Compiles Rust source to standalone executable or container image.

### Usage

```bash
bashrs compile <RUST_SOURCE> [OPTIONS]
```

### Arguments

- `<RUST_SOURCE>` - Input Rust source file

### Options

- `-o, --output <FILE>` - Output binary path (required)
- `--runtime <RUNTIME>` - Runtime: `dash`, `busybox`, `minimal` (default: `dash`)
- `--self-extracting` - Create self-extracting script instead of binary
- `--container` - Build distroless container
- `--container-format <FORMAT>` - Container format: `oci`, `docker` (default: `oci`)

### Examples

Compile to binary with dash runtime:
```bash
bashrs compile src/install.rs -o my-installer --runtime dash
```

Self-extracting script:
```bash
bashrs compile src/bootstrap.rs -o bootstrap.sh --self-extracting
```

OCI container image:
```bash
bashrs compile src/deploy.rs -o deploy-image --container --container-format oci
```

Minimal binary (smallest size):
```bash
bashrs compile src/tool.rs -o tool --runtime minimal
```

### Runtime Options

| Runtime | Size | Features | Use Case |
|---------|------|----------|----------|
| `dash` | ~180KB | Full POSIX | Production deployments |
| `busybox` | ~900KB | Extended utilities | Full-featured installers |
| `minimal` | ~50KB | Core only | Minimal footprint |

### Container Features

- **Distroless base**: Minimal attack surface
- **OCI/Docker compatible**: Works with all container runtimes
- **Single-file deployment**: No dependencies
- **Deterministic builds**: Same source = same binary

---

## `bashrs lint` - Lint Shell Scripts for Safety Issues

Analyzes shell scripts or Rust source for safety, determinism, and idempotency issues.

### Usage

```bash
bashrs lint <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Shell script or Rust source to lint

### Options

- `--format <FORMAT>` - Output format: `human`, `json`, `sarif` (default: `human`)
- `--fix` - Enable auto-fix suggestions (SAFE fixes only)
- `--fix-assumptions` - Apply fixes with assumptions (requires `--fix`)
- `-o, --output <FILE>` - Output file for fixed content
- `--no-ignore` - Disable `.bashrsignore` file processing
- `--ignore-file <FILE>` - Path to custom ignore file (default: `.bashrsignore`)
- `-q, --quiet` - Suppress info-level messages, show only warnings and errors
- `--level <LEVEL>` - Minimum severity level: `info`, `warning`, `error` (default: `info`)
- `--ignore <RULES>` - Ignore specific rule codes (comma-separated: `SEC010,DET002`)
- `-e <CODE>` - Exclude specific rule (shellcheck-compatible, can be repeated)

### Examples

Basic linting:
```bash
bashrs lint deploy.sh
```

JSON output for CI/CD:
```bash
bashrs lint script.sh --format json
```

Auto-fix safe issues:
```bash
bashrs lint deploy.sh --fix -o deploy-fixed.sh
```

Fix with assumptions (more aggressive):
```bash
bashrs lint src/install.rs --fix --fix-assumptions -o src/install-fixed.rs
```

SARIF output for GitHub Code Scanning:
```bash
bashrs lint script.sh --format sarif > results.sarif
```

Lint even if file is in .bashrsignore:
```bash
bashrs lint vendor/script.sh --no-ignore
```

Use custom ignore file:
```bash
bashrs lint script.sh --ignore-file .lint-ignore
```

Ignore specific rules:
```bash
# Ignore SEC010 (path traversal) and DET002 (timestamps)
bashrs lint script.sh --ignore SEC010,DET002

# Shellcheck-compatible syntax (can repeat -e)
bashrs lint script.sh -e SEC010 -e DET002
```

Show only warnings and errors:
```bash
bashrs lint script.sh --quiet
bashrs lint script.sh --level warning
```

### .bashrsignore Support

bashrs respects `.bashrsignore` files for excluding files from linting. See [.bashrsignore File](./ignore-file.md) for full documentation.

Example `.bashrsignore`:
```text
# Vendor scripts - don't lint
vendor/**/*.sh

# Metrics script - intentional timestamps
scripts/record-metric.sh
```

### Detected Issues

**Security (SEC001-SEC008)**:
- Command injection via eval
- Insecure SSL/TLS
- Printf injection
- Unsafe symlinks
- And 4 more security rules

**Determinism (DET001-DET006)**:
- $RANDOM usage
- Timestamps (date, $(date))
- Process IDs ($$, $PPID)
- Hostnames
- UUIDs/GUIDs
- Network queries

**Idempotency (IDEM001-IDEM006)**:
- mkdir without -p
- rm without -f
- ln -s without cleanup
- Appending to files (>>)
- Creating files with >
- Database inserts without guards

### Fix Safety Levels

- **SAFE**: No assumptions needed (e.g., add -p to mkdir)
- **SAFE-WITH-ASSUMPTIONS**: Requires context (e.g., variable always set)
- **MANUAL**: Requires human review

---

## `bashrs purify` - Purify Bash Scripts

Transforms bash scripts into deterministic, idempotent, POSIX-compliant shell scripts.

### Usage

```bash
bashrs purify <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input bash script file

### Options

- `-o, --output <FILE>` - Output file (defaults to stdout)
- `--report` - List each changed line, before and after, with sizes and timings
- `--diff` - Show a unified diff instead of the script
- `--verify` - Run `shellcheck` on the purified script
- `--recursive` - Purify every `.sh` file in a directory
- `--with-tests` - Generate a test suite for the purified script (needs `-o`)
- `--property-tests` - Generate property-based tests (100+ cases)
- `--type-check`, `--emit-guards`, `--type-strict` - Check `# @type` comments

### Examples

```bash
bashrs purify deploy.sh -o deploy-purified.sh
bashrs purify messy.sh -o clean.sh --report
bashrs purify script.sh -o clean.sh --with-tests --property-tests
```

### Warnings and Errors

Edits that can change what the script does are reported on standard error with the line in the original script:

```text
deploy.sh:12: warning: `$RELEASE` is now quoted, so it is always one word
```

A bash feature that POSIX `sh` does not have is an error. Nothing is written, and the exit code is 1:

```text
Unsupported feature: No POSIX sh equivalent: line 1: the array `servers`
```

See [What is Purification?](../concepts/purification.md) for what is changed, translated, refused and left alone.

---

## `bashrs make parse` - Parse Makefile to AST

Parses Makefile into abstract syntax tree.

### Usage

```bash
bashrs make parse <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input Makefile

### Options

- `--format <FORMAT>` - Output format: `text`, `json`, `debug` (default: `text`)

### Examples

Parse Makefile to text:
```bash
bashrs make parse Makefile
```

JSON AST for tooling:
```bash
bashrs make parse Makefile --format json > makefile-ast.json
```

Debug output:
```bash
bashrs make parse Makefile --format debug
```

### Output

**Text format**: Human-readable AST
**JSON format**: Machine-readable structured data
**Debug format**: Full internal representation

---

## `bashrs make purify` - Purify Makefile

Transforms Makefile into deterministic, idempotent form.

### Usage

```bash
bashrs make purify <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input Makefile

### Options

- `-o, --output <FILE>` - Output file (defaults to stdout or in-place with `--fix`)
- `--fix` - Apply fixes in-place (creates `.bak` backup)
- `--report` - Show detailed transformation report
- `--format <FORMAT>` - Report format: `human`, `json`, `markdown` (default: `human`)
- `--with-tests` - Generate test suite
- `--property-tests` - Generate property-based tests (100+ cases)

### Examples

Purify Makefile:
```bash
bashrs make purify Makefile -o Makefile.purified
```

Fix in-place with backup:
```bash
bashrs make purify Makefile --fix
```

With detailed report:
```bash
bashrs make purify Makefile --fix --report --with-tests
```

### Transformations

- Non-deterministic timestamps → fixed versions
- Non-idempotent operations → idempotent alternatives
- Unsafe recipes → safe equivalents
- `.PHONY` declarations validated

---

## `bashrs make lint` - Lint Makefile

Analyzes Makefile for safety and quality issues.

### Usage

```bash
bashrs make lint <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input Makefile

### Options

- `--format <FORMAT>` - Output format: `human`, `json`, `sarif` (default: `human`)
- `--fix` - Apply automatic fixes
- `-o, --output <FILE>` - Output file (defaults to in-place with `--fix`)
- `--rules <RULES>` - Filter by specific rules (comma-separated: `MAKE001,MAKE003`)

### Examples

Lint Makefile:
```bash
bashrs make lint Makefile
```

JSON output:
```bash
bashrs make lint Makefile --format json
```

Auto-fix issues:
```bash
bashrs make lint Makefile --fix
```

Filter specific rules:
```bash
bashrs make lint Makefile --rules MAKE001,MAKE002
```

### Detected Issues

- **MAKE001**: Missing `.PHONY` declarations
- **MAKE002**: Non-deterministic recipes
- **MAKE003**: Non-idempotent operations
- **MAKE004**: Unsafe shell commands
- **MAKE005**: Missing dependencies

---

## `bashrs config analyze` - Analyze Shell Configuration File

Analyzes shell configuration files (.bashrc, .zshrc, .profile, etc.) for issues.

### Usage

```bash
bashrs config analyze <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input config file

### Options

- `--format <FORMAT>` - Output format: `human`, `json` (default: `human`)

### Examples

Analyze .bashrc:
```bash
bashrs config analyze ~/.bashrc
```

JSON output:
```bash
bashrs config analyze ~/.zshrc --format json
```

Check .profile:
```bash
bashrs config analyze ~/.profile
```

### Analysis Results

**PATH Issues**:
- Duplicate entries
- Non-existent directories
- Problematic order

**Environment Issues**:
- Non-deterministic variables
- Conflicting definitions
- Missing quotes

**Security Issues**:
- Command injection risks
- Insecure SSL usage
- Unsafe eval

**Idempotency Issues**:
- Non-idempotent sourcing
- Append-only operations
- Missing guards

---

## `bashrs config lint` - Lint Shell Configuration File

Lints shell configuration files for safety issues.

### Usage

```bash
bashrs config lint <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input config file

### Options

- `--format <FORMAT>` - Output format: `human`, `json` (default: `human`)

### Examples

Lint .bashrc:
```bash
bashrs config lint ~/.bashrc
```

JSON output for automation:
```bash
bashrs config lint ~/.zshrc --format json
```

### Detected Issues

- CONFIG-001: Duplicate PATH entry
- CONFIG-002: Non-existent PATH entry
- CONFIG-003: Non-deterministic environment variable
- CONFIG-004: Conflicting environment variable
- Plus all SEC, DET, IDEM rules

---

## `bashrs config purify` - Purify Shell Configuration File

Purifies and fixes shell configuration files automatically.

### Usage

```bash
bashrs config purify <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input config file

### Options

- `-o, --output <FILE>` - Output file (defaults to stdout, or in-place with `--fix`)
- `--fix` - Apply fixes in-place (creates timestamped backup)
- `--no-backup` - Don't create backup (dangerous!)
- `--dry-run` - Show what would be changed without applying

### Examples

Dry run (preview changes):
```bash
bashrs config purify ~/.bashrc --dry-run
```

Purify to new file:
```bash
bashrs config purify ~/.bashrc -o ~/.bashrc-purified
```

Fix in-place with backup:
```bash
bashrs config purify ~/.bashrc --fix
```

Fix without backup (dangerous):
```bash
bashrs config purify ~/.bashrc --fix --no-backup
```

### Safety Features

- **Timestamped backups**: `~/.bashrc.backup.20251104_143022`
- **Dry-run mode**: Preview changes without applying
- **Idempotent**: Safe to run multiple times
- **Validation**: All changes verified before applying

---

## `bashrs repl` - Interactive REPL

Starts interactive REPL for bash script analysis and debugging.

### Usage

```bash
bashrs repl [OPTIONS]
```

### Options

- `--debug` - Enable debug mode
- `--sandboxed` - Enable sandboxed execution
- `--max-memory <MB>` - Maximum memory usage in MB (default: 100)
- `--timeout <SECS>` - Timeout in seconds (default: 30)
- `--max-depth <DEPTH>` - Maximum recursion depth (default: 100)

### Examples

Start REPL:
```bash
bashrs repl
```

Debug mode:
```bash
bashrs repl --debug
```

Sandboxed with limits:
```bash
bashrs repl --sandboxed --max-memory 50 --timeout 10
```

### REPL Features

**Interactive Commands**:
- Parse bash expressions and view AST
- Purify scripts and see transformations
- Lint for issues with real-time feedback
- Explain bash constructs
- Debug execution flow
- View variable state
- Command completion
- Syntax highlighting

**Example Session**:
```text
bashrs REPL v6.44.0
>>> x=5
>>> echo $x
5
>>> echo ${x:-default}
5
>>> for i in 1 2 3; do echo $i; done
1
2
3
>>> :help
Available commands:
  :parse <script>   - Parse and show AST
  :purify <script>  - Purify and show result
  :lint <script>    - Lint and show issues
  :quit             - Exit REPL
```

---

## `bashrs test` - Run Bash Script Tests

Runs test suite for bash scripts.

### Usage

```bash
bashrs test <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input bash script file

### Options

- `--format <FORMAT>` - Output format: `human`, `json`, `junit` (default: `human`)
- `--detailed` - Show detailed test results
- `--pattern <PATTERN>` - Run only tests matching pattern

### Examples

Run all tests:
```bash
bashrs test script.sh
```

Filter tests:
```bash
bashrs test script.sh --pattern "test_deploy*"
```

JUnit output for CI:
```bash
bashrs test script.sh --format junit > results.xml
```

---

## `bashrs score` - Score Bash Script Quality

Scores bash script quality across multiple dimensions.

### Usage

```bash
bashrs score <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input bash script file

### Options

- `--format <FORMAT>` - Output format: `human`, `json`, `markdown` (default: `human`)
- `--detailed` - Show detailed dimension scores

### Examples

Score script:
```bash
bashrs score deploy.sh
```

Detailed breakdown:
```bash
bashrs score script.sh --detailed
```

Markdown report:
```bash
bashrs score script.sh --format markdown > QUALITY.md
```

### Scoring Dimensions

- **Safety**: Security issues (0-100)
- **Determinism**: Non-deterministic patterns (0-100)
- **Idempotency**: Re-run safety (0-100)
- **POSIX Compliance**: Portability (0-100)
- **Code Quality**: Complexity, style (0-100)
- **Overall**: Weighted average

---

## `bashrs audit` - Comprehensive Quality Audit

Runs comprehensive quality audit with all checks.

### Usage

```bash
bashrs audit <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input bash script file

### Options

- `--format <FORMAT>` - Output format: `human`, `json`, `sarif` (default: `human`)
- `--strict` - Fail on warnings
- `--detailed` - Show detailed check results
- `--min-grade <GRADE>` - Minimum required grade (A+, A, B+, B, C+, C, D, F)

### Examples

Full audit:
```bash
bashrs audit script.sh --detailed
```

Strict mode with minimum grade:
```bash
bashrs audit deploy.sh --strict --min-grade A
```

SARIF for GitHub:
```bash
bashrs audit script.sh --format sarif > audit.sarif
```

### Audit Checks

- Linting (all rules)
- Security scanning
- Determinism verification
- Idempotency validation
- POSIX compliance
- Code complexity
- Best practices
- Documentation quality

---

## `bashrs coverage` - Generate Coverage Report

Generates code coverage report for bash scripts.

### Usage

```bash
bashrs coverage <FILE> [OPTIONS]
```

### Arguments

- `<FILE>` - Input bash script file

### Options

- `--format <FORMAT>` - Output format: `terminal`, `json`, `html`, `lcov` (default: `terminal`)
- `--min <PERCENT>` - Minimum coverage percentage required
- `--detailed` - Show detailed coverage breakdown
- `-o, --output <FILE>` - Output file for HTML/LCOV format

### Examples

Terminal coverage:
```bash
bashrs coverage script.sh
```

HTML report:
```bash
bashrs coverage script.sh --format html -o coverage.html
```

With minimum threshold:
```bash
bashrs coverage script.sh --min 80 --detailed
```

LCOV for CI integration:
```bash
bashrs coverage script.sh --format lcov -o coverage.lcov
```

---

## `bashrs explain-error` - ML Error Classification

Classifies shell errors using machine learning and suggests fixes. Uses a Random Forest classifier trained on 24 error categories.

### Usage

```bash
bashrs explain-error <ERROR> [OPTIONS]
```

### Arguments

- `<ERROR>` - Error message to classify

### Options

- `-c, --command <CMD>` - Command that produced the error (improves accuracy)
- `--shell <SHELL>` - Shell type: `bash`, `sh`, `zsh` (default: `bash`)
- `--format <FORMAT>` - Output format: `human`, `json` (default: `human`)
- `--detailed` - Show confidence scores and related patterns

### Examples

Basic error classification:
```bash
bashrs explain-error "bash: git: command not found"
```

Output:
```text
Category: Command: Not Found
Confidence: 85.0%

Suggested Fix:
  Check PATH or install the missing command
```

With command context:
```bash
bashrs explain-error "Permission denied" -c "cat /etc/shadow"
```

JSON output for automation:
```bash
bashrs explain-error "unbound variable: FOO" --format json
```

Output:
```json
{
  "category": "Variable: Unbound",
  "confidence": 0.85,
  "suggested_fix": "Initialize variable or use ${VAR:-default}",
  "related_patterns": [
    "Use ${VAR:-default} for default values",
    "Check for typos in variable name"
  ],
  "exit_code": 1,
  "command": null
}
```

Detailed analysis:
```bash
bashrs explain-error "syntax error near unexpected token" --detailed
```

### Error Categories

The ML oracle classifies errors into 24 categories:

**Syntax Errors (0-3)**:
- `SyntaxQuoteMismatch` - Unmatched quotes (' or ")
- `SyntaxBracketMismatch` - Unmatched brackets ([], {}, ())
- `SyntaxUnexpectedToken` - Unexpected token in input
- `SyntaxMissingOperand` - Missing operand in expression

**Command Errors (10-13)**:
- `CommandNotFound` - Command not found (exit 127)
- `CommandPermissionDenied` - Permission denied (exit 126)
- `CommandInvalidOption` - Invalid option specified
- `CommandMissingArgument` - Required argument missing

**File Errors (20-24)**:
- `FileNotFound` - No such file or directory
- `FilePermissionDenied` - Permission denied for file
- `FileIsDirectory` - Expected file, got directory
- `FileNotDirectory` - Expected directory, got file
- `FileTooManyOpen` - Too many open files

**Variable Errors (30-32)**:
- `VariableUnbound` - Unbound variable
- `VariableReadonly` - Readonly variable modification
- `VariableBadSubstitution` - Bad parameter substitution

**Process Errors (40-42)**:
- `ProcessSignaled` - Process killed by signal
- `ProcessExitNonZero` - Non-zero exit code
- `ProcessTimeout` - Process timeout

**Pipe/Redirect Errors (50-52)**:
- `PipeBroken` - Broken pipe (SIGPIPE)
- `RedirectFailed` - Redirect operation failed
- `HereDocUnterminated` - Unterminated here-doc

### How It Works

1. **Feature Extraction**: Extracts features from error message (keywords, exit code, patterns)
2. **ML Classification**: Random Forest classifier predicts category with confidence score
3. **Fix Suggestion**: Returns actionable fix based on error category
4. **Caching**: Model is trained once and cached for fast subsequent queries

### Performance

- Model training: ~2 seconds (first run only)
- Classification: <10ms per error
- Model size: ~1MB (with zstd compression)

---

## `bashrs format` - Format Bash Scripts

Formats bash scripts according to style guidelines.

### Usage

```bash
bashrs format <FILE>... [OPTIONS]
```

### Arguments

- `<FILE>...` - Input bash script file(s) (one or more)

### Options

- `--check` - Check if files are formatted without applying changes
- `--dry-run` - Show diff without applying changes
- `-o, --output <FILE>` - Output file (for single input file)

### Examples

Format single file:
```bash
bashrs format script.sh -o script-formatted.sh
```

Format in-place:
```bash
bashrs format script.sh deploy.sh install.sh
```

Check formatting:
```bash
bashrs format script.sh --check
```

Preview changes:
```bash
bashrs format script.sh --dry-run
```

Format all scripts:
```bash
bashrs format *.sh
```

### Formatting Rules

`format` changes the layout of a script and nothing else:

- Each line is indented by its nesting (2 spaces); a comment is indented like the code below it
- `then` and `do` go on the line of the `if`, `while` or `for`
- Function headers are written `name() {`, except in ksh scripts and in scripts that hold the word `alias`
- Blanks at line ends are removed, and at most 2 blank lines are kept in a row
- The file ends with one newline

Strings, here-documents, quoting, redirects and comments stay as written. The result is parsed
again before it is written. If it is not the same script, or if the script cannot be parsed,
`format` stops with an error and leaves the file as it is.

Extended patterns such as `@(a|b)` stay as written too, if each stands on one line. Inside `[[ ]]`,
`format` stops with an error at a pattern with an unquoted `;` or a `#` after a blank.

Put `# bashrs-fmt-ignore` on the line above a command to keep the layout of that command. It has no
effect between the parts of a pipeline.

Settings are read from `.bashrs-fmt.toml`. `quote_variables` and `use_double_brackets` no longer
have an effect, because they change what a script does. Use `bashrs purify` to quote variables.

---

## Global Options

All commands accept these global options:

### Verification Level
```bash
--verify <LEVEL>
```
- `none` - No verification
- `basic` - Basic checks
- `strict` - Strict validation (default)
- `paranoid` - Maximum validation

### Target Shell Dialect
```bash
--target <DIALECT>
```
- `posix` - POSIX sh (default)
- `bash` - GNU Bash
- `dash` - Debian Almquist Shell
- `ash` - Almquist Shell

### Validation Level
```bash
--validation <LEVEL>
```
- `none` - No validation
- `minimal` - Minimal checks (default)
- `strict` - Strict validation
- `paranoid` - Maximum validation

### Other Global Options
- `--strict` - Fail on warnings
- `-v, --verbose` - Enable verbose debug output

### Examples

Paranoid verification:
```bash
bashrs build src/install.rs --verify paranoid --target posix
```

Minimal validation:
```bash
bashrs lint script.sh --validation minimal
```

---

## Common Workflows

### Workflow 1: Transpile Rust to Shell
```bash
# Check compatibility
bashrs check src/install.rs

# Build shell script
bashrs build src/install.rs -o install.sh --emit-proof

# Verify correctness
bashrs verify src/install.rs install.sh
```

### Workflow 2: Purify Existing Bash Script
```bash
# Lint first
bashrs lint deploy.sh

# Purify with report
bashrs purify deploy.sh -o deploy-purified.sh --report --with-tests

# Verify it works
bash deploy-purified.sh
```

### Workflow 3: Complete Quality Audit
```bash
# Full audit
bashrs audit script.sh --detailed --strict

# Score quality
bashrs score script.sh --detailed

# Coverage report
bashrs coverage script.sh --format html -o coverage.html

# Format code
bashrs format script.sh
```

### Workflow 4: Config File Management
```bash
# Analyze issues
bashrs config analyze ~/.bashrc

# Lint for problems
bashrs config lint ~/.bashrc

# Dry run purification
bashrs config purify ~/.bashrc --dry-run

# Apply fixes with backup
bashrs config purify ~/.bashrc --fix
```

### Workflow 5: Interactive Development
```bash
# Start REPL
bashrs repl --debug

# Inside REPL:
# > x=5
# > echo $x
# > :lint echo $x
# > :purify echo $x
# > :quit
```

### Workflow 6: CI/CD Integration
```bash
# Lint in CI
bashrs lint script.sh --format json > lint-results.json

# Quality gates
bashrs audit script.sh --strict --min-grade B --format sarif > audit.sarif

# Coverage requirements
bashrs coverage script.sh --min 80 --format lcov -o coverage.lcov

# Benchmark performance
bashrs bench script.sh --verify-determinism -o bench.json
```

---

## Exit Codes

All commands follow standard exit code conventions:

- `0` - Success
- `1` - Error (linting issues, compilation failure, etc.)
- `2` - Invalid usage (missing arguments, invalid options)

---

## Environment Variables

### `RASH_DEBUG`
Enable debug logging:
```bash
RASH_DEBUG=1 bashrs build src/main.rs
```

### `RASH_NO_COLOR`
Disable colored output:
```bash
RASH_NO_COLOR=1 bashrs lint script.sh
```

### `RASH_STRICT`
Enable strict mode globally:
```bash
RASH_STRICT=1 bashrs audit script.sh
```

---

## `cargo xtask` - Build System Integration

bashrs provides `cargo xtask` integration for build automation, inspired by the [xtask pattern](https://github.com/matklad/cargo-xtask).

The `xtask` subdirectory contains a custom build tool that integrates bashrs transpilation into your Cargo workflow.

### Available Tasks

#### `cargo xtask transpile` - Transpile Rust to Shell

Transpiles Rust code to shell scripts using bashrs Transpiler builder API.

**Usage:**
```bash
cargo xtask transpile [OPTIONS]
```

**Options:**
- `--input <FILE>` - Input Rust file (default: `src/main.rs`)
- `--output <FILE>` - Output shell script (default: `install.sh`)
- `--verify` - Run verification after transpilation
- `--test` - Run tests on generated script

**Examples:**

Basic transpilation:
```bash
cargo xtask transpile
```

Custom input/output:
```bash
cargo xtask transpile --input src/bootstrap.rs --output bootstrap.sh
```

With verification:
```bash
cargo xtask transpile --input src/install.rs --output install.sh --verify
```

With testing:
```bash
cargo xtask transpile --test
```

#### `cargo xtask build` - Build Everything

Runs full build pipeline: Rust compilation + transpilation + verification.

**Usage:**
```bash
cargo xtask build [OPTIONS]
```

**Options:**
- `--release` - Build in release mode
- `--all` - Build all targets
- `--verify` - Run verification after build
- `--test` - Run all tests after build

**Examples:**

Development build:
```bash
cargo xtask build
```

Release build with verification:
```bash
cargo xtask build --release --verify
```

Build and test everything:
```bash
cargo xtask build --all --test
```

#### `cargo xtask ci` - CI/CD Pipeline

Runs complete CI/CD pipeline matching GitHub Actions workflow.

**Usage:**
```bash
cargo xtask ci
```

**What it runs:**
1. `cargo fmt --check` - Verify formatting
2. `cargo clippy -- -D warnings` - Lint with clippy
3. `cargo test --all-features` - Run all tests
4. `cargo xtask transpile --verify --test` - Transpile and verify
5. Quality gates (if PMAT installed)

**Example:**
```bash
# Run full CI pipeline locally
cargo xtask ci

# Expected output:
# ✅ Format check passed
# ✅ Clippy passed
# ✅ Tests passed (6,618 tests)
# ✅ Transpilation verified
# ✅ Quality gates passed
```

### Transpiler Builder API

The xtask integration uses the bashrs Transpiler builder API:

```rust,ignore
use bashrs::transpiler::Transpiler;

// Build transpiler with options
let transpiler = Transpiler::builder()
    .input("src/install.rs")
    .output("install.sh")
    .verify(true)
    .build()?;

// Run transpilation
transpiler.transpile()?;
```

**Builder Methods:**
- `.input(path)` - Set input Rust file
- `.output(path)` - Set output shell script
- `.verify(bool)` - Enable/disable verification
- `.optimize(bool)` - Enable/disable optimizations
- `.emit_proof(bool)` - Generate verification proof
- `.build()` - Build configured transpiler

### Integration in build.rs

You can integrate transpilation into your build.rs:

```rust,ignore
// build.rs
use bashrs::build_rs::{transpile_to_shell, TranspileConfig};

fn main() {
    let config = TranspileConfig {
        input: "src/main.rs",
        output: "dist/install.sh",
        verify: true,
        ..Default::default()
    };

    transpile_to_shell(config).expect("Transpilation failed");

    // Rerun if source changes
    println!("cargo:rerun-if-changed=src/main.rs");
}
```

### Workspace Setup

The xtask directory structure:

```text
xtask/
├── Cargo.toml          # xtask binary configuration
├── src/
│   └── main.rs         # Task definitions
└── README.md           # xtask documentation
```

**xtask/Cargo.toml:**
```toml
[package]
name = "xtask"
version = "0.1.0"
edition = "2021"

[dependencies]
bashrs = { path = "../rash", features = ["transpiler"] }
anyhow = "1.0"
```

### Why xtask?

**Advantages over build.rs:**
- More flexible (not limited to build process)
- Easier to debug (regular Rust binary)
- Can run independently (`cargo xtask <task>`)
- Better integration with CI/CD
- Cleaner separation of concerns

**When to use xtask vs build.rs:**
- **xtask**: Complex build workflows, CI integration, multi-step processes
- **build.rs**: Simple code generation, compile-time dependencies

### Examples

**Example 1: Custom Workflow**
```bash
# Transpile, verify, and test in one command
cargo xtask transpile --input src/bootstrap.rs --output bootstrap.sh --verify --test
```

**Example 2: CI Integration**
```yaml
# .github/workflows/ci.yml
- name: Run CI pipeline
  run: cargo xtask ci
```

**Example 3: Release Build**
```bash
# Build optimized release
cargo xtask build --release --verify

# Result: Rust binary + verified shell script
ls target/release/bashrs install.sh
```

### Troubleshooting

**xtask not found:**
```bash
error: no such subcommand: `xtask`
```

**Solution:** Ensure xtask directory exists with valid Cargo.toml

**Transpilation failed:**
```bash
error: Transpilation failed: <reason>
```

**Solution:** Check input file compatibility with `bashrs check <file>`

**Verification failed:**
```bash
error: Verification failed: outputs differ
```

**Solution:** Review generated script, check for non-deterministic constructs

---

## `bashrs classify` - Shell Safety Classification

Classify a shell script by safety risk using the rule-based classifier (SSC v11 Stage 0).

### Usage

```bash
bashrs classify [OPTIONS] <FILE>
```

### Options

- `--json` - Output JSON with per-class scores
- `--multi-label` - Detect ALL applicable issues (not just highest priority)
- `--format <FORMAT>` - Force format detection (`bash`, `makefile`, `dockerfile`)

### Examples

```bash
bashrs classify script.sh
# Output: safe (confidence: 95.0%)

bashrs classify --json script.sh
# Output: {"label": "safe", "confidence": 0.95, ...}

bashrs classify --format makefile Makefile
```

---

## `bashrs explain` - Safety Explanation

Generate natural-language safety explanations for shell scripts.

### Usage

```bash
bashrs explain [OPTIONS] <FILE>
```

### Options

- `--json` - JSON output for programmatic consumption
- `--format <FORMAT>` - Force format detection

### Examples

```bash
bashrs explain script.sh
# Output: risk level, categorized findings, what/why/fix per issue

bashrs explain --json script.sh
# Output: {"risk_level": "HIGH", "findings": [...]}
```

---

## `bashrs fix` - Auto-Fix Safety Issues

Apply automatic fixes to shell scripts.

### Usage

```bash
bashrs fix [OPTIONS] <FILE>
```

### Options

- `--dry-run` - Preview changes without modifying
- `--assumptions` - Include SAFE-WITH-ASSUMPTIONS fixes (e.g., `mkdir -p`)
- `--output <FILE>` - Write fixed output to a different file

### What a fix may not change

A fix must leave the script the same program. `bashrs fix` skips any fix, from any rule, whose result would:

- merge two words of a top-level command into one,
- add or remove a command, or
- add an unquoted expansion to the line.

A fix may still add a word: the idempotency fixes turn `mkdir d` into `mkdir -p d`. Rewriting `'…$x…'` as `"…$x…"` (SC2081) changes what runs, so that fix is SAFE-WITH-ASSUMPTIONS and is applied only with `--assumptions` (#335).

### Examples

```bash
bashrs fix --dry-run script.sh
bashrs fix --assumptions script.sh
bashrs fix --output fixed.sh script.sh
```

---

## `bashrs safety-check` - Combined Lint + Classify

Run lint findings and classification in a single pass.

### Usage

```bash
bashrs safety-check [OPTIONS] <FILE>
```

### Options

- `--json` - JSON output for CI/CD integration
- `--format <FORMAT>` - Force format detection

### Examples

```bash
bashrs safety-check script.sh
# Output: label, confidence, and all findings

bashrs safety-check --json script.sh
```

---

## `bashrs corpus` - Corpus Management

Subcommands for managing the SSC training corpus.

### Subcommands

| Command | Description |
|---------|-------------|
| `model-card` | Generate HuggingFace model card |
| `training-config` | Export entrenar training configuration |
| `export-splits` | Show/write train/val/test splits |
| `export-triage` | Lint-triage label data: one JSONL row per labelled lint diagnostic (needs the `oracle` feature; GH-1224) |
| `validate-contracts` | Run all SSC pre-training contracts |
| `baselines` | Run baseline classifiers (majority, keyword, linter) |
| `publish-dataset` | Generate HuggingFace-ready dataset directory |
| `ssc-report` | Comprehensive SSC readiness report |
| `generate-conversations` | Generate synthetic training conversations |
| `batch-eval` | Run batch model inference on test split (requires `ml` feature) |
| `eval-benchmark` | Evaluate model predictions against benchmark |

### Examples

```bash
# Model card
bashrs corpus model-card
bashrs corpus model-card --output README.md

# Training config
bashrs corpus training-config
bashrs corpus training-config --json

# Dataset splits
bashrs corpus export-splits
bashrs corpus export-splits --output ./data/splits/

# Publish complete dataset
bashrs corpus publish-dataset --output ./ssc-dataset/

# SSC readiness report
bashrs corpus ssc-report
bashrs corpus ssc-report --gate    # CI mode: exit 1 on failure
bashrs corpus ssc-report --json

# Conversations
bashrs corpus generate-conversations --output conversations.jsonl

# Batch model inference (requires --features ml)
bashrs corpus batch-eval \
  --model /path/to/model \
  --test-data test.jsonl \
  --output predictions.jsonl

# Evaluate predictions
bashrs corpus eval-benchmark --predictions predictions.jsonl
bashrs corpus eval-benchmark --predictions predictions.jsonl --json
```

---

## See Also

- [Getting Started Guide](../getting-started/installation.md)
- [Purification Concepts](../concepts/purification.md)
- [Security Linting](../linting/security.md)
- [Shell Safety Classifier](../advanced/shell-safety-classifier.md)
- [Configuration Management](../config/overview.md)
- [REPL Usage](../getting-started/repl.md)
- [PMAT Integration](../advanced/pmat-integration.md)

