//! The text after the operator in `${x:-text}`.

use super::params::{cuts, name_of, operation_of, posix_operator, Quoting};
use super::redirects::joins_name;
use super::sets::JOINED;
use super::words::NO_ANSI_C;
use super::{text, Editor, Joins, Res};
use crate::bash_parser::shell_ast::*;
use std::collections::HashMap;

/// Whether `text`, from between double quotes, has a `\` that escapes nothing there.
fn has_plain_backslash(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && !matches!(chars.next(), Some('$' | '`' | '"' | '\\' | '\n')) {
            return true;
        }
    }
    false
}

/// Where the text after the operator is. `span` is the whole `${...}`.
fn operand_span(operation: &str, span: Span) -> Span {
    let operator = posix_operator(operation).unwrap_or_default();
    let end = span.end - 1;
    Span {
        start: end - operation[operator.len()..].chars().count(),
        end,
    }
}

/// The `~name` that an operand begins with. A blank or a quote (a `"` stands for
/// any quoted character) makes it ordinary text.
fn tilde_prefix(bare: &str) -> &str {
    let first = bare.split('/').next().unwrap_or_default();
    let is_text = |c: char| c == '"' || c.is_whitespace();
    if first.starts_with('~') && !first.contains(is_text) {
        first
    } else {
        ""
    }
}

impl Editor {
    pub(super) fn operand(
        &mut self,
        operation: &str,
        inner: &[Part],
        span: Span,
        quoting: Quoting,
    ) -> Res<()> {
        let operator = posix_operator(operation).unwrap_or_default();
        if operator.is_empty() {
            return Ok(());
        }
        let operand = operand_span(operation, span);
        let pattern = operator.contains(['#', '%']);
        let quoting = match quoting {
            Quoting::InQuotes | Quoting::InPattern if pattern => Quoting::InPattern,
            _ if pattern => Quoting::Unquoted,
            _ => quoting,
        };
        if quoting != Quoting::InQuotes && !operator.contains('?') {
            self.home_in_operand(inner, operand, quoting == Quoting::GetsQuotes)?;
        }
        if quoting == Quoting::GetsQuotes {
            self.quoted_operand(inner, operand)?;
        }
        if pattern {
            self.refuse_caret_in_values(inner)?;
            let parts = inner.iter().map(Part::span).collect();
            self.pattern_sets(&self.bare(parts, operand), operand.start)?;
        }
        inner
            .iter()
            .try_for_each(|part| self.operand_part(part, quoting, pattern))
    }

    fn operand_part(&mut self, part: &Part, quoting: Quoting, pattern: bool) -> Res<()> {
        let gets_quotes = quoting == Quoting::GetsQuotes;
        match part {
            Part::AnsiC { raw, span } => self.ansi_c_operand(raw, *span, quoting, pattern),
            Part::Param { raw, inner, span } => {
                let param = self.param(raw, inner, *span, quoting)?;
                self.replace_if_changed(*span, param);
                if gets_quotes {
                    self.close_name(*span);
                }
                Ok(())
            }
            Part::Double { parts, span } if gets_quotes => self.drop_quotes(parts, *span),
            Part::Double { parts, .. } if quoting == Quoting::InQuotes => {
                self.check_nested_quotes(parts)?;
                self.part_in_quotes(part)
            }
            Part::CmdSubst { .. } if quoting != Quoting::InQuotes => self.substitution(part, false),
            _ => self.part_in_quotes(part),
        }
    }

    /// `$'...'` inside `${...}`. Between double quotes, bash reads the resulting
    /// text once more, so a special character in it gets a meaning again.
    fn ansi_c_operand(
        &mut self,
        raw: &str,
        span: Span,
        quoting: Quoting,
        pattern: bool,
    ) -> Res<()> {
        let value = self.ansi_c(raw, span)?;
        let special = ['"', '\'', '$', '`', '\\', '{', '}', '*', '?', '[', ']'];
        let read_again = match quoting {
            Quoting::InQuotes => true,
            Quoting::InPattern => value.contains(special),
            Quoting::GetsQuotes | Quoting::Unquoted => false,
        };
        if read_again {
            return self.refuse_at(span, format!("`{raw}` inside a quoted `${{...}}`"));
        }
        if !pattern && self.in_quoted_substitution && !self.is_plain_word(&value) {
            let what = format!(
                "`{raw}` inside `${{...}}` in a `\"$( )\"`, which bash versions read differently"
            );
            return self.refuse_at(span, what);
        }
        let text = if quoting == Quoting::GetsQuotes {
            self.operand_text(&value, span)?
        } else {
            text::single_quoted(&value)
        };
        self.replace(span, text, NO_ANSI_C);
        Ok(())
    }

