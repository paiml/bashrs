//! #728 (master #595): `make dogfood-quick` must lint only files that exist.
//! `install.sh` is not at the repo root, and the `|| true` in the recipe hides the miss.

use std::path::Path;

fn makefile() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Makefile");
    std::fs::read_to_string(&path).expect("read Makefile at the repo root")
}

/// The body lines of the `dogfood-quick` recipe.
fn dogfood_quick_recipe(makefile: &str) -> Vec<&str> {
    makefile
        .lines()
        .skip_while(|l| !l.starts_with("dogfood-quick:"))
        .skip(1)
        .take_while(|l| l.starts_with('\t'))
        .collect()
}

#[test]
fn make_dogfood_quick_lints_only_existing_files() {
    let mk = makefile();
    let recipe = dogfood_quick_recipe(&mk);
    assert!(!recipe.is_empty(), "dogfood-quick recipe not found");

    let linted: Vec<&str> = recipe
        .iter()
        .filter_map(|l| l.split("lint ").nth(1))
        .filter_map(|rest| rest.split_whitespace().next())
        .collect();

    for file in &linted {
        let on_disk = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(file);
        assert!(
            on_disk.is_file(),
            "dogfood-quick lints {file}, which does not exist at the repo root"
        );
    }
    assert!(
        linted.contains(&"scripts/validate-book.sh"),
        "dogfood-quick must still lint scripts/validate-book.sh, got {linted:?}"
    );
}
