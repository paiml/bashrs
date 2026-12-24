//! Counts the code of the bashrs repository for `docs/quality-dashboard.md`.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: quality-dashboard

Counts the files, lines and tests in `rash/src` of the bashrs repository, and writes them to
`docs/quality-dashboard.md`. It checks nothing.";

fn add_rust_files(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            add_rust_files(&path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

fn write_dashboard(sources: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    if sources.is_dir() {
        add_rust_files(sources, &mut files)?;
    }
    if files.is_empty() {
        let message = "it counts the code of bashrs, and there is no Rust file in `rash/src` here";
        return Err(io::Error::new(ErrorKind::NotFound, message));
    }
    let texts = files.iter().map(fs::read_to_string);
    let texts = texts.collect::<io::Result<Vec<String>>>()?;
    let lines: usize = texts.iter().map(|text| text.lines().count()).sum();
    let tests = texts
        .iter()
        .flat_map(|text| text.lines())
        .filter(|line| line.trim() == "#[test]")
        .count();
    let dashboard = format!(
        "# RASH Quality Dashboard\n\nGenerated: {}\n\n- Files: {}\n- Lines: {lines}\n- Tests: {tests}\n",
        bashrs::clock::utc_rfc3339(),
        files.len(),
    );
    fs::create_dir_all("docs")?;
    fs::write("docs/quality-dashboard.md", dashboard)
}

fn main() -> ExitCode {
    if std::env::args().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if let Err(error) = write_dashboard(Path::new("rash/src")) {
        eprintln!("quality-dashboard: {error}");
        return ExitCode::from(2);
    }
    println!("Wrote docs/quality-dashboard.md");
    ExitCode::SUCCESS
}
