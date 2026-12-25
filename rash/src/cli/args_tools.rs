use super::args::{AuditOutputFormat, LintFormat, LintProfileArg, MakeOutputFormat, ReportFormat};
use clap::{Subcommand, ValueEnum};
use std::path::PathBuf;

/// Comply subcommands (SPEC-COMPLY-2026-001)
#[derive(Subcommand)]
pub enum ComplyCommands {
    /// Initialize .bashrs/comply.toml manifest
    Init {
        /// Scopes to track
        #[arg(long, value_enum, default_value = "project")]
        scope: ComplyScopeArg,

        /// Enable pzsh integration
        #[arg(long)]
        pzsh: bool,

        /// Strict mode (all rules enforced, zero tolerance)
        #[arg(long)]
        strict: bool,
    },

    /// Layer 1 (Jidoka): Automated compliance verification
    Check {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Scope to check
        #[arg(long, value_enum)]
        scope: Option<ComplyScopeArg>,

        /// Exit with error if non-compliant (grade F)
        #[arg(long)]
        strict: bool,

        /// Show only non-compliant artifacts
        #[arg(long)]
        failures_only: bool,

        /// Minimum acceptable score (exit non-zero if below)
        #[arg(long)]
        min_score: Option<u32>,

        /// Output format
        #[arg(short, long, value_enum, default_value = "text")]
        format: ComplyFormat,

        /// Write the report to FILE instead of stdout (#1106)
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
    },

    /// Show current compliance status (alias for check)
    Status {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Output format
        #[arg(short, long, value_enum, default_value = "text")]
        format: ComplyFormat,
    },

    /// Manage tracked artifacts
    Track {
        #[command(subcommand)]
        command: ComplyTrackCommands,
    },

    /// List all compliance rules with descriptions and weights
    Rules {
        /// Output format
        #[arg(short, long, value_enum, default_value = "text")]
        format: ComplyFormat,
    },

    /// Prove COMPLY-002 can pass and fail: a clean script must pass, a planted $RANDOM script must fail
    SelfTest,

    /// Generate compliance report (Phase 2)
    Report {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Output format
        #[arg(short, long, value_enum, default_value = "markdown")]
        format: ComplyFormat,

        /// Write output to file
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Scope to report
        #[arg(long, value_enum)]
        scope: Option<ComplyScopeArg>,
    },

    /// Install pre-commit compliance hooks (Phase 2)
    Enforce {
        /// 1 lists only the files that fail, 2 and 3 list every file. Every tier runs all rules
        /// and stops a commit on grade F
        #[arg(long, default_value = "1", value_parser = clap::value_parser!(u8).range(1..=3))]
        tier: u8,

        /// Remove enforcement hooks
        #[arg(long)]
        uninstall: bool,
    },

    /// Show what changed since the last `comply diff`, and save the current state
    Diff {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Same as without this option: compare with the last `comply diff`
        #[arg(long)]
        since_last: bool,
    },
}

/// Track subcommands
#[derive(Subcommand)]
pub enum ComplyTrackCommands {
    /// Auto-discover artifacts in project
    Discover {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Scope to discover
        #[arg(long, value_enum, default_value = "project")]
        scope: ComplyScopeArg,
    },

    /// List tracked artifacts
    List {
        /// Project path
        #[arg(short, long, default_value = ".")]
        path: PathBuf,

        /// Scope to list
        #[arg(long, value_enum)]
        scope: Option<ComplyScopeArg>,
    },
}

/// Scope argument for comply commands
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum ComplyScopeArg {
    /// Project artifacts (*.sh, Makefile, Dockerfile)
    #[default]
    Project,
    /// User config files (~/.zshrc, ~/.bashrc)
    User,
    /// System config files (/etc/profile, read-only)
    System,
    /// All scopes
    All,
}

/// Output format for comply commands
#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub enum ComplyFormat {
    /// Human-readable text
    #[default]
    Text,
    /// JSON format for CI/CD
    Json,
    /// Markdown report
    Markdown,
}

#[derive(Subcommand)]
pub enum MakeCommands {
    /// Transpile Rust DSL to Makefile
    Build {
        /// Input Rust file with Makefile DSL
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output Makefile path
        #[arg(short, long, default_value = "Makefile")]
        output: PathBuf,
    },

    /// Parse Makefile to AST
    Parse {
        /// Input Makefile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "text")]
        format: MakeOutputFormat,
    },

    /// Purify Makefile (determinism + idempotency), or refuse it and name the line that cannot be carried over
    Purify {
        /// Input Makefile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output file (defaults to stdout or in-place with --fix)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Apply fixes in-place (creates .bak backup)
        #[arg(long)]
        fix: bool,

        /// Show detailed transformation report
        #[arg(long)]
        report: bool,

        /// Report format
        #[arg(long, value_enum, default_value = "human")]
        format: ReportFormat,

        /// Generate test suite for purified Makefile
        #[arg(long)]
        with_tests: bool,

        /// With --with-tests: also generate property-based tests (100+ cases)
        #[arg(long)]
        property_tests: bool,

        /// Preserve formatting (keep blank lines, multi-line format)
        #[arg(long)]
        preserve_formatting: bool,

        /// Split longer lines between words, but not in a quoted text or with .ONESHELL (default: unlimited)
        #[arg(long)]
        max_line_length: Option<usize>,

        /// Skip blank line removal transformation
        #[arg(long)]
        skip_blank_line_removal: bool,

        /// Keep the first command of a recipe on several lines if it is written so
        #[arg(long)]
        skip_consolidation: bool,
    },

