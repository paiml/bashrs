use clap::Subcommand;
use std::path::PathBuf;

use super::args::{CfgOutputFormat, MutateFormat, PlaybookFormat, SimulateFormat};

#[cfg(feature = "oracle")]
use super::args::ExplainErrorFormat;

use super::args::InstallerCommands;

#[derive(Subcommand)]
pub enum CommandsExt {
    /// Benchmark shell script(s) with scientific rigor (NEW in v6.25.0)
    Bench {
        /// Shell script(s) to benchmark
        #[arg(value_name = "SCRIPT", required = true)]
        scripts: Vec<PathBuf>,

        /// Number of warmup iterations
        #[arg(short = 'w', long, default_value = "3")]
        warmup: usize,

        /// Number of measured iterations
        #[arg(short = 'i', long, default_value = "10")]
        iterations: usize,

        /// Output results to JSON file
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,

        /// Enable quality gates (lint + determinism checks)
        #[arg(short = 's', long)]
        strict: bool,

        /// Verify script produces identical output
        #[arg(long)]
        verify_determinism: bool,

        /// Show raw iteration times
        #[arg(long)]
        show_raw: bool,

        /// Suppress progress output
        #[arg(short = 'q', long)]
        quiet: bool,

        /// Measure memory usage (requires /usr/bin/time)
        #[arg(short = 'm', long)]
        measure_memory: bool,

        /// Output results in CSV format (Issue #77)
        #[arg(long)]
        csv: bool,

        /// Disable ANSI colors in output (Issue #77)
        #[arg(long)]
        no_color: bool,
    },

    /// Two-process self-play loop: a teacher and a student over stdin/stdout (GH-1273)
    #[cfg(feature = "oracle")]
    SelfPlay {
        #[command(subcommand)]
        command: SelfPlayCommands,
    },

    /// Explain shell error using ML classification (NEW in v6.40.0)
    #[cfg(feature = "oracle")]
    ExplainError {
        /// Error message to classify
        #[arg(value_name = "ERROR")]
        error: String,

        /// Command that produced the error (optional, improves accuracy)
        #[arg(short = 'c', long)]
        command: Option<String>,

        /// Has no effect yet
        #[arg(long, default_value = "bash")]
        shell: String,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: ExplainErrorFormat,

        /// Show confidence scores and related patterns
        #[arg(long)]
        detailed: bool,
    },

    /// Print the version, the machine and the first state of a playbook file
    ///
    /// The YAML, the states and the steps are not checked yet, and no step can be run.
    Playbook {
        /// Playbook YAML file
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Refused without --dry-run: no step can be run yet
        #[arg(long)]
        run: bool,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: PlaybookFormat,

        /// Print the first state once more
        #[arg(long)]
        verbose: bool,

        /// Print what is printed without it, marked as a dry run
        #[arg(long)]
        dry_run: bool,
    },

    /// Count the places in a script that a mutation test could change
    ///
    /// No mutant is written or run, so there is no kill rate.
    Mutate {
        /// Shell script to mutate
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Has no effect yet
        #[arg(long)]
        config: Option<PathBuf>,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: MutateFormat,

        /// The most places to count
        #[arg(long, default_value = "10")]
        count: usize,

        /// List the places; only for the human format
        #[arg(long)]
        show_survivors: bool,

        /// Refused: no mutant files are written
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Scan a script for patterns that differ from run to run: $RANDOM, $$, $PPID, date, mktemp
    ///
    /// The script is not run.
    Simulate {
        /// Shell script to scan
        #[arg(value_name = "FILE")]
        input: PathBuf,

        /// Has no effect: the script is not run
        #[arg(long, default_value = "42")]
        seed: u64,

        /// Verify determinism by scanning for non-deterministic patterns (the script is not executed)
        #[arg(long)]
        verify: bool,

        /// Has no effect: the script is not run
        #[arg(long)]
        mock_externals: bool,

        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: SimulateFormat,

        /// Print the steps of the scan
        #[arg(long)]
        trace: bool,
    },

    /// TDD-first installer framework (NEW in v7.0 - Issue #104)
    Installer {
        #[command(subcommand)]
        command: InstallerCommands,
    },

    /// Control flow graph analysis for bash scripts (Sprint 5: Formal CFG)
    Cfg {
        /// Input bash script
        #[arg(value_name = "FILE")]
        input: PathBuf,
        /// Output format
        #[arg(long, value_enum, default_value = "human")]
        format: CfgOutputFormat,
        /// Show per-function CFG breakdown
        #[arg(long)]
        per_function: bool,
    },

    /// Generate adversarial training data for shell safety classifier
    GenerateAdversarial {
        /// Output JSONL file path (required — prevents accidental CWD file creation)
        #[arg(short, long)]
        output: PathBuf,

        /// RNG seed for reproducible generation
        #[arg(long, default_value = "42")]
        seed: u64,

        /// Number of samples per minority class (classes 2, 3, 4)
        #[arg(long, default_value = "2500")]
        count_per_class: usize,

        /// Extra needs-quoting (class 1) samples
        #[arg(long, default_value = "500")]
        extra_needs_quoting: usize,

        /// Verify each script against derive_safety_label for self-consistency
        #[arg(long)]
        verify: bool,

        /// Show generation statistics
        #[arg(long)]
        stats: bool,
    },
}

/// The modes of `bashrs self-play` (GH-1273). Scripts run only in a container sandbox: the
/// image is read from `SELFPLAY_IMAGE` and there is no host fallback.
#[cfg(feature = "oracle")]
#[derive(Subcommand, Debug, Clone)]
pub enum SelfPlayCommands {
    /// Teacher: send tasks, read proposals, run the oracle and send each verdict (stdin/stdout)
    Teacher {
        /// Seed of the run; the student must be started with the same seed
        #[arg(long, default_value = "1")]
        seed: u64,
        /// Number of training rounds
        #[arg(long, default_value = "10")]
        rounds: usize,
    },
    /// Student: read tasks, propose a rewrite and learn from each verdict (stdin/stdout)
    Student {
        /// Seed of the starting policy; it must equal the teacher's
        #[arg(long, default_value = "1")]
        seed: u64,
    },
    /// Start one teacher and one student of this binary and connect them
    Run {
        /// Number of training rounds
        #[arg(long, default_value = "10")]
        rounds: usize,
        /// Seed of the run
        #[arg(long, default_value = "1")]
        seed: u64,
    },
}
