//! Code generators for Makefile AST
//!
//! Generates purified Makefiles from AST.
//!
//! This module implements the code generation phase of the purification pipeline:
//! Parse → AST → Analyze → Purify → **Generate** → Purified Makefile
//!
//! ## Design Principles
//!
//! 1. **Correctness**: Generated Makefiles must be syntactically valid
//! 2. **Determinism**: Same AST always produces same output
//! 3. **POSIX Compliance**: Generated output passes shellcheck
//! 4. **Readability**: Output is human-readable and maintainable
//!
//! ## Key Features
//!
//! - Variable generation with all 5 flavors (`:=`, `=`, `?=`, `+=`, `!=`)
//! - Target generation with tab-indented recipes (REQUIRED by Make)
//! - Comment preservation
//! - .PHONY target support
//! - Pattern rule support
//! - Conditional block support

use super::ast::*;
use super::lost_lines::{goes_on, is_whole, recipe_on_the_line, recipes_are_scripts};

/// Options for controlling Makefile generation
///
/// These options allow users to customize the output format while maintaining
/// correctness and determinism.
///
/// ## Added in v6.34.0 (Dogfooding Follow-up)
///
/// See: docs/dogfooding/makefile-purification.md
#[derive(Debug, Clone, Default)]
pub struct MakefileGeneratorOptions {
    /// Preserve formatting (keep blank lines, multi-line format)
    pub preserve_formatting: bool,

    /// Maximum line length (None = unlimited)
    pub max_line_length: Option<usize>,

    /// Skip blank line removal transformation
    pub skip_blank_line_removal: bool,

    /// Skip multi-line consolidation transformation
    pub skip_consolidation: bool,
}

/// Generate a purified Makefile from an AST
///
/// This function emits a complete Makefile from a parsed and purified AST.
///
/// # Examples
///
/// ```ignore
/// use bashrs::make_parser::{MakeAst, MakeItem, MakeMetadata, VarFlavor, Span, generate_purified_makefile};
///
/// let ast = MakeAst {
///     items: vec![
///         MakeItem::Variable {
///             name: "CC".to_string(),
///             value: "gcc".to_string(),
///             flavor: VarFlavor::Simple,
///             span: Span::dummy(),
///         }
///     ],
///     metadata: MakeMetadata::new(),
/// };
///
/// let output = generate_purified_makefile(&ast);
/// assert_eq!(output.trim(), "CC := gcc");
/// ```
pub fn generate_purified_makefile(ast: &MakeAst) -> String {
    generate_purified_makefile_with_options(ast, &MakefileGeneratorOptions::default())
}

/// Generate a purified Makefile from an AST with custom formatting options
///
/// This function provides fine-grained control over the output format while
/// maintaining correctness and determinism.
///
/// ## Options
///
/// - `preserve_formatting`: Keep blank lines and multi-line format (combines skip flags)
/// - `max_line_length`: Break lines longer than this (None = unlimited)
/// - `skip_blank_line_removal`: Keep blank lines between sections
/// - `skip_consolidation`: Keep multi-line format (no single-line if/then/else)
///
/// ## Added in v6.34.0 (Dogfooding Follow-up)
///
/// See: docs/dogfooding/makefile-purification.md
///
/// # Examples
///
/// ```ignore
/// use bashrs::make_parser::{MakeAst, MakefileGeneratorOptions, generate_purified_makefile_with_options};
///
/// let ast = parse_makefile("...")?;
/// let options = MakefileGeneratorOptions {
///     preserve_formatting: true,
///     max_line_length: Some(120),
///     ..Default::default()
/// };
///
/// let output = generate_purified_makefile_with_options(&ast, &options);
/// ```
pub fn generate_purified_makefile_with_options(
    ast: &MakeAst,
    options: &MakefileGeneratorOptions,
) -> String {
    let mut output = String::new();
    let mut prev_was_comment = false;

    for (idx, item) in ast.items.iter().enumerate() {
        let item_output = generate_item(item, options);

        // Handle blank line preservation
        let should_add_blank_line =
            should_preserve_blank_line(item, idx > 0, prev_was_comment, options);

        if should_add_blank_line && idx > 0 {
            output.push('\n'); // Add blank line before item
        }

        output.push_str(&item_output);
        output.push('\n');

        prev_was_comment = matches!(item, MakeItem::Comment { .. });
    }

    // At the end, because `SHELL` and `.ONESHELL` count for all recipes
    match options.max_line_length {
        Some(max_length) => apply_line_length_limit(&output, max_length) + "\n",
        None => output,
    }
}

