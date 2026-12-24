//! A web server for the files of the page, for this computer only.

use super::PAGES;
use crate::models::Result;
use provable_contracts_macros::contract;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// A browser opens connections that it may never use.
const PATIENCE: Duration = Duration::from_secs(5);
const MOST_HEAD: usize = 16 * 1024;

pub(super) struct Response {
    pub(super) status: &'static str,
    pub(super) mime: &'static str,
    pub(super) body: Vec<u8>,
}

pub(super) fn serve(listener: &TcpListener) -> Result<()> {
    let port = listener.local_addr()?.port();
    for stream in listener.incoming().flatten() {
        // One failed connection is no reason to stop
        std::thread::spawn(move || answer(stream, port));
    }
    Ok(())
}

fn answer(mut stream: TcpStream, port: u16) -> Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let head = read_head(&mut stream)?;
    let response = respond(&head, port)?;
    let mut bytes = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        response.status,
        response.mime,
        response.body.len()
    )
    .into_bytes();
    if !head.starts_with("HEAD ") {
        bytes.extend(response.body);
    }
    Ok(stream.write_all(&bytes)?)
}

/// The request up to the empty line. A longer one is cut, and then refused.
fn read_head(stream: &mut impl Read) -> Result<String> {
    let mut head = Vec::new();
    let mut chunk = [0; 1024];
    while head.len() < MOST_HEAD && !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..count]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

/// The answer to a request. The `Host` check stops a web site that points its own
/// name at this computer.
#[contract("purify-showcase-v1", equation = "loopback")]
pub(super) fn respond(head: &str, port: u16) -> Result<Response> {
    let Some((head, _)) = head.split_once("\r\n\r\n") else {
        return Ok(error("400 Bad Request"));
    };
    let mut lines = head.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let method = request.next().unwrap_or_default();
    let path = request.next().unwrap_or_default();
    if !is_this_computer(lines, port) {
        return Ok(error("403 Forbidden"));
    }
    if !matches!(method, "GET" | "HEAD") {
        return Ok(error("405 Method Not Allowed"));
    }
    let name = match path.split('?').next().unwrap_or_default() {
        "/" => "index.html",
        path => path.strip_prefix('/').unwrap_or_default(),
    };
    let Some(page) = PAGES.iter().find(|p| p.name == name) else {
        return Ok(error("404 Not Found"));
    };
    Ok(Response {
        status: "200 OK",
        mime: page.mime,
        body: page.bytes()?,
    })
}

/// Exactly one `Host`, and it names this computer.
fn is_this_computer<'a>(headers: impl Iterator<Item = &'a str>, port: u16) -> bool {
    let hosts: Vec<_> = headers
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, host)| host.trim())
        .collect();
    let names = ["127.0.0.1", "localhost"];
    let with_port = |name: &&str| hosts == [format!("{name}:{port}")];
    // Port 80 is left out of `Host`
    let without = |name: &&str| port == 80 && hosts == [*name];
    names.iter().any(|n| with_port(n) || without(n))
}

fn error(status: &'static str) -> Response {
    Response {
        status,
        mime: "text/plain; charset=utf-8",
        body: format!("{status}\n").into_bytes(),
    }
}
