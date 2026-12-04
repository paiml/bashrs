//! #721 (master #595): `make mutants-quick` must hand cargo-mutants a diff file.
//! `--in-diff` takes a file, not a git range; the recipe's `|| true` hides the error.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

/// The body lines of the `mutants-quick` recipe.
fn mutants_quick_recipe(makefile: &str) -> Vec<&str> {
    makefile
        .lines()
        .skip_while(|l| !l.starts_with("mutants-quick:"))
        .skip(1)
        .take_while(|l| l.starts_with('\t'))
        .collect()
}

#[test]
fn make_mutants_quick_passes_a_diff_file() {
    let mk = makefile();
    let recipe = mutants_quick_recipe(&mk).join("\n");
    assert!(!recipe.is_empty(), "mutants-quick recipe not found");
    assert!(
        recipe.contains("git diff HEAD~5..HEAD > $$d"),
        "mutants-quick must write the diff to a file first"
    );
    assert!(
        recipe.contains("--in-diff $$d"),
        "mutants-quick must pass that diff file to --in-diff"
    );
    assert!(
        !recipe.contains("--in-diff HEAD~5..HEAD"),
        "--in-diff takes a diff file, not a git range"
    );
}

#[test]
fn make_mutants_quick_fails_on_a_failed_diff_or_a_cargo_mutants_error() {
    let mk = makefile();
    let recipe = mutants_quick_recipe(&mk).join("\n");
    assert!(
        !recipe.contains("|| true"),
        "mutants-quick must not hide a failure with `|| true`"
    );
    let diff_at = recipe
        .find("git diff HEAD~5..HEAD")
        .expect("the recipe runs git diff");
    assert!(
        recipe[diff_at..].contains("exit 1"),
        "a failed git diff must exit non-zero after the diff step"
    );
    assert!(
        recipe.contains("1|4)"),
        "cargo mutants exit codes 1 (usage) and 4 (baseline tests fail) must end the recipe"
    );
}
