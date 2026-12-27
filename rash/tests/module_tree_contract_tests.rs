//! Every `.rs` file of a crate is one that the compiler can reach (#1384).
//!
//! `mod name;`, `#[path = "…"]` and `include!("…")` are followed from the root of each target. A
//! file that none of them names is built by nobody, so its tests never run and nobody notices.
//! What a `cfg` leaves out counts as reached: some build has it.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Item, ItemMod};

/// `a/./b/../c` is `a/c`.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn folder_of(file: &Path) -> &Path {
    file.parent().expect("a file is in a folder")
}

/// The text of `#[path = "…"]`.
fn path_attribute(item: &ItemMod) -> Option<String> {
    item.attrs.iter().find_map(|attr| match &attr.meta {
        syn::Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) => Some(text.value()),
            _ => None,
        },
        _ => None,
    })
}

/// The files that `include!("…")` names, wherever in the file it stands.
fn included(text: &str) -> Vec<String> {
    let lines = text.lines().map(str::trim_start);
    let code: String = lines
        .filter(|line| !line.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let quoted = |rest: &str| {
        let name = rest.trim_start().strip_prefix('"')?;
        Some(name.split('"').next()?.to_string())
    };
    code.split("include!(").skip(1).filter_map(quoted).collect()
}

#[derive(Default)]
struct Tree {
    reached: BTreeSet<PathBuf>,
    problems: Vec<String>,
}

impl Tree {
    /// Follow `file`. The files of its `mod name;` are in `below`.
    fn follow(&mut self, file: &Path, below: &Path) {
        let file = normal(file);
        if !self.reached.insert(file.clone()) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            self.problems.push(format!("{} is missing", file.display()));
            return;
        };
        for name in included(&text) {
            let fragment = folder_of(&file).join(name);
            if fragment.extension().is_some_and(|end| end == "rs") {
                self.follow(&fragment, below);
            }
        }
        match syn::parse_file(&text) {
            Ok(parsed) => self.items(&parsed.items, folder_of(&file), below),
            Err(error) => {
                let problem = format!("{} does not parse: {error}", file.display());
                self.problems.push(problem);
            }
        }
    }

    /// `beside` is the folder of a `#[path]`.
    fn items(&mut self, items: &[Item], beside: &Path, below: &Path) {
        for item in items {
            if let Item::Mod(module) = item {
                self.module(module, beside, below);
            }
        }
    }

    fn module(&mut self, module: &ItemMod, beside: &Path, below: &Path) {
        let name = module.ident.unraw().to_string();
        let given = path_attribute(module);
        if let Some((_, items)) = &module.content {
            let inner = below.join(given.unwrap_or(name));
            self.items(items, &inner, &inner);
        } else if let Some(given) = given {
            let file = normal(&beside.join(given));
            self.follow(&file, folder_of(&file));
        } else {
            let folder = below.join(&name);
            let file = below.join(format!("{name}.rs"));
            let file = if file.is_file() {
                file
            } else {
                folder.join("mod.rs")
            };
            self.follow(&file, &folder);
        }
    }
}

fn rust_files(folder: &Path, out: &mut BTreeSet<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|end| end == "rs") {
            out.insert(path);
        }
    }
}

/// `src/lib.rs`, `src/main.rs`, and every file or `main.rs` of `src/bin` and `tests`.
fn roots(of_crate: &Path) -> Vec<PathBuf> {
    let mut roots = vec![of_crate.join("src/lib.rs"), of_crate.join("src/main.rs")];
    for folder in ["src/bin", "tests"] {
        let entries = std::fs::read_dir(of_crate.join(folder));
        for entry in entries.into_iter().flatten().flatten() {
            let path = entry.path();
            match path.is_dir() {
                true => roots.push(path.join("main.rs")),
                false if path.extension().is_some_and(|end| end == "rs") => roots.push(path),
                false => {}
            }
        }
    }
    roots.retain(|root| root.is_file());
    roots
}