/// Determine if a blank line should be preserved before this item
fn should_preserve_blank_line(
    item: &MakeItem,
    has_prev: bool,
    prev_was_comment: bool,
    options: &MakefileGeneratorOptions,
) -> bool {
    if !has_prev {
        return false;
    }

    // If preserve_formatting is on, preserve blank lines before major sections
    if options.preserve_formatting || options.skip_blank_line_removal {
        match item {
            MakeItem::Comment { .. } if !prev_was_comment => true,
            MakeItem::Target { .. } => true,
            _ => false,
        }
    } else {
        false
    }
}

/// Apply line length limit to output
///
/// Breaks long lines at reasonable boundaries (spaces, semicolons).
fn apply_line_length_limit(text: &str, max_length: usize) -> String {
    let whole_recipes = recipes_are_scripts(text);
    let is_a_command = |line: &str| line.starts_with('\t') || recipe_on_the_line(line).is_some();
    let mut prefix = String::new();
    let mut in_command = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        let is_cmd = is_a_command(line) || in_command;
        let out = if line.len() <= max_length || (whole_recipes && is_cmd) {
            line.to_string()
        } else {
            break_line(&prefix, line, max_length)
        };
        if goes_on(line) {
            in_command = is_cmd;
            let piece = if prefix.is_empty() {
                line.trim_start_matches('\t')
            } else {
                line.strip_prefix('\t').unwrap_or(line)
            };
            prefix.push_str(piece);
            prefix.push('\n');
        } else {
            in_command = false;
            prefix.clear();
        }
        lines.push(out);
    }
    lines.join("\n").trim_end_matches('\n').to_string()
}

/// Splits a line at blanks, but not in a quoted text, `$(…)`, or `${…}`.
fn break_line(prefix: &str, line: &str, max_length: usize) -> String {
    let content = line.trim_start_matches('\t');
    let indent = line.strip_suffix(content).unwrap_or_default();
    let mut lines = Vec::new();
    let mut current = indent.to_string();
    for word in words_outside_quotes(prefix, content) {
        if current == indent {
            current.push_str(word);
        } else if current.len() + 1 + word.len() > max_length {
            lines.push(format!("{current} \\"));
            current = format!("{indent} {word}");
        } else {
            current = format!("{current} {word}");
        }
    }
    lines.push(current);
    lines.join("\n")
}

/// Generate text for a single MakeItem
fn generate_item(item: &MakeItem, options: &MakefileGeneratorOptions) -> String {
    match item {
        MakeItem::Variable {
            name,
            value,
            flavor,
            ..
        } => generate_variable(name, value, flavor),

        MakeItem::Target {
            name,
            prerequisites,
            recipe,
            phony,
            recipe_metadata,
            ..
        } => generate_target(
            name,
            prerequisites,
            recipe,
            *phony,
            recipe_metadata.as_ref(),
            options,
        ),

        MakeItem::PatternRule {
            target_pattern,
            prereq_patterns,
            recipe,
            recipe_metadata,
            ..
        } => generate_pattern_rule(
            target_pattern,
            prereq_patterns,
            recipe,
            recipe_metadata.as_ref(),
            options,
        ),

        MakeItem::Conditional {
            condition,
            then_items,
            else_items,
            ..
        } => generate_conditional(condition, then_items, else_items.as_deref(), options),

        MakeItem::Include { path, optional, .. } => generate_include(path, *optional),

        MakeItem::Comment { text, .. } => generate_comment(text),

        MakeItem::FunctionCall { name, args, .. } => {
            // Function calls are typically embedded in variables, not standalone
            // But if we encounter one, generate it
            format!("$({} {})", name, args.join(","))
        }
    }
}

