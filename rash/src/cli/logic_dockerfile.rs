// CLI Logic - Dockerfile Processing
//
// Dockerfile purification, analysis, and build-related helper functions.

use crate::models::{Error, Result};
use std::path::{Path, PathBuf};

// =============================================================================
// DOCKERFILE PURIFICATION LOGIC
// =============================================================================

/// Convert ADD to COPY for local files (DOCKER006)
///
/// Keep ADD for:
/// - URLs (http://, https://)
/// - Tarballs (.tar, .tar.gz, .tgz, .tar.bz2, .tar.xz) which ADD auto-extracts
pub fn convert_add_to_copy_if_local(line: &str) -> String {
    let trimmed = line.trim();

    // Skip comment lines
    if trimmed.starts_with('#') {
        return line.to_string();
    }

    // Must be an ADD directive
    if !trimmed.starts_with("ADD ") {
        return line.to_string();
    }

    // Extract the source path: the first argument after ADD that is not a --flag (#750)
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let source = match parts.iter().skip(1).find(|p| !p.starts_with("--")) {
        Some(s) => *s,
        None => return line.to_string(), // Malformed ADD directive
    };

    // Keep ADD for URLs and for tarballs (which ADD auto-extracts)
    if is_remote_or_tarball_source(source) {
        return line.to_string();
    }

    // It's a local file - convert ADD to COPY
    line.replacen("ADD ", "COPY ", 1)
}

/// Tarball suffixes that `ADD` auto-extracts (kept as `ADD`, DOCKER006).
const ADD_AUTO_EXTRACT_SUFFIXES: [&str; 6] =
    [".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tar.xz", ".tar.Z"];

/// True when an `ADD` source is a URL or an auto-extracted tarball (DOCKER006).
fn is_remote_or_tarball_source(source: &str) -> bool {
    source.starts_with("http://")
        || source.starts_with("https://")
        || ADD_AUTO_EXTRACT_SUFFIXES
            .iter()
            .any(|suffix| source.ends_with(suffix))
}

/// True when `lines[i]` is a RUN line or a line continued from one (#746).
fn in_run_instruction(lines: &[&str], i: usize) -> bool {
    let mut j = i;
    loop {
        if lines[j].trim().starts_with("RUN ") {
            return true;
        }
        if j == 0 || !lines[j - 1].trim_end().ends_with('\\') {
            return false;
        }
        j -= 1;
    }
}

/// Add --no-install-recommends flag to apt-get install commands (DOCKER005)
pub fn add_no_install_recommends(line: &str) -> String {
    let trimmed = line.trim();

    // Skip comment lines
    if trimmed.starts_with('#') {
        return line.to_string();
    }

    // Check if already has --no-install-recommends
    if line.contains("--no-install-recommends") {
        return line.to_string();
    }

    // Must contain apt-get install
    if !line.contains("apt-get install") {
        return line.to_string();
    }

    let mut result = line.to_string();

    // Replace "apt-get install -y " (with -y flag)
    result = result.replace(
        "apt-get install -y ",
        "apt-get install -y --no-install-recommends ",
    );

    // Replace remaining "apt-get install "
    if !result.contains("--no-install-recommends") {
        result = result.replace(
            "apt-get install ",
            "apt-get install --no-install-recommends ",
        );
    }

    // Handle edge case: "apt-get install" at end of line (no trailing space)
    if !result.contains("--no-install-recommends") && result.trim_end().ends_with("apt-get install")
    {
        result = result.trim_end().to_string() + " --no-install-recommends ";
    }

    result
}

/// Add cleanup commands for package managers (DOCKER003)
pub fn add_package_manager_cleanup(line: &str) -> String {
    let trimmed = line.trim();

    // Skip comment lines
    if trimmed.starts_with('#') {
        return line.to_string();
    }

    add_cleanup_to_run_group(line, line)
}

