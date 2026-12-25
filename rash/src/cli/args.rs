use crate::models::{ShellDialect, VerificationLevel};
use crate::validation::ValidationLevel;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

// Re-export types from split modules so `crate::cli::args::Foo` continues to work
pub use super::args_corpus::*;
pub use super::args_tools::*;

/// The command tree with `paiml.com` as the last line of every command's `--help` (#718).
/// Subcommands do not inherit `after_help`, so the tag is applied to each one recursively.
pub fn command_with_paiml_help() -> clap::Command {
    fn tag(cmd: clap::Command) -> clap::Command {
        cmd.after_help("paiml.com").mut_subcommands(tag)
    }
    tag(<Cli as clap::CommandFactory>::command())
}

#[derive(Parser)]
#[command(name = "bashrs")]
#[command(about = "Rust-to-Shell transpiler for deterministic bootstrap scripts")]
#[command(version = concat!(env!("CARGO_PKG_VERSION"), " (commit: ", env!("BASHRS_GIT_COMMIT"), ")\npaiml.com"))]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
    /// Has no effect yet, except that `build --emit-proof` writes it down
    #[arg(long, default_value = "strict")]
    pub verify: VerificationLevel,
    /// Has no effect yet: every script is POSIX sh
    #[arg(long, default_value = "posix")]
    pub target: ShellDialect,
    /// ShellCheck-compatible validation level
    #[arg(long, default_value = "minimal")]
    pub validation: ValidationLevel,
    /// Has no effect yet
    #[arg(long)]
    pub strict: bool,
    /// Enable verbose output
    #[arg(short, long)]
    pub verbose: bool,
}
/// Subcommands of `bashrs gate`.
#[derive(Subcommand)]
pub enum GateAction {
    /// Generate a gate script from a typed gate contract
    Build {
        /// Gate contract file (the file stem must equal the contract id)
        #[arg(value_name = "CONTRACT")]
        contract: PathBuf,

        /// Output script path
        #[arg(short, long, value_name = "SCRIPT")]
        output: PathBuf,
    },
}

