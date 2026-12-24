//! Counts the lines of code in `rash/src` of the bashrs repository.

use std::fs;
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
            let is_comment = ["//", "/*", "*"]
                .iter()
                .any(|start| line.starts_with(start));
            match (line.is_empty(), is_comment) {
                (true, _) => self.blank += 1,
                (_, true) => self.comments += 1,
                _ => self.code += 1,
            }
        }
    }

    fn add_folder(&mut self, folder: &Path) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                self.add_folder(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                self.add_text(&fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }

    fn of(folder: &Path) -> Self {
        let mut lines = Self::default();
        lines.add_folder(folder);
        lines
    }
}

fn main() -> ExitCode {
    if std::env::args().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let sources = Path::new("rash/src");
    let lines = Lines::of(sources);
    let total = lines.total();
    if total == 0 {
        eprintln!("rash-metrics counts the code of bashrs, and this folder has no `rash/src`");
        return ExitCode::from(2);
    }
    let share = |count: usize| 100.0 * count as f64 / total as f64;
    println!("\n## RASH Custom Metrics\n\n### Code Statistics");
    println!("- Total Lines: {total}");
    println!("- Code Lines: {} ({:.1}%)", lines.code, share(lines.code));
    println!(
        "- Comment Lines: {} ({:.1}%)",
        lines.comments,
        share(lines.comments)
    );
    println!(
        "- Blank Lines: {} ({:.1}%)",
        lines.blank,
        share(lines.blank)
    );
    println!("- Average File Size: {} lines", total / lines.files);

    println!("\n### Module Analysis");
    for module in ["ast", "cli", "emitter", "ir", "services", "verifier"] {
        let lines = Lines::of(&sources.join(module));
        if lines.files > 0 {
            println!("- {module}: {} lines ({} code)", lines.total(), lines.code);
        }
    }
    ExitCode::SUCCESS
}