    /// Lint Makefile for quality issues
    Lint {
        /// Input Makefile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: LintFormat,

        /// Apply automatic fixes
        #[arg(long)]
        fix: bool,

        /// Output file (defaults to in-place with --fix)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Filter by specific rules (comma-separated: MAKE001,MAKE003)
        #[arg(long)]
        rules: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum DockerfileCommands {
    /// Transpile Rust DSL to Dockerfile
    Build {
        /// Input Rust file with Dockerfile DSL
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output Dockerfile path
        #[arg(short, long, default_value = "Dockerfile")]
        output: PathBuf,

        /// Base image (e.g., "rust:1.75-alpine")
        #[arg(long)]
        base_image: Option<String>,
    },

    /// Purify Dockerfile (auto-fix security and best practices issues)
    Purify {
        /// Input Dockerfile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output file (defaults to stdout, or to the input with --fix)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Write to the input, after a copy to .bak. With --output, the input stays as it is
        #[arg(long)]
        fix: bool,

        /// Don't create backup with --fix (dangerous!)
        #[arg(long)]
        no_backup: bool,

        /// Show changes without applying (dry-run mode)
        #[arg(long)]
        dry_run: bool,

        /// Has no effect
        #[arg(long)]
        report: bool,

        /// Has no effect
        #[arg(long, value_enum, default_value = "human")]
        format: ReportFormat,

        /// Don't add USER directive (for special cases)
        #[arg(long)]
        skip_user: bool,

        /// Has no effect: RUN commands are purified as without it
        #[arg(long)]
        skip_bash_purify: bool,
    },

    /// Lint Dockerfile for issues (existing functionality)
    Lint {
        /// Input Dockerfile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: LintFormat,

        /// Filter by specific rules (comma-separated, DOCKER001 to DOCKER006)
        #[arg(long)]
        rules: Option<String>,
    },

    /// Estimate the size and the layers of a Docker image; nothing is built or run
    Profile {
        /// Input Dockerfile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Show the number of layers and a rough estimate of the build time
        #[arg(long)]
        build: bool,

        /// Show the layers, with --build
        #[arg(long)]
        layers: bool,

        /// Show the limit of the platform for the startup time; nothing is measured
        #[arg(long)]
        startup: bool,

        /// Show the limit of the platform for the memory; nothing is measured
        #[arg(long)]
        memory: bool,

        /// Show the limit of the platform for the CPUs; nothing is measured
        #[arg(long)]
        cpu: bool,

        /// Has no effect: no script is run
        #[arg(long, value_name = "SCRIPT")]
        workload: Option<PathBuf>,

        /// Has no effect
        #[arg(long, default_value = "", hide_default_value = true)]
        duration: String,

        /// Apply platform-specific constraints (coursera)
        #[arg(long, value_enum)]
        profile: Option<LintProfileArg>,

        /// Show the options of `docker run` for the limits of the platform
        #[arg(long)]
        simulate_limits: bool,

        /// The same as --build --startup --memory --cpu
        #[arg(long)]
        full: bool,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: ReportFormat,
    },

    /// Check Docker image size and detect bloat patterns
    SizeCheck {
        /// Input Dockerfile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Show verbose size breakdown by layer
        #[arg(long)]
        verbose: bool,

        /// Show per-layer size analysis
        #[arg(long)]
        layers: bool,

        /// Detect common size bloat patterns
        #[arg(long)]
        detect_bloat: bool,

        /// Has no effect: no image is built
        #[arg(long)]
        verify: bool,

        /// Has no effect: no image is built
        #[arg(long)]
        docker_verify: bool,

        /// Apply platform-specific size constraints (coursera = 10GB)
        #[arg(long, value_enum)]
        profile: Option<LintProfileArg>,

        /// Exit with error if estimated size exceeds limit
        #[arg(long)]
        strict: bool,

        /// Custom maximum size limit (e.g., "5GB", "500MB")
        #[arg(long, value_name = "SIZE")]
        max_size: Option<String>,

        /// Show compression opportunities
        #[arg(long)]
        compression_analysis: bool,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: ReportFormat,
    },

    /// Lint a Dockerfile, and check its estimated size with --size-check
    ///
    /// The exit status is 0 also when the validation fails. Use --strict in a script.
    FullValidate {
        /// Input Dockerfile
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Apply platform-specific validation (coursera)
        #[arg(long, value_enum)]
        profile: Option<LintProfileArg>,

        /// Include size verification
        #[arg(long)]
        size_check: bool,

        /// Has no effect yet
        #[arg(long)]
        graded: bool,

        /// Has no effect yet: no container is run
        #[arg(long)]
        runtime: bool,

        /// Exit with an error if the validation fails. A warning then makes it fail, too
        #[arg(long)]
        strict: bool,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: ReportFormat,
    },
}
/// Script noun (#681): the same handlers as `comply` and `score`, under `script`.
#[derive(Subcommand)]
pub enum ScriptCommands {
    /// Shell artifact compliance (same as `bashrs comply`)
    Comply {
        #[command(subcommand)]
        command: ComplyCommands,
    },

    /// Score a bash script (same flags as `bashrs score`)
    Score {
        /// Input bash script file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: super::args::ScoreOutputFormat,

        /// Show detailed dimension scores
        #[arg(long)]
        detailed: bool,

        /// Use Dockerfile-specific quality scoring
        #[arg(long)]
        dockerfile: bool,

        /// Include runtime performance metrics in score
        #[arg(long)]
        runtime: bool,

        /// Show letter grade (A+, A, B+, B, C+, C, D, F)
        #[arg(long)]
        grade: bool,

        /// Apply platform-specific scoring profile (coursera)
        #[arg(long, value_enum)]
        profile: Option<LintProfileArg>,
    },
}
include!("args_tools_devcontainer.rs");