    /// Whether `value` is the same word with quotes and without.
    fn is_plain_word(&self, value: &str) -> bool {
        let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:=,+%@".contains(c);
        !value.is_empty() && value.chars().all(plain) && !self.facts.sets_ifs
    }

    /// In `"${x:-"a\tb"}"` the inner text is outside the quotes for bash, which drops
    /// the backslash. For other shells it is inside them.
    fn check_nested_quotes(&self, parts: &[Part]) -> Res<()> {
        for part in parts {
            let Part::Lit { span, .. } = part else {
                continue;
            };
            if has_plain_backslash(&self.source(*span)) {
                let what = "a backslash in quotes inside a quoted `${...}`";
                return self.refuse_at(*span, what.to_string());
            }
        }
        Ok(())
    }

    // ---- an operand that gets double quotes around it ----------------------

    /// Between double quotes, `'` is an ordinary character. So when quotes go
    /// around `${x:-'a b'}`, its text must be written without them.
    fn quoted_operand(&mut self, inner: &[Part], operand: Span) -> Res<()> {
        let parts: Vec<Span> = inner.iter().map(Part::span).collect();
        for piece in self.quotes_between(&parts, operand) {
            let source = self.source(piece);
            let value = match source.strip_prefix('\\') {
                Some("\n") => continue,
                Some("$" | "`" | "\"" | "\\" | "}") if self.joins != Joins::HereDocument => {
                    continue
                }
                Some(c) => c.to_string(),
                None => source.trim_matches('\'').to_string(),
            };
            let text = self.operand_text(&value, piece)?;
            self.replace(piece, text, "between double quotes, `'` is ordinary text");
        }
        Ok(())
    }

    /// `value` as it is written in a `${x:-...}` between double quotes.
    fn operand_text(&self, value: &str, span: Span) -> Res<String> {
        let special = ['"', '\\', '$', '`', '}'];
        if self.joins == Joins::HereDocument && value.contains(special) {
            let what = "a special character in a `${...}` after `<<<`";
            return self.refuse_at(span, what.to_string());
        }
        Ok(text::in_double_quotes(value).replace('}', r"\}"))
    }

    /// `"$x"b` between double quotes is read as `$xb` by some shells, so the
    /// inner quotes go away.
    fn drop_quotes(&mut self, parts: &[Part], span: Span) -> Res<()> {
        let mut text = String::new();
        for part in parts {
            if let Part::Lit { value, span, .. } = part {
                text.push_str(&self.operand_text(value, *span)?);
                continue;
            }
            self.part_in_quotes(part)?;
            self.close_name(part.span());
            text.push_str(&self.render(part.span()));
        }
        self.replace(span, text, "some shells end the text at an inner `\"`");
        Ok(())
    }

    /// Write `$x` as `${x}` where only a quote or a backslash, which is about to
    /// go away, ends the name.
    fn close_name(&mut self, span: Span) {
        let text = self.render(span);
        let runs_on = joins_name(&text);
        if !runs_on('0') {
            return;
        }
        let after = &self.src[span.end..];
        let marks = after.iter().take_while(|c| matches!(c, '"' | '\'' | '\\'));
        let marks = marks.count();
        let string = matches!(&after[marks..], ['$', '"' | '\'', ..]);
        let joined = after.get(marks).is_some_and(|c| runs_on(*c));
        if string || marks > 0 && joined {
            self.replace(
                span,
                format!("${{{}}}", &text[1..]),
                "the text after a variable can be read as part of its name",
            );
        }
    }

    // ---- `~` ---------------------------------------------------------------

