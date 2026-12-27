use super::serve::{respond, serve};
use super::*;
use std::io::Write;
use std::net::{Shutdown, SocketAddr, TcpStream};

fn text(name: &str) -> String {
    let page = PAGES.iter().find(|p| p.name == name).unwrap();
    String::from_utf8(page.bytes().unwrap()).unwrap()
}

fn status(request: &str) -> &'static str {
    respond(request, 8080).unwrap().status
}

/// F-PSHOW-004
#[test]
fn falsify_PSHOW_004_bundle_is_self_contained() {
    let index = text("index.html");
    assert_eq!(index.matches(MARK).count(), 1);
    let policy = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self';";
    assert!(index.contains(policy), "the browser may load other hosts");
    for loaded in ["src=\"", "@import", "url("] {
        for (at, _) in index.match_indices(loaded) {
            let target = &index[at + loaded.len()..];
            assert!(target.starts_with("./"), "loads {}", &target[..40]);
        }
    }
    for script in ["boot.js", "bashrs_showcase.js"] {
        let script = text(script);
        assert!(!script.contains("http://") && !script.contains("https://"));
    }

    let dir = tempfile::tempdir().unwrap();
    for page in &PAGES {
        let file = dir.path().join(page.name);
        std::fs::write(&file, "mine").unwrap();
        let error = write(dir.path()).unwrap_err().to_string();
        assert!(error.contains(page.name), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        std::fs::remove_file(&file).unwrap();
    }
}

#[test]
fn test_1361_write_makes_the_folder_and_replaces_an_earlier_page() {
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("a/b");
    write(&page).unwrap();
    std::fs::write(page.join("boot.js"), "older").unwrap();
    std::fs::write(page.join("CNAME"), "mine").unwrap();
    handle_showcase_command(&page, false, 0).unwrap();
    for file in &PAGES {
        let written = std::fs::read(page.join(file.name)).unwrap();
        assert_eq!(written, file.bytes().unwrap(), "{}", file.name);
    }
    assert_eq!(std::fs::read_to_string(page.join("CNAME")).unwrap(), "mine");
}

/// Each release builds the page again.
#[test]
fn test_1361_bundle_is_from_this_version() {
    let version = format!("bashrs {}.", env!("CARGO_PKG_VERSION"));
    assert!(
        text("index.html").contains(&version),
        "run `make showcase-bundle`: the page is not from {version}"
    );
}

#[test]
fn test_1361_bundle_is_wasm_and_adds_less_than_a_megabyte() {
    assert!(PAGES[3].bytes().unwrap().starts_with(b"\0asm"));
    let size: usize = PAGES.iter().map(|p| p.gzipped.len()).sum();
    assert!(size < 1_000_000, "{size} bytes");
}

/// F-PSHOW-005
#[test]
fn falsify_PSHOW_005_only_page_files_on_loopback() {
    let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: localhost:8080\r\n\r\n");
    for path in [
        "/",
        "/?a=b",
        "/index.html",
        "/boot.js",
        "/bashrs_showcase_bg.wasm",
    ] {
        assert_eq!(status(&get(path)), "200 OK", "{path}");
    }
    for path in [
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/etc/passwd",
        "//",
        "",
        "index.html",
    ] {
        assert_eq!(status(&get(path)), "404 Not Found", "{path}");
    }
    let host = |hosts: &str| status(&format!("GET / HTTP/1.1\r\n{hosts}\r\n"));
    assert_eq!(host("hOST:127.0.0.1:8080\r\n"), "200 OK");
    for bad in [
        "",
        "Host: evil.example\r\n",
        "Host: evil.example:8080\r\n",
        "Host: localhost\r\n",
        "Host: localhost:81\r\n",
        "Host: localhost:8080.evil.example\r\n",
        "Host: localhost:8080\r\nHost: evil.example\r\n",
    ] {
        assert_eq!(host(bad), "403 Forbidden", "{bad}");
    }
    let plain = "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n";
    assert_eq!(respond(plain, 80).unwrap().status, "200 OK");
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "get", ""] {
        let request = format!("{method} / HTTP/1.1\r\nHost: localhost:8080\r\n\r\n");
        assert_eq!(status(&request), "405 Method Not Allowed", "{method}");
    }
    assert_eq!(status(""), "400 Bad Request");
    assert_eq!(
        status("GET / HTTP/1.1\r\nHost: localhost:8080\r\n"),
        "400 Bad Request"
    );
}