/// Cleanup command for the package manager a RUN instruction uses, or `None` when
/// there is none to add or cleanup is already present.
fn package_manager_cleanup_suffix(group_text: &str) -> Option<&'static str> {
    // Check if cleanup already present
    if group_text.contains("/var/lib/apt/lists") || group_text.contains("/var/cache/apk") {
        return None;
    }
    // Detect apt/apt-get commands
    if group_text.contains("apt-get install") || group_text.contains("apt install") {
        return Some("rm -rf /var/lib/apt/lists/*");
    }
    // Detect apk commands
    if group_text.contains("apk add") {
        return Some("rm -rf /var/cache/apk/*");
    }
    None
}

/// Append the package-manager cleanup to the last physical line of a RUN
/// instruction. `group_text` is the raw text of every line of that instruction (#745).
fn add_cleanup_to_run_group(last_line: &str, group_text: &str) -> String {
    match package_manager_cleanup_suffix(group_text) {
        Some(suffix) => format!("{} && {suffix}", last_line.trim_end()),
        None => last_line.to_string(),
    }
}

/// Pin unpinned base images to stable versions (DOCKER002)
pub fn pin_base_image_version(line: &str) -> String {
    let trimmed = line.trim();

    // Must be a FROM line
    if !trimmed.starts_with("FROM ") {
        return line.to_string();
    }

    // Parse FROM line
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let Some(image_idx) = from_image_index(&parts) else {
        return line.to_string(); // Malformed FROM line
    };
    let image_part = parts[image_idx];

    let (registry_prefix, image_with_tag) = split_registry_prefix(image_part);
    let (image_name, tag) = split_image_tag(image_with_tag);

    // Already pinned to a specific version: keep the line as-is.
    if tag.is_some() && tag != Some("latest") {
        return line.to_string();
    }

    let Some(pinned_tag) = stable_tag_for_image(image_name) else {
        return line.to_string(); // Unknown image
    };

    // Reconstruct FROM line with pinned version
    let pinned_image = match registry_prefix {
        Some(prefix) => format!("{}/{}:{}", prefix, image_name, pinned_tag),
        None => format!("{}:{}", image_name, pinned_tag),
    };

    rebuild_from_line(&parts, image_idx, &pinned_image)
}

/// Index of the image word in a FROM line: the first word after `FROM` that is not a
/// leading `--flag` (e.g. `--platform=...`), which are kept, not treated as the image.
fn from_image_index(parts: &[&str]) -> Option<usize> {
    parts
        .iter()
        .skip(1)
        .position(|p| !p.starts_with("--"))
        .map(|i| i + 1)
}

/// Split a registry prefix (`host/` with a dot or `localhost`) off the image word.
fn split_registry_prefix(image_part: &str) -> (Option<&str>, &str) {
    match image_part.find('/') {
        Some(slash_pos) => {
            let prefix_part = &image_part[..slash_pos];
            if prefix_part.contains('.') || prefix_part == "localhost" {
                (Some(prefix_part), &image_part[slash_pos + 1..])
            } else {
                (None, image_part)
            }
        }
        None => (None, image_part),
    }
}

/// Split `name:tag` into the name and an optional tag.
fn split_image_tag(image_with_tag: &str) -> (&str, Option<&str>) {
    match image_with_tag.find(':') {
        Some(colon_pos) => (
            &image_with_tag[..colon_pos],
            Some(&image_with_tag[colon_pos + 1..]),
        ),
        None => (image_with_tag, None),
    }
}

/// Stable tag for common base images (DOCKER002).
fn stable_tag_for_image(image_name: &str) -> Option<&'static str> {
    match image_name {
        "ubuntu" => Some("22.04"),
        "debian" => Some("12-slim"),
        "alpine" => Some("3.19"),
        "node" => Some("20-alpine"),
        "python" => Some("3.11-slim"),
        "rust" => Some("1.75-alpine"),
        "nginx" => Some("1.25-alpine"),
        "postgres" => Some("16-alpine"),
        "redis" => Some("7-alpine"),
        _ => None,
    }
}