    /// bash replaces the `~` in `${x:-~/dir}` where quotes work. So does sh, but
    /// not `~+` and `~-`, and nothing between the double quotes that are added.
    fn home_in_operand(&mut self, inner: &[Part], operand: Span, gets_quotes: bool) -> Res<()> {
        let bare = self.bare_operand(inner, operand);
        if gets_quotes && bare.contains(":~") {
            return self.refuse_at(operand, "a `~` after a `:` in `${...}`".to_string());
        }
        let prefix = tilde_prefix(&bare);
        let variable = match prefix {
            "~" => "$HOME",
            "~+" | "~-" if self.facts.is_sh => return Ok(()),
            "~+" => "$PWD",
            // Without a value, bash leaves it as it is
            "~-" => "${OLDPWD-~-}",
            "" => return Ok(()),
            _ => {
                let what = format!("the home directory `{prefix}` in `${{...}}`");
                return if gets_quotes {
                    self.refuse_at(operand, what)
                } else {
                    Ok(())
                };
            }
        };
        let tilde = Span {
            start: operand.start,
            end: operand.start + prefix.len(),
        };
        let why = "sh does not know `~+` and `~-`, or `~` between quotes";
        if gets_quotes {
            self.replace(tilde, variable, why);
        } else if prefix != "~" {
            self.replace(tilde, format!("\"{variable}\""), why);
        }
        Ok(())
    }

    // ---- what an operand holds ---------------------------------------------

    /// The operand, with a `"` for each character that is quoted or belongs to
    /// an expansion.
    pub(super) fn bare_operand(&self, inner: &[Part], operand: Span) -> String {
        let bare = self.bare(inner.iter().map(Part::span).collect(), operand);
        bare.replace(JOINED, "\"")
    }

    /// The text of `whole`, with a `"` for each character of `parts` and of the
    /// quotes and escapes between them, and `JOINED` for a `\` at the end of a line.
    pub(super) fn bare(&self, parts: Vec<Span>, whole: Span) -> String {
        let mut text = self.src[whole.start..whole.end].to_vec();
        let mut covered = self.quotes_between(&parts, whole);
        covered.extend(parts);
        for span in covered {
            let joins = self.src[span.start..].starts_with(&['\\', '\n']);
            let mark = if joins { JOINED } else { '"' };
            let end = span.end.min(whole.end);
            text[span.start - whole.start..end - whole.start].fill(mark);
        }
        text.into_iter().collect()
    }

    /// The `'...'` strings and `\c` escapes that are in none of the parts.
    fn quotes_between(&self, parts: &[Span], whole: Span) -> Vec<Span> {
        let ends: HashMap<usize, usize> = parts.iter().map(|p| (p.start, p.end)).collect();
        let mut found = Vec::new();
        let mut at = whole.start;
        while at < whole.end {
            if let Some(end) = ends.get(&at) {
                at = *end;
                continue;
            }
            let end = match self.src[at] {
                '\\' => at + 2,
                '\'' => {
                    let rest = &self.src[at + 1..whole.end];
                    let close = rest.iter().position(|c| *c == '\'');
                    close.map_or(whole.end, |n| at + n + 2)
                }
                _ => {
                    at += 1;
                    continue;
                }
            };
            found.push(Span { start: at, end });
            at = end;
        }
        found
    }

    /// Whether the value can be a pattern such as `+(a)`, as far as the script shows.
    pub(super) fn gives_extended_pattern(&self, raw: &str, inner: &[Part], span: Span) -> bool {
        let operand = operand_span(operation_of(raw), span);
        self.facts.extended_patterns.contains(name_of(raw))
            || !cuts(raw) && text::has_extended_pattern(&self.bare_operand(inner, operand))
    }

    /// Whether bash's `echo` can read the value as an option such as `-n`, as
    /// far as the script shows.
    pub(super) fn gives_echo_option(&self, parts: &[Part]) -> bool {
        let (raw, inner, span) = match parts {
            [Part::Double { parts, .. }] => return self.gives_echo_option(parts),
            [Part::Param { raw, inner, span }] => (raw, inner, *span),
            _ => return false,
        };
        let operand = self.source(operand_span(operation_of(raw), span));
        let operand = operand.replace(['\'', '"', '\\'], "");
        let first = operand.split_whitespace().next().unwrap_or_default();
        self.facts.echo_options.contains(name_of(raw))
            || !cuts(raw) && (text::is_echo_option(first) || self.gives_echo_option(inner))
    }

    /// `${x:+"$x"}` and `${x:+-o "$x"}` give no word or several, by design.
    pub(super) fn param_keeps_words(&self, raw: &str, inner: &[Part], span: Span) -> bool {
        let operation = operation_of(raw);
        let operator = posix_operator(operation).unwrap_or_default();
        if !operator.contains(['+', '-']) {
            return false;
        }
        let operand = operand_span(operation, span);
        let all_quoted = matches!(inner, [Part::Double { span, .. }]
            if span.start == operand.start && span.end == operand.end);
        operator.contains('+') && all_quoted
            || self
                .bare_operand(inner, operand)
                .contains(char::is_whitespace)
    }
}