/// Generate a variable assignment
///
/// # Examples
///
/// ```ignore
/// # use bashrs::make_parser::ast::VarFlavor;
/// # use bashrs::make_parser::generators::generate_variable;
/// assert_eq!(generate_variable("CC", "gcc", &VarFlavor::Simple), "CC := gcc");
/// assert_eq!(generate_variable("VAR", "val", &VarFlavor::Recursive), "VAR = val");
/// ```
fn generate_variable(name: &str, value: &str, flavor: &VarFlavor) -> String {
    format!("{} {} {}", name, flavor, value)
}

/// Generate a target with prerequisites and recipe
///
/// # Arguments
///
/// * `name` - Target name
/// * `prerequisites` - List of prerequisites
/// * `recipe` - List of recipe lines (will be tab-indented)
/// * `phony` - Whether this target should be marked as .PHONY
/// * `recipe_metadata` - Optional metadata about line continuations
/// * `options` - Generator options (for preserve_formatting, skip_consolidation)
///
/// # Examples
///
/// ```ignore
/// # use bashrs::make_parser::generators::generate_target;
/// let options = MakefileGeneratorOptions::default();
/// let output = generate_target("build", &vec!["main.c".to_string()], &vec!["gcc -o build main.c".to_string()], false, None, &options);
/// assert!(output.contains("build: main.c"));
/// assert!(output.contains("\tgcc -o build main.c"));
/// ```
fn generate_target(
    name: &str,
    prerequisites: &[String],
    recipe: &[String],
    phony: bool,
    recipe_metadata: Option<&RecipeMetadata>,
    options: &MakefileGeneratorOptions,
) -> String {
    let mut output = String::new();

    // Add .PHONY declaration if needed
    if phony {
        output.push_str(&format!(".PHONY: {}\n", name));
    }

    // Generate target line
    output.push_str(name);
    output.push(':');

    if !prerequisites.is_empty() {
        output.push(' ');
        output.push_str(&prerequisites.join(" "));
    }

    output.push('\n');

    // Generate recipe lines
    // If preserve_formatting or skip_consolidation is set AND we have metadata,
    // reconstruct the original line breaks with backslash continuations
    let keep_breaks = options.preserve_formatting || options.skip_consolidation;
    for (index, line) in recipe.iter().enumerate() {
        match recipe_metadata {
            // The breaks are those of the first line
            Some(metadata) if keep_breaks && index == 0 => {
                output.push_str(&reconstruct_recipe_line_with_breaks(line, metadata));
            }
            // MUST use tabs
            _ => output.push_str(&format!("\t{line}\n")),
        }
    }

    // Remove trailing newline (will be added by generate_item)
    output.pop();

    output
}

/// The parts of a line between the places where a split changes nothing: at one blank between two words that is not in
/// quotes, in `$(…)`, in `${…}`, or in a comment.
fn words_outside_quotes<'a>(prefix: &str, line: &'a str) -> Vec<&'a str> {
    let mut words = Vec::new();
    let mut start = 0;
    // Not at the blanks at the ends of the line.
    let first = line.len() - line.trim_start().len();
    let last = line.trim_end().len();
    let blanks = line.match_indices(' ').map(|(at, _)| at);
    for at in blanks.filter(|at| (first..last).contains(at)) {
        let word = line.get(start..at).unwrap_or_default();
        let next = line.get(at + 1..).unwrap_or_default();
        let more_blanks =
            word.ends_with(char::is_whitespace) || next.starts_with(char::is_whitespace);
        // Make finds the `@` of `all: ; @echo` only next to the `;`.
        if !more_blanks && !word.ends_with(['\\', ';']) {
            let whole = if prefix.is_empty() {
                is_whole(word)
            } else {
                let so_far = line.get(..at).unwrap_or_default();
                is_whole(&format!("{prefix}{so_far}"))
            };
            if whole {
                words.push(word);
                start = at + 1;
            }
        }
    }
    words.push(line.get(start..).unwrap_or_default());
    words
}

