//! Counts the lines of code in `rash/src` of the bashrs repository.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: rash-metrics

Counts the lines of code, comments and blank lines in `rash/src` of the bashrs repository.";

#[derive(Default)]
struct Lines {
    files: usize,
    code: usize,
    comments: usize,
    blank: usize,
}

impl Lines {
    fn total(&self) -> usize {
        self.code + self.comments + self.blank
    }

    fn add_text(&mut self, text: &str) {
        self.files += 1;
        for line in text.lines().map(str::trim) {
            let starts = ["//", "/*", "* ", "*/"];
            if line.is_empty() {
                self.blank += 1;
            } else if line == "*" || starts.iter().any(|start| line.starts_with(start)) {
                self.comments += 1;
            } else {
                self.code += 1;
            }
        }
    }

    fn add_folder(&mut self, folder: &Path) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                self.add_folder(&path)?;
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                self.add_text(&fs::read_to_string(&path)?);
            }
        }
        Ok(())
    }

    /// The lines of all Rust files in the folder. Every count is 0 if there is no such folder.
    fn of(folder: &Path) -> io::Result<Self> {
        let mut lines = Self::default();
        if folder.is_dir() {
            lines.add_folder(folder)?;
        }
        Ok(lines)
    }
}

fn print_metrics(sources: &Path) -> io::Result<()> {
    let lines = Lines::of(sources)?;
    let total = lines.total();
    if total == 0 {
        let message =
            "it counts the code of bashrs, and there is no line of Rust in `rash/src` here";
        return Err(io::Error::new(ErrorKind::NotFound, message));
    }
    println!("\n## RASH Custom Metrics\n\n### Code Statistics");
    println!("- Total Lines: {total}");
    for (what, count) in [
        ("Code", lines.code),
        ("Comment", lines.comments),
        ("Blank", lines.blank),
    ] {
        let share = 100.0 * count as f64 / total as f64;
        println!("- {what} Lines: {count} ({share:.1}%)");
    }
    println!("- Average File Size: {} lines", total / lines.files);

    println!("\n### Module Analysis");
    for module in ["ast", "cli", "emitter", "ir", "services", "verifier"] {
        let lines = Lines::of(&sources.join(module))?;
        if lines.files > 0 {
            println!("- {module}: {} lines ({} code)", lines.total(), lines.code);
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    if std::env::args().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if let Err(error) = print_metrics(Path::new("rash/src")) {
        eprintln!("rash-metrics: {error}");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}