/// Rebuild a FROM line: keep `--flag` words before the image and any `AS <name>` after it.
fn rebuild_from_line(parts: &[&str], image_idx: usize, pinned_image: &str) -> String {
    let flags = parts[1..image_idx].join(" ");
    let rest = parts[image_idx + 1..].join(" ");
    let mut out = String::from("FROM ");
    if !flags.is_empty() {
        out.push_str(&flags);
        out.push(' ');
    }
    out.push_str(pinned_image);
    if !rest.is_empty() {
        out.push(' ');
        out.push_str(&rest);
    }
    out
}

/// The RUN line that creates the non-root user. Alpine ships busybox `addgroup`/`adduser`,
/// not `groupadd`/`useradd`, so the final stage's image decides (#747).
fn user_creation_line(lines: &[&str]) -> &'static str {
    let final_from = lines.iter().rev().find(|l| l.trim().starts_with("FROM "));
    if final_from.is_some_and(|l| l.contains("alpine")) {
        "RUN addgroup -S appuser && adduser -S -G appuser appuser"
    } else {
        "RUN groupadd -r appuser && useradd -r -g appuser appuser"
    }
}

/// The alias from `FROM image AS name`, lowercased (#748).
fn stage_alias(line: &str) -> Option<String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    let as_idx = parts.iter().position(|p| p.eq_ignore_ascii_case("AS"))?;
    parts.get(as_idx + 1).map(|s| s.to_ascii_lowercase())
}

/// True when a FROM's image is an earlier stage's alias, not a registry image (#748).
fn names_earlier_stage(line: &str, stages: &[String]) -> bool {
    let image = line
        .split_whitespace()
        .skip(1)
        .find(|p| !p.starts_with("--"));
    image.is_some_and(|img| stages.contains(&img.to_ascii_lowercase()))
}

/// Purify a Dockerfile source (pure function - no I/O)
///
/// Applies the following transformations:
/// - DOCKER002: Pin unpinned base images to stable versions
/// - DOCKER003: Add package manager cleanup
/// - DOCKER005: Add --no-install-recommends to apt-get
/// - DOCKER006: Convert ADD to COPY for local files
/// - Add non-root USER directive before CMD/ENTRYPOINT
pub fn purify_dockerfile_source(source: &str, skip_user: bool) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut purified = Vec::new();
    let mut stages: Vec<String> = Vec::new();

    // Check if USER directive already exists
    let has_user = lines.iter().any(|line| line.trim().starts_with("USER "));
    let is_scratch = lines
        .iter()
        .any(|line| line.trim().starts_with("FROM scratch"));
    let insert_user = !skip_user && !has_user && !is_scratch;

    // Find CMD/ENTRYPOINT position
    let cmd_pos = lines.iter().position(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("CMD ") || trimmed.starts_with("ENTRYPOINT ")
    });

    // Raw text of a RUN instruction whose lines are still open (#745).
    let mut run_group: Option<String> = None;

    // Build purified Dockerfile
    for i in 0..lines.len() {
        // Add a non-root USER before CMD/ENTRYPOINT
        if insert_user && Some(i) == cmd_pos {
            purified.extend(non_root_user_lines(&lines));
        }

        let processed_line = purify_dockerfile_line(&lines, i, &mut stages, &mut run_group);
        purified.push(processed_line);
    }

    purified.join("\n")
}

/// The non-root user block inserted before CMD/ENTRYPOINT.
fn non_root_user_lines(lines: &[&str]) -> [String; 5] {
    [
        String::new(),
        "# Security: Run as non-root user".to_string(),
        user_creation_line(lines).to_string(),
        "USER appuser".to_string(),
        String::new(),
    ]
}

