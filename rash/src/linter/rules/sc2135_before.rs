/// What the lines read so far may have left open.
#[derive(Default)]
pub(super) struct Before {
    /// The quote that ends an open string, and whether `\` escapes in it.
    quote: Option<(char, bool)>,
    /// The end word of a here-document, which opens when its command ends.
    heredoc: Option<String>,
    /// The start of a command that goes on, after a `\` or in a string.
    part: String,
    /// Open parentheses since `name=(`.
    array: usize,
    /// Inside `[[`.
    test: bool,
    /// An alias can stand for a keyword.
    alias: bool,
    /// The last line ends where no statement can start.
    header: bool,
}

impl Before {
    /// True when a statement can start on the next line.
    pub(super) fn is_clear(&self) -> bool {
        let text = self.quote.is_some() || self.heredoc.is_some();
        !(text || !self.part.is_empty() || self.array > 0 || self.test || self.alias || self.header)
    }

    /// Takes in one more line, `raw`. A blank or comment line ends no header.
    pub(super) fn add(&mut self, raw: &str) {
        if let Some(end) = self.heredoc.as_ref().filter(|_| self.part.is_empty()) {
            if raw.trim_start_matches('\t') == end {
                self.heredoc = None;
            }
            return;
        }
        let line = self.code(raw);
        self.part.push_str(line.trim_matches([' ', '\t']));
        if self.part.is_empty() {
            return;
        }
        self.heredoc = self.heredoc.take().or_else(|| heredoc(raw, &self.part));
        if self.quote.is_some() || self.part.ends_with('\\') {
            self.part.truncate(self.part.trim_end_matches('\\').len());
            self.part.push(' ');
            return;
        }
        let code = std::mem::take(&mut self.part);
        if self.array > 0 || code.contains("=(") {
            let opened = self.array + code.matches('(').count();
            self.array = opened.saturating_sub(code.matches(')').count());
        }
        let words: Vec<_> = code.split(&[' ', '\t', ';', '&', '|', '(', ')']).collect();
        let last = |word| words.iter().rposition(|w| *w == word);
        self.test = last("[[") > last("]]") || (self.test && last("]]").is_none());
        self.alias |= code.split([';', '&', '|', '(', ')']).any(runs_alias);
        self.header = ["(", "\r", ";;", ";&"]
            .iter()
            .any(|end| code.ends_with(end))
            || (code.ends_with("()") && !code.ends_with("=()"))
            || words.last() == Some(&"in")
            || last("case") > last("esac")
            || last("for").max(last("select")) > last("do");
    }

    /// `raw` without its comment, and with a `"` for each string and each
    /// escaped character.
    fn code(&mut self, raw: &str) -> String {
        let mut code = String::new();
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            match (self.quote, c) {
                (Some((_, true)), '\\') => _ = chars.next(),
                (Some((end, _)), c) if c == end => self.quote = None,
                (Some(_), _) => {}
                (None, '\\') => code.push(chars.next().map_or('\\', |_| '"')),
                (None, '"' | '\'') => {
                    self.quote = Some((c, c == '"' || code.ends_with('$')));
                    code.push('"');
                }
                (None, '#') if code.is_empty() || code.ends_with([' ', '\t', ';', '&', '|']) => {
                    break
                }
                (None, c) => code.push(c),
            }
        }
        code
    }
}

/// True when `alias` is the command that `text` starts with.
fn runs_alias(text: &str) -> bool {
    let lead = ["", "then", "do", "else", "{", "builtin", "command", "!"];
    text.split([' ', '\t']).find(|w| !lead.contains(w)) == Some("alias")
}

/// The end word of a here-document that `raw` opens. In `$((1 << n))` it is a shift.
fn heredoc(raw: &str, code: &str) -> Option<String> {
    let after = &raw[raw.find("<<")? + 2..];
    let before = &code[..code.find("<<")?];
    if code.contains("<<<") || before.matches("((").count() > before.matches("))").count() {
        return None;
    }
    let word = after.trim_start_matches(['-', ' ', '\t', '"', '\'', '\\']);
    let end = word.find([' ', '\t', ';', '&', '|', '<', '>', '(', ')', '"', '\'']);
    Some(word[..end.unwrap_or(word.len())].to_string())
}
