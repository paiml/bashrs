//! Compares the values in two JSON reports with limits.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::fs;
use std::io::ErrorKind;
use std::process::ExitCode;

const COMPLEXITY: &str = "complexity-current.json";
const DEAD_CODE: &str = "deadcode-current.json";

const USAGE: &str = "\
Usage: quality-gate [OPTIONS]

Reads two reports in this folder, and fails if a file in them is above a limit:

  complexity-current.json  {\"files\": [{\"file_path\", \"max_cyclomatic\", \"max_cognitive\"}]}
  deadcode-current.json    {\"files\": [{\"file_path\", \"dead_code_count\"}]}

One of the two is enough. With neither, nothing is checked, and that is an error.

Options:
  --complexity-threshold <N>  Cyclomatic complexity [default: 10]
  --cognitive-threshold <N>   Cognitive complexity [default: 15]
  --dead-code-threshold <N>   Dead code [default: 5]";

#[derive(Deserialize)]
struct Report<File> {
    files: Vec<File>,
}

#[derive(Deserialize)]
struct FileComplexity {
    file_path: String,
    max_cyclomatic: u32,
    max_cognitive: u32,
}

#[derive(Deserialize)]
struct DeadCodeFile {
    file_path: String,
    dead_code_count: u32,
}

/// Parse threshold argument from command line
fn parse_threshold_arg(args: &[String], flag: &str, default: u32) -> u32 {
    args.iter()
        .position(|arg| arg == flag)
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// The files of a report, or `None` where there is no such report
fn files_of<File: DeserializeOwned>(report: &str) -> Result<Option<Vec<File>>, String> {
    let text = match fs::read_to_string(report) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{report}: {error}")),
    };
    let parsed = serde_json::from_str::<Report<File>>(&text);
    let parsed = parsed.map_err(|error| format!("{report}: {error}"))?;
    Ok(Some(parsed.files))
}

/// Says whether each value is within the limit, and names the files where it is not
fn is_within<'a>(what: &str, limit: u32, values: impl Iterator<Item = (&'a str, u32)>) -> bool {
    let (above, within): (Vec<_>, Vec<_>) = values.partition(|(_, value)| *value > limit);
    let files = above.len() + within.len();
    if above.is_empty() {
        println!("Passed: {what} up to {limit}, files in the report: {files}");
        return true;
    }
    eprintln!("Failed: {what} up to {limit}, files in the report: {files}");
    for (file, value) in above {
        eprintln!("  {file}: {value}");
    }
    false
}

fn is_complexity_within(files: &[FileComplexity], args: &[String]) -> bool {
    let limit = parse_threshold_arg(args, "--complexity-threshold", 10);
    let values = files
        .iter()
        .map(|f| (f.file_path.as_str(), f.max_cyclomatic));
    let cyclomatic = is_within("cyclomatic complexity", limit, values);
    let limit = parse_threshold_arg(args, "--cognitive-threshold", 15);
    let values = files
        .iter()
        .map(|f| (f.file_path.as_str(), f.max_cognitive));
    is_within("cognitive complexity", limit, values) && cyclomatic
}

fn is_dead_code_within(files: &[DeadCodeFile], args: &[String]) -> bool {
    let limit = parse_threshold_arg(args, "--dead-code-threshold", 5);
    let values = files
        .iter()
        .map(|f| (f.file_path.as_str(), f.dead_code_count));
    is_within("dead code", limit, values)
}

/// Whether every value in the reports is within its limit
fn gate(args: &[String]) -> Result<bool, String> {
    let complexity = files_of::<FileComplexity>(COMPLEXITY)?;
    let dead_code = files_of::<DeadCodeFile>(DEAD_CODE)?;
    if complexity.is_none() && dead_code.is_none() {
        return Err(format!(
            "nothing was checked: this folder has no {COMPLEXITY} and no {DEAD_CODE}"
        ));
    }
    for (report, is_missing) in [
        (COMPLEXITY, complexity.is_none()),
        (DEAD_CODE, dead_code.is_none()),
    ] {
        if is_missing {
            eprintln!("Not checked: {report}: there is no such file");
        }
    }
    let complexity = complexity.is_none_or(|files| is_complexity_within(&files, args));
    let dead_code = dead_code.is_none_or(|files| is_dead_code_within(&files, args));
    Ok(complexity && dead_code)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match gate(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_threshold_arg;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn test_parse_threshold_arg_reads_value_after_flag() {
        let args = argv(&["quality-gate", "--complexity-threshold", "7"]);
        assert_eq!(parse_threshold_arg(&args, "--complexity-threshold", 10), 7);
        let args = argv(&["quality-gate", "--complexity-threshold", "42"]);
        assert_eq!(parse_threshold_arg(&args, "--complexity-threshold", 10), 42);
    }

    #[test]
    fn test_parse_threshold_arg_absent_flag_uses_default() {
        let args = argv(&["quality-gate", "--cognitive-threshold", "3"]);
        assert_eq!(parse_threshold_arg(&args, "--complexity-threshold", 10), 10);
        assert_eq!(parse_threshold_arg(&args, "--complexity-threshold", 25), 25);
    }

    #[test]
    fn test_parse_threshold_arg_flag_as_last_arg_uses_default() {
        let args = argv(&["quality-gate", "--dead-code-threshold"]);
        assert_eq!(parse_threshold_arg(&args, "--dead-code-threshold", 5), 5);
        let args = argv(&["quality-gate", "--x", "--dead-code-threshold"]);
        assert_eq!(parse_threshold_arg(&args, "--dead-code-threshold", 6), 6);
    }

    #[test]
    fn test_parse_threshold_arg_u32_max_parses_and_one_over_falls_back() {
        let at_max = argv(&["quality-gate", "--x", "4294967295"]);
        assert_eq!(parse_threshold_arg(&at_max, "--x", 1), u32::MAX);
        let one_over = argv(&["quality-gate", "--x", "4294967296"]);
        assert_eq!(parse_threshold_arg(&one_over, "--x", 1), 1);
        let one_over_default = argv(&["quality-gate", "--x", "4294967296"]);
        assert_eq!(parse_threshold_arg(&one_over_default, "--x", 2), 2);
    }

    #[test]
    fn test_parse_threshold_arg_non_numeric_and_negative_use_default() {
        let word = argv(&["quality-gate", "--x", "abc"]);
        assert_eq!(parse_threshold_arg(&word, "--x", 9), 9);
        let negative = argv(&["quality-gate", "--x", "-1"]);
        assert_eq!(parse_threshold_arg(&negative, "--x", 11), 11);
    }

    #[test]
    fn test_parse_threshold_arg_first_occurrence_wins() {
        let args = argv(&["quality-gate", "--x", "3", "--x", "8"]);
        assert_eq!(parse_threshold_arg(&args, "--x", 1), 3);
        let args = argv(&["quality-gate", "--x", "5", "--x", "6"]);
        assert_eq!(parse_threshold_arg(&args, "--x", 1), 5);
    }
}