/// Reconstruct a recipe line with backslash continuations based on metadata
///
/// Takes a consolidated single-line recipe and metadata about where line breaks
/// occurred, and reconstructs the original multi-line format with backslashes.
fn reconstruct_recipe_line_with_breaks(line: &str, metadata: &RecipeMetadata) -> String {
    if metadata.line_breaks.is_empty() {
        // No breaks, return as single line with tab
        return format!("\t{}\n", line);
    }

    let mut output = String::new();
    output.push('\t'); // Start with tab

    let line_bytes = line.as_bytes();
    let mut last_pos = 0;

    for (break_pos, original_indent) in &metadata.line_breaks {
        // Add text up to break position
        if *break_pos <= line.len() {
            // Add text up to break, trimming any trailing space
            let text_segment = &line[last_pos..*break_pos];
            let trimmed_segment = text_segment.trim_end();
            output.push_str(trimmed_segment);
            output.push_str(" \\");
            output.push('\n');
            output.push_str(original_indent);

            // Move past the break position and skip the consolidation space
            last_pos = *break_pos;
            if last_pos < line_bytes.len() && line_bytes[last_pos] == b' ' {
                last_pos += 1; // Skip the space we added during consolidation
            }
        }
    }

    // Add remaining text
    if last_pos < line.len() {
        output.push_str(&line[last_pos..]);
    }
    output.push('\n');

    output
}

/// Generate a pattern rule
fn generate_pattern_rule(
    target_pattern: &str,
    prereq_patterns: &[String],
    recipe: &[String],
    recipe_metadata: Option<&RecipeMetadata>,
    options: &MakefileGeneratorOptions,
) -> String {
    generate_target(
        target_pattern,
        prereq_patterns,
        recipe,
        false,
        recipe_metadata,
        options,
    )
}

/// Generate a conditional block
fn generate_conditional(
    condition: &MakeCondition,
    then_items: &[MakeItem],
    else_items: Option<&[MakeItem]>,
    options: &MakefileGeneratorOptions,
) -> String {
    let mut output = String::new();

    // Generate condition
    match condition {
        MakeCondition::IfEq(left, right) => {
            output.push_str(&format!("ifeq ({},{})\n", left, right));
        }
        MakeCondition::IfNeq(left, right) => {
            output.push_str(&format!("ifneq ({},{})\n", left, right));
        }
        MakeCondition::IfDef(var) => {
            output.push_str(&format!("ifdef {}\n", var));
        }
        MakeCondition::IfNdef(var) => {
            output.push_str(&format!("ifndef {}\n", var));
        }
    }

    // Generate then branch
    for item in then_items {
        output.push_str(&generate_item(item, options));
        output.push('\n');
    }

    // Generate else branch if present
    if let Some(else_items) = else_items {
        output.push_str("else\n");
        for item in else_items {
            output.push_str(&generate_item(item, options));
            output.push('\n');
        }
    }

    // Close conditional
    output.push_str("endif");

    output
}

/// Generate an include directive
fn generate_include(path: &str, optional: bool) -> String {
    if optional {
        format!("-include {}", path)
    } else {
        format!("include {}", path)
    }
}

/// Generate a comment
fn generate_comment(text: &str) -> String {
    format!("# {}", text)
}

#[cfg(test)]
#[path = "generators_tests_span.rs"]
mod tests_extracted;
