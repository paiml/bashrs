#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity

//! #741: the install page names only assets releases publish, and the MSRV
//! the workspace declares.

use std::fs;
use std::path::Path;

fn install_page() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("book/src/getting-started/installation.md");
    fs::read_to_string(&path).unwrap()
}

#[test]
fn test_install_page_names_real_assets() {
    let page = install_page();

    // Releases publish .tar.gz assets (v7.5.0), not a .deb
    assert!(
        page.contains("x86_64-unknown-linux-musl.tar.gz"),
        "install page must name the release tarball"
    );
    assert!(
        !page.contains(".deb"),
        "install page must not name a .deb that is not published"
    );
}

#[test]
fn test_install_page_states_workspace_msrv() {
    let page = install_page();
    let declared = env!("CARGO_PKG_RUST_VERSION");

    // Every Rust version that the page names is the declared one (#1412)
    let stated: Vec<&str> = page
        .split("Rust ")
        .skip(1)
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .filter_map(|rest| rest.split(|c: char| c != '.' && !c.is_ascii_digit()).next())
        .map(|version| version.trim_end_matches('.'))
        .collect();
    assert!(
        !stated.is_empty(),
        "install page must state the workspace MSRV"
    );
    assert!(
        stated.iter().all(|version| *version == declared),
        "install page states {stated:?}, and Cargo.toml declares {declared}"
    );
}