/// Applies the per-line DOCKER rules to `lines[i]`. `stages` and `run_group` carry
/// state between lines: earlier stage aliases and a RUN whose lines are still open.
fn purify_dockerfile_line(
    lines: &[&str],
    i: usize,
    stages: &mut Vec<String>,
    run_group: &mut Option<String>,
) -> String {
    let line = lines[i];
    // DOCKER002: Pin unpinned base images; a FROM naming an earlier stage is a reference (#748)
    let mut processed_line =
        if line.trim().starts_with("FROM ") && !names_earlier_stage(line, stages) {
            pin_base_image_version(line)
        } else {
            line.to_string()
        };
    if let Some(alias) = stage_alias(line) {
        stages.push(alias);
    }

    // DOCKER006: Convert ADD to COPY for local files
    if line.trim().starts_with("ADD ") {
        processed_line = convert_add_to_copy_if_local(&processed_line);
    }

    // DOCKER005: Add --no-install-recommends to apt-get install, on the RUN line or on
    // a continuation line of it (#746)
    if in_run_instruction(lines, i) && processed_line.contains("apt-get install") {
        processed_line = add_no_install_recommends(&processed_line);
    }

    // DOCKER003: Add apt/apk cleanup. A RUN continued with a backslash gets it after
    // its last physical line, never after a backslash (#745).
    if line.trim().starts_with("RUN ") || run_group.is_some() {
        let group = run_group.get_or_insert_with(String::new);
        group.push_str(line);
        group.push('\n');
        if !line.trim_end().ends_with('\\') {
            let text = run_group.take().unwrap_or_default();
            processed_line = add_cleanup_to_run_group(&processed_line, &text);
        }
    }

    processed_line
}

/// Check if Dockerfile has USER directive
pub fn dockerfile_has_user_directive(source: &str) -> bool {
    source.lines().any(|line| line.trim().starts_with("USER "))
}

/// Check if Dockerfile uses scratch base
pub fn dockerfile_is_scratch(source: &str) -> bool {
    source
        .lines()
        .any(|line| line.trim().starts_with("FROM scratch"))
}

/// Find CMD or ENTRYPOINT line number (0-indexed)
pub fn dockerfile_find_cmd_line(source: &str) -> Option<usize> {
    source.lines().position(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("CMD ") || trimmed.starts_with("ENTRYPOINT ")
    })
}

/// Find devcontainer.json in standard locations
pub fn find_devcontainer_json(path: &Path) -> Result<PathBuf> {
    // If path is a file, use it directly
    if path.is_file() {
        return Ok(path.to_path_buf());
    }

    // Search standard locations
    let candidates = [
        path.join(".devcontainer/devcontainer.json"),
        path.join(".devcontainer.json"),
    ];

    if let Some(found) = candidates.iter().find(|c| c.exists()) {
        return Ok(found.clone());
    }

    // Check for .devcontainer/<folder>/devcontainer.json
    if let Some(found) = find_devcontainer_in_subdirs(path) {
        return Ok(found);
    }

    Err(Error::Validation(format!(
        "No devcontainer.json found in {}. Expected locations:\n  \
         - .devcontainer/devcontainer.json\n  \
         - .devcontainer.json\n  \
         - .devcontainer/<folder>/devcontainer.json",
        path.display()
    )))
}

/// Search .devcontainer subdirectories for devcontainer.json
fn find_devcontainer_in_subdirs(path: &Path) -> Option<PathBuf> {
    let devcontainer_dir = path.join(".devcontainer");
    let entries = std::fs::read_dir(&devcontainer_dir).ok()?;
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.path().join("devcontainer.json"))
        .find(|c| c.exists())
}

/// Parse custom size limit from string (e.g., "2GB", "500MB")
pub fn parse_size_limit(s: &str) -> Option<u64> {
    let s = s.to_uppercase();
    if s.ends_with("GB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000_000_000.0) as u64)
    } else if s.ends_with("MB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000_000.0) as u64)
    } else if s.ends_with("KB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000.0) as u64)
    } else {
        s.parse::<u64>().ok()
    }
}

