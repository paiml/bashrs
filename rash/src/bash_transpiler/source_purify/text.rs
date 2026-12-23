//! Quoting, escapes and the `#!` line.

use super::{quote_bytes, Res, SourceError};

/// dash, busybox and ksh all have `local`; only the POSIX text lacks it.
pub(super) const LOCAL_DIRECTIVE: &str = "# shellcheck disable=SC3043";

pub(super) fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The script without its `#!` line, and the number of its first line.
pub(super) fn split_shebang(source: &str) -> Res<(&str, usize)> {
    if !source.starts_with("#!") {
        return Ok((source, 1));
    }
    let (first, rest) = source.split_once('\n').unwrap_or((source, ""));
    match interpreter(first) {
        Some(("sh" | "bash" | "dash" | "ash", flags)) if posix_flags(flags) => Ok((rest, 2)),
        _ => Err(SourceError::Unsupported {
            line: 1,
            what: format!("the interpreter line `{first}`"),
        }),
    }
}

/// `#!/bin/sh`, keeping flags such as `-e`.
pub(super) fn posix_shebang(source: &str) -> String {
    let first = source.lines().next().unwrap_or_default();
    match interpreter(first) {
        Some((_, flags)) if !flags.is_empty() => format!("#!/bin/sh {flags}\n"),
        _ => "#!/bin/sh\n".to_string(),
    }
}

/// Whether the `#!` line names a shell that is not bash.
pub(super) fn is_sh(source: &str) -> bool {
    let shell = interpreter(source.lines().next().unwrap_or_default());
    matches!(shell, Some(("sh" | "dash" | "ash", _)))
}

/// Whether the `#!` line has `-e`.
pub(super) fn starts_with_errexit(source: &str) -> bool {
    let shell = interpreter(source.lines().next().unwrap_or_default());
    shell.is_some_and(|(_, flags)| flags.contains('e'))
}

/// The shell's name and its flags.
fn interpreter(line: &str) -> Option<(&str, &str)> {
    let command = line.strip_prefix("#!")?.trim();
    let (path, mut rest) = command.split_once([' ', '\t']).unwrap_or((command, ""));
    let mut name = path.rsplit('/').next()?;
    if name == "env" {
        rest = rest.trim_start();
        rest = rest.strip_prefix("-S").unwrap_or(rest).trim_start();
        (name, rest) = rest.split_once([' ', '\t']).unwrap_or((rest, ""));
    }
    Some((name, rest.trim()))
}

fn posix_flags(flags: &str) -> bool {
    flags.is_empty()
        || flags
            .strip_prefix('-')
            .is_some_and(|f| !f.is_empty() && f.chars().all(|c| "aefnuvx".contains(c)))
}

pub(super) fn single_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// `value` as it is written between double quotes.
pub(super) fn in_double_quotes(value: &str) -> String {
    escaped(value, quote_bytes::DOUBLE_QUOTED)
}

/// `value` as it is written in a here-document that expands variables.
pub(super) fn in_here_document(value: &str) -> String {
    escaped(value, quote_bytes::HERE_DOCUMENT)
}

fn escaped(value: &str, special: &[u8]) -> String {
    let mut out = vec![0; 2 * value.len()];
    let size = quote_bytes::escape_into(value.as_bytes(), special, &mut out);
    out.truncate(size.expect("twice the length always fits"));
    String::from_utf8(out).expect("only ASCII backslashes are added")
}

/// What a backslash escape in `$'...'`, `echo -e` or `printf` stands for.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Escape {
    /// A byte written as `\x..`, `\e`, or an octal number
    Byte(u8),
    /// `\u....`
    Char(char),
    /// Any other escape: the character after the backslash
    Other(char),
}

/// Reads the escape after a backslash at `chars[at]`; returns the next index.
pub(super) fn read_escape(chars: &[char], at: usize) -> Option<(Escape, usize)> {
    let c = *chars.get(at)?;
    let digits = |from: usize, most: usize, radix: u32| {
        let text: String = chars[from..]
            .iter()
            .take(most)
            .take_while(|c| c.is_digit(radix))
            .collect();
        let value = u32::from_str_radix(&text, radix).ok();
        value.map(|v| (v, from + text.len()))
    };
    let special = match c {
        'e' | 'E' => Some((Escape::Byte(27), at + 1)),
        'x' => digits(at + 1, 2, 16).map(|(v, next)| (Escape::Byte(v as u8), next)),
        'u' | 'U' => digits(at + 1, if c == 'u' { 4 } else { 8 }, 16)
            .and_then(|(v, next)| Some((Escape::Char(char::from_u32(v)?), next))),
        '0'..='7' => digits(at, 3, 8).map(|(v, next)| (Escape::Byte(v as u8), next)),
        _ => None,
    };
    Some(special.unwrap_or((Escape::Other(c), at + 1)))
}