/// Subcommands of `bashrs action` (#1069).
#[derive(Subcommand)]
pub enum ActionAction {
    /// Generate a work-step script from a typed action contract
    Build {
        /// Action contract file (action-contract/v1)
        #[arg(value_name = "CONTRACT")]
        contract: PathBuf,

        /// Output script path
        #[arg(short, long, value_name = "SCRIPT")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum Commands {
    /// Transpile Rust source to shell script
    Build {
        /// Input Rust file
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output shell script file
        #[arg(short, long, default_value = "install.sh")]
        output: PathBuf,
        /// Write which source and settings gave the script, next to it as .proof. It proves nothing
        #[arg(long)]
        emit_proof: bool,
        /// Disable optimizations
        #[arg(long)]
        no_optimize: bool,
    },
    /// Check Rust source for Rash compatibility
    Check {
        /// Input Rust file
        #[arg(value_name = "FILE")]
        input: PathBuf,
    },
    /// Write a new project: Cargo.toml and an example installer
    Init {
        /// Project directory (required — prevents accidental CWD mutation)
        path: PathBuf,
        /// Project name
        #[arg(long)]
        name: Option<String>,
    },
    /// Verify shell script matches Rust source
    Verify {
        /// Rust source file
        rust_source: PathBuf,
        /// Shell script file
        shell_script: PathBuf,
    },
    /// Compare a small tree of commands with its shell code in a model of the shell
    Inspect {
        /// `echo-example`, `bootstrap-example`, or the tree itself as JSON text
        #[arg(value_name = "AST")]
        input: String,
        /// Output format
        #[arg(long, default_value = "markdown")]
        format: InspectionFormat,
        /// Output file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Has no effect yet
        #[arg(long)]
        detailed: bool,
    },
    // Playground feature removed in v1.0 - will be moved to separate rash-playground crate in v1.1
    /// Write a program as one self-extracting shell script
    ///
    /// The script needs sh, base64, and zstd or gzip where it runs.
    Compile {
        /// Input Rust source file
        rust_source: PathBuf,
        /// Where to write the script
        #[arg(short, long)]
        output: PathBuf,
        /// Has no effect yet: the script runs in the shell of the system
        #[arg(long, value_enum, default_value = "dash")]
        runtime: CompileRuntime,
        /// Has no effect: the output is always a self-extracting script
        #[arg(long)]
        self_extracting: bool,
        /// Refused: a container image cannot be built yet
        #[arg(long)]
        container: bool,
        /// Has no effect yet
        #[arg(long, value_enum, default_value = "oci")]
        container_format: ContainerFormatArg,
    },
    /// Lint shell scripts or Rust source for safety issues
    Lint {
        /// Input file(s) or directories (shell script, Makefile, or Dockerfile)
        #[arg(value_name = "FILE", required = true, num_args = 1..)]
        input: Vec<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: LintFormat,
        /// Enable auto-fix suggestions (SAFE fixes only)
        #[arg(long)]
        fix: bool,
        /// Apply fixes with assumptions (requires --fix, includes SAFE + SAFE-WITH-ASSUMPTIONS fixes)
        #[arg(long, requires = "fix")]
        fix_assumptions: bool,
        /// Output file for fixed content
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Disable .bashrsignore file processing (Issue #58)
        #[arg(long)]
        no_ignore: bool,
        /// Path to ignore file (defaults to .bashrsignore in project root)
        #[arg(long, value_name = "FILE")]
        ignore_file: Option<PathBuf>,
        /// Suppress info-level messages, show only warnings and errors (Issue #75)
        #[arg(short = 'q', long)]
        quiet: bool,
        /// Minimum severity level to display (info, warning, error)
        #[arg(long, value_enum, default_value = "info")]
        level: LintLevel,
        /// Ignore specific rule codes (comma-separated: SEC010,DET002)
        #[arg(long, value_name = "RULES")]
        ignore: Option<String>,
        /// Exclude specific rule (shellcheck-compatible, can be repeated)
        #[arg(short = 'e', value_name = "CODE", action = clap::ArgAction::Append)]
        exclude: Option<Vec<String>>,
        /// Export diagnostics in CITL format for OIP integration (Issue #83)
        #[arg(long, value_name = "FILE")]
        citl_export: Option<PathBuf>,
        /// Lint profile for specialized validation (standard, coursera, devcontainer)
        #[arg(long, value_enum, default_value = "standard")]
        profile: LintProfileArg,
        /// Has no effect
        #[arg(long)]
        graded: bool,
        /// CI mode: suppress colors, emit GitHub Actions annotations
        #[arg(long)]
        ci: bool,
        /// Minimum severity to trigger non-zero exit code (default: warning)
        #[arg(long, value_enum, default_value = "warning")]
        fail_on: LintLevel,
    },
    /// Purify bash scripts (determinism + idempotency + safety)
    Purify {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output file (defaults to stdout)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Show detailed transformation report
        #[arg(long)]
        report: bool,
        /// Generate test suite for purified script
        #[arg(long)]
        with_tests: bool,
        /// With --with-tests: also generate property-based tests (100+ cases)
        #[arg(long)]
        property_tests: bool,
        /// Enable gradual type checking (check type annotations in comments)
        #[arg(long)]
        type_check: bool,
        /// Emit runtime type guards in purified output (implies --type-check)
        #[arg(long)]
        emit_guards: bool,
        /// Treat type warnings as errors
        #[arg(long)]
        type_strict: bool,
        /// Show unified diff of original vs purified output
        #[arg(long)]
        diff: bool,
        /// Verify purified output passes shellcheck
        #[arg(long)]
        verify: bool,
        /// Recursively purify all .sh files in a directory
        #[arg(long)]
        recursive: bool,
        /// Opt-in: execute script in confined container oracle to verify a learned rewrite against all four reward gates (falls back to rules-only if unavailable or any gate fails)
        #[arg(long)]
        learned: bool,
    },
    /// Combined safety check: lint findings + classification (SSC v11 S8.2)
    SafetyCheck {
        /// Input script file
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Force format (auto-detected from extension if omitted)
        #[arg(long, value_enum)]
        format: Option<ClassifyFormat>,
    },
    /// Apply auto-fixes to shell scripts (SSC v11 S8.1, Linter Spec S9)
    Fix {
        /// Input file(s) to fix
        #[arg(value_name = "FILE", required = true, num_args = 1..)]
        input: Vec<PathBuf>,
        /// Preview fixes without applying them
        #[arg(long)]
        dry_run: bool,
        /// Include SAFE-WITH-ASSUMPTIONS fixes (default: SAFE only)
        #[arg(long)]
        assumptions: bool,
        /// Write fixed output to a different file (single input only)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Path to chat model directory for ML-powered fix suggestions (requires `ml` feature)
        #[arg(long, value_name = "DIR")]
        chat_model: Option<PathBuf>,
    },
    /// Explain script safety with detailed natural-language analysis (SSC v11 S8.1)
    Explain {
        /// Input script file
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Force format (auto-detected from extension if omitted)
        #[arg(long, value_enum)]
        format: Option<ClassifyFormat>,
        /// Path to chat model directory for ML-powered explanation (requires `ml` feature)
        #[arg(long, value_name = "DIR")]
        chat_model: Option<PathBuf>,
    },
    /// Parse a shell script and print its AST plus every simple command as JSON
    Parse {
        /// Input script file, or - for stdin
        #[arg(value_name = "FILE")]
        input: String,
        /// Output format
        #[arg(long, value_enum, default_value = "json")]
        format: ParseFormat,
    },
    /// Classify script safety (supports bash, Makefile, Dockerfile)
    Classify {
        /// Input script file
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output as JSON
        #[arg(long)]
        json: bool,
        /// Multi-label mode: show all applicable labels, not just the primary one
        #[arg(long)]
        multi_label: bool,
        /// Force format (auto-detected from extension if omitted)
        #[arg(long, value_enum)]
        format: Option<ClassifyFormat>,
        /// Path to trained linear probe weights (probe.json from train-classifier). Needs --model
        /// and a build with the feature `ml`
        #[arg(long)]
        probe: Option<std::path::PathBuf>,
        /// Path to trained MLP probe weights (mlp_probe.json from train-classifier --mlp). Needs
        /// --model and a build with the feature `ml`
        #[arg(long)]
        mlp_probe: Option<std::path::PathBuf>,

        /// Path to CodeBERT model directory (for Stage 1 ML classification with --probe or --mlp-probe)
        #[arg(long)]
        model: Option<std::path::PathBuf>,
    },

    /// Makefile parsing, purification, and transformation
    Make {
        #[command(subcommand)]
        command: MakeCommands,
    },

    /// Dockerfile purification and linting (NEW in v6.36.0)
    Dockerfile {
        #[command(subcommand)]
        command: DockerfileCommands,
    },

    /// Dev Container validation (devcontainer.json) (NEW in v6.43.0)
    Devcontainer {
        #[command(subcommand)]
        command: DevContainerCommands,
    },

    /// Shell artifact compliance system (NEW in v7.1.0 - SPEC-COMPLY-2026-001)
    Comply {
        #[command(subcommand)]
        command: ComplyCommands,
    },

    /// Artifact noun: `artifact discover|list` (#845; `comply track` stays as an alias)
    Artifact {
        #[command(subcommand)]
        command: ComplyTrackCommands,
    },

    /// Keyring noun: `keyring init|add|list|remove` (#845; `installer keyring` stays as an alias)
    Keyring {
        #[command(subcommand)]
        command: KeyringCommands,
    },

    /// Script noun: `script comply` and `script score` (#681; old names stay as aliases)
    Script {
        #[command(subcommand)]
        command: ScriptCommands,
    },

    /// List the CLI surface: every command and its verbs (`--format json` for machines)
    Surface {
        /// Output format
        #[arg(long, value_enum, default_value = "text")]
        format: crate::cli::surface_commands::SurfaceFormat,
    },

    /// V2 corpus scoring and quality measurement (NEW in v7.2.0)
    Corpus {
        #[command(subcommand)]
        command: CorpusCommands,
    },

    /// Write or serve a browser page that purifies scripts as you type
    #[cfg(feature = "showcase")]
    Showcase {
        /// Folder to write the page to
        #[arg(default_value = "bashrs-showcase-page", conflicts_with = "serve")]
        dir: PathBuf,

        /// Serve the page to this computer only, without writing files
        #[arg(long)]
        serve: bool,

        /// Port for `--serve` (0 takes a free one)
        #[arg(long, default_value_t = 8080, requires = "serve")]
        port: u16,
    },

    /// Replace this program with the latest release (`--check` only reports it)
    Update {
        /// Report current vs latest release without installing
        #[arg(long)]
        check: bool,
    },

    /// Shell configuration file management (NEW in v7.0)
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },

    /// Interactive REPL: run, purify, lint, parse and explain commands
    Repl {
        /// Has no effect yet
        #[arg(long)]
        debug: bool,

        /// Refused: the REPL has no sandbox, and this option never restricted a command
        #[arg(long)]
        sandboxed: bool,

        /// Has no effect: nothing limits the memory of a command
        #[arg(long)]
        max_memory: Option<usize>,

        /// Has no effect: nothing limits the time of a command
        #[arg(long)]
        timeout: Option<u64>,

        /// Has no effect: nothing limits the recursion of a command
        #[arg(long)]
        max_depth: Option<usize>,
    },

    /// Terminal User Interface with multi-panel layout (NEW)
    #[cfg(feature = "tui")]
    Tui,

    /// Enforce quality gates (NEW in v6.42.0)
    Gate {
        /// Quality gate tier (1=fast, 2=pre-commit, 3=nightly). A gate that is switched off, or
        /// whose program is missing, is listed as not checked
        #[arg(long, default_value = "1")]
        tier: u8,

        /// Report format
        #[arg(long, value_enum, default_value = "human")]
        report: ReportFormat,

        #[command(subcommand)]
        action: Option<GateAction>,
    },

    /// Generate work-step scripts from typed action contracts (#1069)
    Action {
        #[command(subcommand)]
        action: ActionAction,
    },

    /// Run bash script tests (NEW in v6.10.0 - Bash Quality Tools)
    Test {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: TestOutputFormat,

        /// Show detailed test results
        #[arg(long)]
        detailed: bool,

        /// Run only tests matching pattern
        #[arg(long)]
        pattern: Option<String>,
    },

    /// Score bash script quality (NEW in v6.11.0 - Bash Quality Tools)
    Score {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: ScoreOutputFormat,

        /// Show detailed dimension scores
        #[arg(long)]
        detailed: bool,

        /// Use Dockerfile-specific quality scoring
        #[arg(long)]
        dockerfile: bool,

        /// Dockerfiles only: add a score from the estimated size and the layers. Nothing is run
        #[arg(long)]
        runtime: bool,

        /// Show letter grade (A+, A, B+, B, C+, C, D, F)
        #[arg(long)]
        grade: bool,

        /// Dockerfiles only, with --runtime: the size limit of a platform (coursera)
        #[arg(long, value_enum)]
        profile: Option<LintProfileArg>,
    },

    /// Run comprehensive quality audit (NEW in v6.12.0 - Bash Quality Tools)
    Audit {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: AuditOutputFormat,

        /// Enable strict mode (fail on warnings)
        #[arg(long)]
        strict: bool,

        /// Show detailed check results
        #[arg(long)]
        detailed: bool,

        /// Minimum grade required (A+, A, B+, B, C+, C, D, F)
        #[arg(long)]
        min_grade: Option<String>,
    },

    /// Generate coverage report (NEW in v6.13.0 - Bash Quality Tools)
    Coverage {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "terminal")]
        format: CoverageOutputFormat,

        /// Minimum coverage percentage required
        #[arg(long)]
        min: Option<u8>,

        /// Show detailed coverage breakdown
        #[arg(long)]
        detailed: bool,

        /// Output file for HTML/LCOV format
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Format bash scripts (NEW in v6.14.0 - Bash Quality Tools)
    Format {
        /// Input bash script file(s)
        #[arg(value_name = "FILE", required = true)]
        inputs: Vec<PathBuf>,

        /// Check if files are formatted without applying changes
        #[arg(long)]
        check: bool,

        /// Show diff without applying changes
        #[arg(long)]
        dry_run: bool,

        /// Output file (for single input file)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    #[command(flatten)]
    Ext(super::args_ext::CommandsExt),
}

include!("args_valueenum.rs");
