//! Reader of the placeholders of a Rust format string (#1464).
//!
//! `format!("{:>4}", x)` has an exact form in the shell (`printf '%4s'`), `{:^4}` and `{:x}` do not.
//! The reader gives each placeholder a [`Layout`], or an error that shows the placeholder as written.

/// One piece of a format string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    /// Text that is printed as it stands, with `{{` and `}}` read as one brace.
    Text(String),
    /// A placeholder.
    Value { arg: Arg, layout: Layout },
}

/// The argument that a placeholder prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Arg {
    /// `{}`: the next argument.
    Next,
    /// `{1}`: the argument with this index.
    Index(usize),
    /// `{name}`: a named argument, or the variable of this name.
    Name(String),
}

/// How a placeholder prints its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    /// `{}`
    Plain,
    /// `{:?}`
    Debug,
    /// `{:4}`: a number goes to the right, a string to the left.
    Auto(u16),
    /// `{:>4}`
    Right(u16),
    /// `{:<4}`
    Left(u16),
    /// `{:04}`
    Zero(u16),
}

impl Layout {
    /// The layout as Rust writes it after the colon.
    pub(crate) fn spec(self) -> String {
        match self {
            Layout::Plain => String::new(),
            Layout::Debug => "?".to_string(),
            Layout::Auto(width) => width.to_string(),
            Layout::Right(width) => format!(">{width}"),
            Layout::Left(width) => format!("<{width}"),
            Layout::Zero(width) => format!("0{width}"),
        }
    }

    /// Reads what stands after the colon. `None`: a form without an exact shell spelling.
    pub(crate) fn from_spec(spec: &str) -> Option<Self> {
        let width = |digits: &str| {
            let plain = digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
            digits.parse::<u16>().ok().filter(|_| plain)
        };
        match spec {
            "" => Some(Layout::Plain),
            "?" => Some(Layout::Debug),
            _ => {
                let aligned = spec.strip_prefix(' ').unwrap_or(spec);
                if let Some(digits) = aligned.strip_prefix('>') {
                    width(digits).map(Layout::Right)
                } else if let Some(digits) = aligned.strip_prefix('<') {
                    width(digits).map(Layout::Left)
                } else if let Some(digits) = spec.strip_prefix('0') {
                    width(digits).map(Layout::Zero)
                } else {
                    width(spec).map(Layout::Auto)
                }
            }
        }
    }
}

/// Reads a format string. The error is the message for the user.
pub(crate) fn read(format: &str) -> Result<Vec<Piece>, String> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = format;
    while let Some(at) = rest.find(['{', '}']) {
        text.push_str(&rest[..at]);
        let brace = &rest[at..=at];
        let after = &rest[at + 1..];
        if let Some(tail) = after.strip_prefix(brace) {
            text.push_str(brace);
            rest = tail;
            continue;
        }
        let end = after.find('}').filter(|_| brace == "{");
        let Some(end) = end else {
            return Err(format!(
                "Unmatched `{brace}` in the format string `{format}`"
            ));
        };
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut text)));
        }
        pieces.push(read_placeholder(&after[..end])?);
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Ok(pieces)
}

fn read_placeholder(inner: &str) -> Result<Piece, String> {
    let (arg, spec) = inner.split_once(':').unwrap_or((inner, ""));
    let arg = match arg.trim() {
        "" => Arg::Next,
        arg if arg.bytes().all(|b| b.is_ascii_digit()) => {
            Arg::Index(arg.parse().map_err(|_| unsupported(inner))?)
        }
        name if is_name(name) => Arg::Name(name.to_string()),
        _ => return Err(unsupported(inner)),
    };
    let layout = Layout::from_spec(spec.trim_end()).ok_or_else(|| unsupported(inner))?;
    Ok(Piece::Value { arg, layout })
}

fn is_name(text: &str) -> bool {
    !text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn unsupported(inner: &str) -> String {
    format!(
        "Unsupported placeholder `{{{inner}}}`: the shell has no exact form for it. Supported are \
         `{{}}`, `{{name}}`, `{{0}}`, and a width as in `{{:>8}}`, `{{:<8}}` or `{{:08}}`"
    )
}

#[cfg(test)]
#[path = "placeholder_tests.rs"]
mod tests;