/// The value of the text between `$'` and `'`, if it is valid text.
pub(super) fn decode_ansi_c(inner: &str) -> Option<String> {
    let chars: Vec<char> = inner.chars().collect();
    let mut bytes = Vec::new();
    let mut push = |c: char| bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
    let mut raw = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '\\' {
            push(chars[at]);
            at += 1;
            continue;
        }
        let (escape, next) = read_escape(&chars, at + 1)?;
        match escape {
            Escape::Byte(b) if b < 128 => push(char::from(b)),
            Escape::Byte(b) => raw.push(b),
            Escape::Char(c) => push(c),
            Escape::Other('c') => return None,
            Escape::Other(c) => ansi_other(c).chars().for_each(&mut push),
        }
        at = next;
    }
    let text = String::from_utf8(bytes).ok()?;
    (raw.is_empty() && !text.contains('\0')).then_some(text)
}

fn ansi_other(c: char) -> String {
    match c {
        'n' => "\n".to_string(),
        't' => "\t".to_string(),
        'r' => "\r".to_string(),
        'a' => "\u{7}".to_string(),
        'b' => "\u{8}".to_string(),
        'f' => "\u{c}".to_string(),
        'v' => "\u{b}".to_string(),
        '\\' | '\'' | '"' | '?' => c.to_string(),
        other => format!("\\{other}"),
    }
}

/// Whether a `printf` format without `%%` has a conversion that sh lacks:
/// `%q`, `%(%Y)T` or `%'d`.
pub(super) fn is_bash_format(format: &str) -> bool {
    format.split('%').skip(1).any(|conversion| {
        let letter = conversion.find(|c: char| c.is_ascii_alphabetic());
        let (flags, rest) = conversion.split_at(letter.unwrap_or(conversion.len()));
        flags.contains(['(', '\'']) || rest.starts_with(['q', 'Q'])
    })
}

/// The letter of each conversion in a `printf` format without `%%`, and a `*`
/// for each width taken from an argument.
pub(super) fn conversions(format: &str) -> Vec<char> {
    let mut found = Vec::new();
    for conversion in format.split('%').skip(1) {
        let is_modifier = |c: &char| !c.is_ascii_alphabetic();
        let modifiers = conversion.chars().take_while(is_modifier);
        found.extend(modifiers.filter(|c| *c == '*'));
        found.extend(conversion.chars().find(char::is_ascii_alphabetic));
    }
    found
}

/// Which command reads the escapes, because `sh` writes octal in two ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EscapeStyle {
    /// The format of `printf`: `\033`
    Format,
    /// `echo -e`, which becomes `printf %b`: `\0033`
    PercentB,
}

/// `value` with the escapes only bash knows written in octal.
pub(super) fn portable_escapes(value: &str, style: EscapeStyle) -> String {
    let chars: Vec<char> = value.chars().collect();
    let octal = |b: u8| match style {
        EscapeStyle::Format => format!("\\{b:03o}"),
        EscapeStyle::PercentB => format!("\\0{b:03o}"),
    };
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '\\' {
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let bash_only = matches!(chars.get(at + 1), Some('e' | 'E' | 'x' | 'u' | 'U'));
        match read_escape(&chars, at + 1) {
            Some((Escape::Byte(b), next)) if bash_only => {
                out.push_str(&octal(b));
                at = next;
            }
            Some((Escape::Char(c), next)) => {
                c.encode_utf8(&mut [0; 4])
                    .bytes()
                    .for_each(|b| out.push_str(&octal(b)));
                at = next;
            }
            _ => {
                out.push('\\');
                out.extend(chars.get(at + 1));
                at += 2;
            }
        }
    }
    out
}

/// Whether bash's `echo` reads this as an option: `-n`, `-e`, `-E` or several of
/// them in one word.
pub(super) fn is_echo_option(word: &str) -> bool {
    let letters = word.strip_prefix('-').unwrap_or_default();
    !letters.is_empty() && letters.chars().all(|c| "neE".contains(c))
}

/// Whether there is a pattern such as `+(a)` in it, which sh does not have.
pub(super) fn has_extended_pattern(text: &str) -> bool {
    text.match_indices('(')
        .any(|(at, _)| text[..at].ends_with(['?', '*', '+', '@', '!']))
}
