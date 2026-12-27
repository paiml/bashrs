//! Quotes, escapes and expansions as one unit (#1478, #1474, #1475).
//!
//! `"$(wc -c < "f")"` is one string with a command in it, not two strings with a command between
//! them. A rule that looks for a byte in a line jumps over such a unit with [`skip`].

/// The end of the quoted string, escape or expansion that starts at `start`. `None` if a plain
/// byte stands there. A unit that does not close ends with the text.
pub(crate) fn skip(bytes: &[u8], start: usize) -> Option<usize> {
    let mut closers: Vec<u8> = Vec::new();
    let mut i = start;
    while let Some(&b) = bytes.get(i) {
        let next = bytes.get(i + 1).copied();
        i += step(&mut closers, b, next);
        if closers.is_empty() {
            let is_escape = b == b'\\' && i == start + 2;
            let is_unit = is_escape || i > start + 1;
            return is_unit.then_some(i.min(bytes.len()));
        }
    }
    (i > start).then_some(bytes.len())
}

/// Does the line pipe into one of `shells`, perhaps by `sudo`? The whole word counts: `sha256sum`,
/// `shasum` and `shuf` are no shells (#1476, #1427), `bash-5.2` is one.
pub(crate) fn pipes_into(line: &str, shells: &[&str]) -> bool {
    line.split('|').skip(1).any(|stage| {
        let stage = stage.strip_prefix(' ').unwrap_or(stage);
        let stage = stage.strip_prefix("sudo ").unwrap_or(stage);
        let is_name = |c: char| c.is_alphanumeric() || "_-./+".contains(c);
        shells.iter().any(|shell| {
            stage.strip_prefix(shell).is_some_and(|rest| {
                let mut tail = rest.chars().take_while(|c| is_name(*c));
                tail.all(|c| c.is_ascii_digit() || c == '.' || c == '-')
            })
        })
    })
}

/// Read one byte, or two that belong together, and return their number.
fn step(closers: &mut Vec<u8>, b: u8, next: Option<u8>) -> usize {
    let top = closers.last().copied();
    if top == Some(b'\'') {
        if b == b'\'' {
            closers.pop();
        }
        return 1;
    }
    match (b, next) {
        (b'\\', _) => return 2,
        (b'$', Some(b'(')) => {
            closers.push(b')');
            return 2;
        }
        (b'$', Some(b'{')) => {
            closers.push(b'}');
            return 2;
        }
        _ => {}
    }
    if top == Some(b) {
        closers.pop();
    } else if b == b'"' || b == b'`' || (b == b'\'' && top != Some(b'"')) {
        closers.push(b);
    } else if b == b'(' && top == Some(b')') {
        closers.push(b')');
    }
    1
}
