//! `bashrs showcase`: the browser page of `purify` (#1361).
//!
//! The page is the crate `bashrs-showcase`. `make showcase-bundle` builds it into
//! `rash/assets/showcase`, and this module writes those files or serves them.

mod serve;

use crate::models::{Error, Result};
use provable_contracts_macros::contract;
use std::io::Read;
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;

/// Only the `index.html` of the showcase has this line.
const MARK: &str = "<meta name=\"generator\" content=\"bashrs showcase\">";

struct Page {
    name: &'static str,
    mime: &'static str,
    gzipped: &'static [u8],
}

macro_rules! page {
    ($name:literal, $mime:literal) => {
        Page {
            name: $name,
            mime: $mime,
            gzipped: include_bytes!(concat!("../../../assets/showcase/", $name, ".gz")),
        }
    };
}

/// `index.html` is first: a write that stops early leaves a folder that the next
/// one still knows as its own.
const PAGES: [Page; 4] = [
    page!("index.html", "text/html; charset=utf-8"),
    page!("boot.js", "text/javascript; charset=utf-8"),
    page!("bashrs_showcase.js", "text/javascript; charset=utf-8"),
    page!("bashrs_showcase_bg.wasm", "application/wasm"),
];

impl Page {
    fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(self.gzipped).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

pub(crate) fn handle_showcase_command(dir: &Path, serve: bool, port: u16) -> Result<()> {
    if !serve {
        write(dir)?;
        println!(
            "Wrote the purify page to {}. Browsers do not run it from a file: put it on a web server, or use `bashrs showcase --serve`.",
            dir.display()
        );
        return Ok(());
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!(
        "The purify page is at http://{}/ for this computer only. Ctrl-C stops it.",
        listener.local_addr()?
    );
    serve::serve(&listener)
}

/// Write the page to `dir`. Files with the same names are replaced only if an
/// earlier showcase wrote them.
#[contract("purify-showcase-v1", equation = "bundle")]
fn write(dir: &Path) -> Result<()> {
    let index = std::fs::read_to_string(dir.join(PAGES[0].name)).unwrap_or_default();
    if !index.contains(MARK) {
        if let Some(page) = PAGES
            .iter()
            .find(|p| dir.join(p.name).symlink_metadata().is_ok())
        {
            return Err(Error::Validation(format!(
                "{} is not from `bashrs showcase`, so it is kept and nothing was written. Choose another folder",
                dir.join(page.name).display()
            )));
        }
    }
    std::fs::create_dir_all(dir)?;
    for page in &PAGES {
        std::fs::write(dir.join(page.name), page.bytes()?)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(non_snake_case, clippy::unwrap_used)]
mod tests;