fn ask(address: SocketAddr, request: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    // The server may answer and close before it has read everything
    let _ = stream.shutdown(Shutdown::Write);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    answer
}

#[test]
fn test_1361_serves_the_page_over_http() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(&listener));
    // A connection that is never used does not hold up the others
    let _idle = TcpStream::connect(address).unwrap();
    let ask = |method: &str| {
        ask(
            address,
            &format!("{method} /boot.js HTTP/1.1\r\nHost: {address}\r\n\r\n"),
        )
    };
    let (full, head) = (ask("GET"), ask("HEAD"));
    let boot = text("boot.js");
    assert!(full.starts_with(b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript"));
    assert!(full.ends_with(boot.as_bytes()));
    assert_eq!(head, full[..full.len() - boot.len()]);
    let endless = "GET / HTTP/1.1\r\n".to_owned() + &"x".repeat(16 * 1024);
    assert!(super::tests::ask(address, &endless).starts_with(b"HTTP/1.1 400"));
}

#[test]
fn test_1361_a_port_in_use_is_an_error() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    assert!(handle_showcase_command(Path::new("."), true, port).is_err());
}

/// What the tables of a WebAssembly module hold, and which table each table export names.
struct Tables {
    types: Vec<u8>,
    exports: Vec<(String, usize)>,
}

/// Reads the parts of a module that `Tables` needs.
/// <https://webassembly.github.io/spec/core/binary/modules.html>
struct Module<'a>(&'a [u8]);

impl<'a> Module<'a> {
    fn take(&mut self, count: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        taken
    }

    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn number(&mut self) -> usize {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = self.byte();
            value |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                return value;
            }
        }
    }

    fn name(&mut self) -> String {
        let length = self.number();
        String::from_utf8(self.take(length).to_vec()).unwrap()
    }

    fn tables(mut self) -> Tables {
        assert_eq!(self.take(8), b"\0asm\x01\0\0\0");
        let mut tables = Tables {
            types: Vec::new(),
            exports: Vec::new(),
        };
        while !self.0.is_empty() {
            let id = self.byte();
            let size = self.number();
            let mut section = Module(self.take(size));
            match id {
                2 => section.no_table_is_imported(),
                4 => tables.types = section.table_types(),
                7 => tables.exports = section.table_exports(),
                _ => {}
            }
        }
        tables
    }

    /// An imported table would come before the others and move their numbers.
    fn no_table_is_imported(&mut self) {
        for _ in 0..self.number() {
            let _ = (self.name(), self.name());
            assert_eq!(self.byte(), 0, "only functions are imported");
            let _ = self.number();
        }
    }

    fn table_types(&mut self) -> Vec<u8> {
        let count = self.number();
        let mut types = Vec::new();
        for _ in 0..count {
            types.push(self.byte());
            let has_maximum = self.byte() == 1;
            let _ = self.number();
            if has_maximum {
                let _ = self.number();
            }
        }
        types
    }

    fn table_exports(&mut self) -> Vec<(String, usize)> {
        let count = self.number();
        let all = (0..count).map(|_| (self.name(), self.byte(), self.number()));
        let tables = all.filter(|(_, kind, _)| *kind == 1);
        tables.map(|(name, _, index)| (name, index)).collect()
    }
}

/// `wasm-opt` 108 exported the table of functions under the name of the table of JavaScript
/// values. The page did not start in Chrome, and 8.2.0 was published with it.
#[test]
fn test_1361_the_table_for_javascript_values_can_hold_them() {
    const EXTERNREF: u8 = 0x6f;
    let module = PAGES.iter().find(|p| p.name.ends_with(".wasm")).unwrap();
    let bytes = module.bytes().unwrap();
    let tables = Module(&bytes).tables();
    let is_values = |(name, _): &&(String, usize)| name == "__wbindgen_externrefs";
    let (_, index) = tables.exports.iter().find(is_values).unwrap();
    let kind = tables.types[*index];
    assert_eq!(kind, EXTERNREF, "run `make showcase-bundle` again");
}
