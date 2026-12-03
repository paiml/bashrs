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

    // Cargo.toml declares rust-version = "1.82"
    assert!(
        page.contains("Rust 1.82+"),
        "install page must state the workspace MSRV"
    );
    assert!(
        !page.contains("Rust 1.70+"),
        "install page still states the old Rust 1.70+"
    );
}