/// The files of a crate that no module holds, and what could not be followed.
fn loose_files(of_crate: &Path) -> Vec<String> {
    let mut tree = Tree::default();
    for root in roots(of_crate) {
        tree.follow(&root, folder_of(&root));
    }
    let mut files = BTreeSet::new();
    rust_files(&of_crate.join("src"), &mut files);
    rust_files(&of_crate.join("tests"), &mut files);
    let loose = files.difference(&tree.reached);
    let mut out = tree.problems;
    out.extend(loose.map(|file| format!("{} is in no module", file.display())));
    out
}

#[test]
fn test_1384_every_source_file_is_in_a_module() {
    let repository = normal(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    // The crate of the root folder has no tests; the programs in its `tests` are input.
    let crates = [
        "rash",
        "rash-runtime",
        "rash-mcp",
        "bashrs-oracle",
        "bashrs-wasm",
        "bashrs-showcase",
    ];
    let mut loose = Vec::new();
    for name in crates {
        let folder = normal(&repository.join(name));
        assert!(!roots(&folder).is_empty(), "{name} has no root");
        loose.extend(loose_files(&folder));
    }
    assert!(
        loose.is_empty(),
        "{} file(s) that no build reads. Name each in a `mod`, or delete it:\n{}",
        loose.len(),
        loose.join("\n")
    );
}

/// A crate in a temporary folder.
fn crate_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    for (name, text) in files {
        let file = folder.path().join(name);
        std::fs::create_dir_all(folder_of(&file)).expect("a folder");
        std::fs::write(file, text).expect("a file");
    }
    folder
}

fn loose_in(files: &[(&str, &str)]) -> Vec<String> {
    let folder = crate_with(files);
    let prefix = format!("{}/", normal(folder.path()).display());
    let loose = loose_files(&normal(folder.path()));
    loose.iter().map(|line| line.replace(&prefix, "")).collect()
}

#[test]
fn test_1384_a_loose_file_is_found() {
    let lib = "// mod gone;\nmod a;\n";
    let files = [
        ("src/lib.rs", lib),
        ("src/a.rs", ""),
        ("src/gone.rs", ""),
        ("tests/helpers/loose.rs", ""),
    ];
    let expected = [
        "src/gone.rs is in no module",
        "tests/helpers/loose.rs is in no module",
    ];
    assert_eq!(loose_in(&files), expected);
    let missing = loose_in(&[("src/lib.rs", "mod nowhere;")]);
    assert_eq!(missing, ["src/nowhere/mod.rs is missing"]);
    let broken = loose_in(&[("src/lib.rs", "mod {")]);
    assert!(broken[0].starts_with("src/lib.rs does not parse"));
}

#[test]
fn test_1384_every_way_to_name_a_file_is_followed() {
    let lib = "mod a;\nmod r#loop;\nmod b { mod c; #[path = \"d_file.rs\"] mod d; }\n\
               #[path = \"far/e.rs\"] mod e;\ninclude!(\"part.rs\");\n#[cfg(kani)] mod k;\n";
    let files = [
        ("src/lib.rs", lib),
        ("src/loop.rs", ""),
        ("src/a.rs", "mod inner; #[path = \"beside_a.rs\"] mod x;"),
        ("src/a/inner.rs", ""),
        ("src/beside_a.rs", ""),
        ("src/b/c.rs", ""),
        ("src/b/d_file.rs", ""),
        ("src/far/e.rs", "mod f;"),
        ("src/far/f/mod.rs", "mod g;"),
        ("src/far/f/g.rs", ""),
        ("src/part.rs", "fn f() { include!(\"deep/part.rs\") }"),
        ("src/deep/part.rs", ""),
        ("src/k.rs", ""),
        ("src/bin/tool.rs", ""),
        ("src/bin/big/main.rs", "mod own;"),
        ("src/bin/big/own.rs", ""),
        ("tests/one.rs", "mod common;"),
        ("tests/common/mod.rs", ""),
    ];
    assert_eq!(loose_in(&files), Vec::<String>::new());
}
