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
            // One byte that opened nothing is a plain byte.
            return (i > start + 1).then_some(i.min(bytes.len()));
        }
    }
    (i > start).then_some(bytes.len())
}

/// Does the line pipe into one of `shells`: `| sh`, `| /bin/sh`, `| sudo -E bash`, `| env X=1 sh`
/// (#1493)? The whole word counts: `sha256sum`, `shasum` and `shuf` are no shells (#1476, #1427),
/// `bash-5.2` is one. `||` is no pipe.
pub(crate) fn pipes_into(line: &str, shells: &[&str]) -> bool {
    let mut stages = line.split('|');
    let mut before = stages.next().map(|_| " ");
    stages.any(|stage| {
        // `a || b` has an empty stage in the middle.
        let is_or = before.replace(stage) == Some("");
        !is_or && command_of(stage).is_some_and(|name| is_one_of(name, shells))
    })
}

/// The name of the command that a stage of a pipe runs, without its folder and without the
/// commands that only start it.
fn command_of(stage: &str) -> Option<&str> {
    // `|&` also passes the errors on.
    let mut words = stage.strip_prefix('&').unwrap_or(stage).split_whitespace();
    let mut options_with_value = "";
    while let Some(word) = words.next() {
        if let Some(option) = word.strip_prefix('-') {
            // `sudo -u root`, but `-uroot` has its value.
            if option.len() == 1 && options_with_value.contains(option) {
                words.next();
            }
            continue;
        }
        if crate::linter::shell_words::assignment_name(word).is_some() {
            continue;
        }
        let is_name = |c: char| c.is_alphanumeric() || "_-./+".contains(c);
        let word = &word[..word.find(|c| !is_name(c)).unwrap_or(word.len())];
        let name = word.rsplit('/').next().unwrap_or(word);
        options_with_value = match name {
            "sudo" | "doas" => "ughpCDRTU",
            "env" => "uC",
            "nice" => "n",
            "exec" => "a",
            "command" | "nohup" => "",
            _ => return Some(name),
        };
    }
    None
}

/// `bash-5.2` is `bash`.
fn is_one_of(name: &str, shells: &[&str]) -> bool {
    let is_version = |rest: &str| {
        let mut rest = rest.chars();
        rest.all(|c| c.is_ascii_digit() || c == '.' || c == '-')
    };
    shells
        .iter()
        .any(|shell| name.strip_prefix(shell).is_some_and(is_version))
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