/// Estimate build time based on layer complexity
pub fn estimate_build_time_seconds(
    layer_count: usize,
    total_size: u64,
    has_apt: bool,
    has_pip: bool,
    has_npm: bool,
) -> u64 {
    let mut total_seconds = 0u64;

    // Base time for each layer
    total_seconds += layer_count as u64;

    // Add time based on size (1 second per 100MB)
    total_seconds += total_size / 100_000_000;

    // Add extra time for known slow operations
    if has_apt {
        total_seconds += 10;
    }
    if has_pip {
        total_seconds += 5;
    }
    if has_npm {
        total_seconds += 5;
    }

    total_seconds
}

/// Format build time as human-readable string
pub fn format_build_time(seconds: u64) -> String {
    if seconds < 60 {
        format!("~{}s", seconds)
    } else {
        format!("~{}m {}s", seconds / 60, seconds % 60)
    }
}

/// Parse size string like "10GB" or "500MB" into bytes
pub fn parse_size_string(s: &str) -> Option<u64> {
    let s = s.trim().to_uppercase();
    if s.ends_with("GB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000_000_000.0) as u64)
    } else if s.ends_with("MB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000_000.0) as u64)
    } else if s.ends_with("KB") {
        s[..s.len() - 2]
            .trim()
            .parse::<f64>()
            .ok()
            .map(|n| (n * 1_000.0) as u64)
    } else if s.ends_with('B') {
        s[..s.len() - 1].trim().parse::<u64>().ok()
    } else {
        // Try parsing as raw bytes
        s.parse::<u64>().ok()
    }
}

/// Format build time estimate from layer data (pure function)
pub fn format_build_time_estimate(
    layer_count: usize,
    total_size_bytes: u64,
    has_apt: bool,
    has_pip: bool,
    has_npm: bool,
) -> String {
    let seconds =
        estimate_build_time_seconds(layer_count, total_size_bytes, has_apt, has_pip, has_npm);
    if seconds < 60 {
        format!("~{}s", seconds)
    } else {
        format!("~{}m {}s", seconds / 60, seconds % 60)
    }
}

/// Check if size exceeds limit
pub fn size_exceeds_limit(size_bytes: u64, limit_bytes: u64) -> bool {
    size_bytes > limit_bytes
}

/// Calculate size percentage of limit
pub fn size_percentage_of_limit(size_bytes: u64, limit_bytes: u64) -> f64 {
    if limit_bytes == 0 {
        100.0
    } else {
        (size_bytes as f64 / limit_bytes as f64) * 100.0
    }
}

/// Determine if layer contains slow operation
pub fn layer_has_slow_operation(content: &str) -> (bool, bool, bool) {
    let lower = content.to_lowercase();
    (
        lower.contains("apt-get install") || lower.contains("apt install"),
        lower.contains("pip install") || lower.contains("pip3 install"),
        lower.contains("npm install") || lower.contains("yarn install"),
    )
}

/// Format size comparison for display
pub fn format_size_comparison(actual_bytes: u64, limit_bytes: u64) -> String {
    let actual_gb = actual_bytes as f64 / 1_000_000_000.0;
    let limit_gb = limit_bytes as f64 / 1_000_000_000.0;
    let percentage = size_percentage_of_limit(actual_bytes, limit_bytes);

    if actual_bytes > limit_bytes {
        format!("✗ EXCEEDS LIMIT: {:.2}GB > {:.0}GB", actual_gb, limit_gb)
    } else {
        format!(
            "✓ Within limit: {:.2}GB / {:.0}GB ({:.0}%)",
            actual_gb, limit_gb, percentage
        )
    }
}

#[cfg(test)]
#[path = "logic_dockerfile_tests_convert_add.rs"]
mod tests_extracted;
