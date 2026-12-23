//! Redirects, here-documents and here-strings.

use super::own_text::is_the_script;
use super::params::{is_all_arguments, split, Expansion, Quoting};
use super::{text, Editor, Joins, Res};
use crate::bash_parser::shell_ast::*;

impl Editor {
    pub(super) fn redirect(&mut self, redirect: &Redirect) -> Res<()> {
        let span = redirect.span;
        if redirect.fd.as_ref().is_some_and(|fd| fd.len() > 1) {
            return self.refuse_at(span, "a file descriptor above 9");
        }
        if let Some(heredoc) = &redirect.heredoc {
            return match heredoc.body.0.borrow().as_ref() {
                Some(body) => {
                    self.refuse_both_lists(&body.parts)?;
                    self.joining(Joins::HereDocument, |editor| {
                        let mut parts = body.parts.iter();
                        parts.try_for_each(|p| editor.part_in_quotes(p))
                    })
                }
                None => Ok(()),
            };
        }
        let Some(target) = &redirect.target else {
            return Ok(());
        };
        if redirect.op == "<<<" {
            return self.here_string(redirect, target);
        }
        self.check_target(target)?;
        if redirect.op == "<" && is_the_script(target) {
            self.own_text.push(self.line_at(target.span.start));
        }
        self.unsplit_word(target)?;
        if !redirect.op.ends_with("&") {
            self.warn_of_ambiguous_target(target);
        }
        let file = self.render(target.span);
        if redirect.op.starts_with("&>") {
            self.warn_of_bash_syntax(span, &format!("`{}`", redirect.op));
        }
        match redirect.op.as_str() {
            "&>" => self.replace(span, format!(">{file} 2>&1"), "sh has no `&>`"),
            "&>>" => self.replace(span, format!(">>{file} 2>&1"), "sh has no `&>>`"),
            ">&" | "<&" => return self.copied_descriptor(redirect, target, &file),
            _ => {}
        }
        Ok(())
    }

    /// bash splits `$f` in `>$f`, and does not run the command if that gives two words.
    fn warn_of_ambiguous_target(&mut self, target: &Word) {
        if self.as_written {
            return;
        }
        let can_split = |part: &Part| match part {
            Part::Double { parts, .. } => parts.iter().any(is_all_arguments),
            _ => matches!(part, Part::Param { .. } | Part::CmdSubst { .. }),
        };
        if !self.facts.is_sh && target.parts.iter().any(can_split) {
            let message = format!("`{}` is now always one word; if its value has a blank or a `*`, bash reports an ambiguous redirect", target.text);
            self.warn_at(target.span, message);
        }
    }

    /// When a script stops inside `{ ...; } >f`, bash runs the EXIT trap with
    /// the redirect still in place. dash undoes the redirect first.
    pub(super) fn warn_of_trap_output(&mut self, body: &Node, redirects: &[Redirect]) {
        // The trap of a script does not run when a subshell of it stops
        let same_shell = !matches!(body.kind, Kind::Subshell { .. });
        let output = redirects.iter().find(|r| r.op.contains('>'));
        if let Some(redirect) = output.filter(|_| same_shell && self.facts.may_print_when_stopped())
        {
            let message = "if the script stops inside this block, what the EXIT trap prints \
                           goes to the output of the script, not to this redirect";
            self.warn_at(redirect.span, message);
        }
    }

    /// Where a here-document also has `$@`, bash loses blanks in what `$*` gives.
    fn refuse_both_lists(&self, body: &[Part]) -> Res<()> {
        let found = variables(body);
        let is = |raw: &str, name: char| raw.trim_start_matches(['$', '{']).starts_with(name);
        let star = found.iter().find(|(raw, _)| is(raw, '*'));
        match star {
            Some((_, span)) if !self.facts.is_sh && found.iter().any(|(raw, _)| is(raw, '@')) => {
                self.refuse_at(*span, "`$*` and `$@` in one here-document")
            }
            _ => Ok(()),
        }
    }

    /// If a value in the text of a here-document is missing, bash ends the script.
    /// sh goes on where it runs the command itself, as `read` or a block.
    pub(super) fn missing_values(&mut self, redirects: &[Redirect]) -> Res<()> {
        if self.facts.is_sh {
            return Ok(());
        }
        let mut params = Vec::new();
        for redirect in redirects {
            if let Some(heredoc) = &redirect.heredoc {
                let body = heredoc.body.0.borrow();
                params.extend(body.iter().flat_map(|body| variables(&body.parts)));
            } else if redirect.op == "<<<" {
                params.extend(
                    redirect
                        .target
                        .iter()
                        .flat_map(|word| variables(&word.parts)),
                );
            }
        }
        for (raw, span) in params {
            let Some(expansion) = split(&raw) else {
                continue;
            };
            if expansion.operation.starts_with('?') || expansion.operation.starts_with(":?") {
                let what = "in the text of a here-document, where sh goes on";
                return self.refuse_at(span, format!("`{raw}` {what}"));
            }
            if self.ends_if_unset(&expansion) {
                let what = format!(
                    "if `{raw}` is not set, `set -u` ends the script here in bash; sh prints \
                     the error and goes on"
                );
                self.warn_at(span, what);
            }
        }
        Ok(())
    }

    /// Whether the script may never set this variable, and only `set -u` finds that.
    fn ends_if_unset(&self, e: &Expansion<'_>) -> bool {
        let is_name = e.name.chars().all(is_name_char) && e.name != "0";
        let has_default = e.operation.contains(['-', '+', '=']);
        let only_nounset = self.facts.sets_nounset && !self.facts.sets_errexit;
        only_nounset && is_name && !has_default && !self.facts.assigned.contains(e.name)
    }

    fn check_target(&self, target: &Word) -> Res<()> {
        let path = target.template();
        if path.starts_with("/dev/tcp/") || path.starts_with("/dev/udp/") {
            return self.refuse_at(target.span, "a network connection through `/dev/tcp`");
        }
        let expands =
            |p: &Part| matches!(p, Part::Lit { glob: true, value, .. } if !value.starts_with('~'));
        if target.parts.iter().any(expands) || self.has_wildcard(target) {
            return self.refuse_at(
                target.span,
                format!("the pattern `{}` as a file name", target.text),
            );
        }
        Ok(())
    }

    /// `2>&1`, `>&-`, or bash's `>&file`
    fn copied_descriptor(&mut self, redirect: &Redirect, target: &Word, file: &str) -> Res<()> {
        let span = redirect.span;
        let Some(value) = target.value() else {
            if !self.facts.is_sh {
                let message = format!("if `{}` is not a number, this ends the script in sh; bash writes to a file with that name", target.text);
                self.warn_at(span, message);
            }
            return Ok(());
        };
        let digits = value.chars().all(|c| c.is_ascii_digit());
        if value == "-" || (digits && value.len() == 1) {
            return Ok(());
        }
        if redirect.op == ">&" && redirect.fd.is_none() && !digits && !value.ends_with('-') {
            self.replace(
                span,
                format!(">{file} 2>&1"),
                "in sh, only a number can follow `>&`",
            );
            return Ok(());
        }
        self.refuse_at(span, format!("the redirect `{}`", self.source(span)))
    }

    /// `<<< word` becomes a here-document.
    fn here_string(&mut self, redirect: &Redirect, word: &Word) -> Res<()> {
        let span = redirect.span;
        let rest = self.src[span.end..].iter().take_while(|c| **c != '\n');
        let rest: String = rest.collect::<String>().replace("<<<", "");
        let home = is_home(word);
        if self.has_other_home(word, home) || rest.contains("<<") {
            return self.refuse_at(span, format!("`{}`", self.source(span)));
        }
        let place = redirect.body_at.get();
        if place.split {
            let what = "on one line with a `$( )` that gets a line break";
            return self.refuse_at(span, format!("`{}` {what}", self.source(span)));
        }
        let fd = redirect.fd.clone().unwrap_or_default();
        let is_fixed = |p: &Part| p.is_static() || matches!(p, Part::Lit { .. });
        let fixed = !home && word.parts.iter().all(is_fixed);
        let body = if fixed {
            word.template()
        } else {
            self.here_word(word, home)?
        };
        let delimiter = unused_delimiter(&body);
        let marker = if fixed {
            format!("'{delimiter}'")
        } else {
            delimiter.clone()
        };
        let has_newline = !place.needs_newline || self.inserts.contains_key(&place.at);
        let before = if has_newline { "" } else { "\n" };
        let why = "sh has no `<<<`";
        self.replace(span, format!("{fd}<<{marker}"), why);
        self.reasons.push((place.at.saturating_sub(1), why));
        let added = self.inserts.entry(place.at).or_default();
        added.push_str(&format!("{before}{body}\n{delimiter}\n"));
        Ok(())
    }

    /// `~user` and `a:~`: bash has a directory in their place.
    fn has_other_home(&self, word: &Word, home: bool) -> bool {
        let is_text = |p: &&Part| matches!(p, Part::Lit { .. });
        let mut texts = word.parts.iter().filter(is_text);
        word.text.starts_with('~') && !home || texts.any(|p| self.source(p.span()).contains(":~"))
    }

    /// The shell does not expand `~` in a here-document.
    fn here_word(&mut self, word: &Word, home: bool) -> Res<String> {
        let text = self.joining(Joins::HereDocument, |e| e.here_text(&word.parts))?;
        let rest = text.strip_prefix('~').filter(|_| home);
        Ok(rest.map_or(text.clone(), |rest| format!("${{HOME}}{rest}")))
    }

    /// The parts as a here-document that expands variables has them.
    fn here_text(&mut self, parts: &[Part]) -> Res<String> {
        let mut out = String::new();
        // Where the last part starts, and whether a character would join its name
        let mut last: (usize, fn(char) -> bool) = (0, |_| false);
        for (part, quoted) in unquoted(parts, false) {
            let text = self.quoting(quoted, |e| e.here_part(part, quoted))?;
            if text.is_empty() {
                continue;
            }
            // `"$y"a` has no quotes here to end the name
            let (dollar, joins) = last;
            if text.starts_with(joins) {
                out.insert(dollar + 1, '{');
                out.push('}');
            }
            last = (out.len(), joins_name(&text));
            out.push_str(&text);
        }
        Ok(out)
    }

    /// `quoted`: whether the part was between double quotes.
    fn here_part(&mut self, part: &Part, quoted: bool) -> Res<String> {
        match part {
            Part::Lit { value, .. } | Part::Single { value, .. } => {
                Ok(text::in_here_document(value))
            }
            Part::AnsiC { raw, span } => Ok(text::in_here_document(&self.ansi_c(raw, *span)?)),
            Part::ProcSubst { raw, span, .. } => {
                self.refuse_at(*span, format!("process substitution, `{raw}`"))
            }
            Part::Param { raw, inner, span } if !quoted => {
                let param = self.param(raw, inner, *span, Quoting::GetsQuotes)?;
                self.replace_if_changed(*span, param);
                Ok(self.render(*span))
            }
            other => {
                self.part_in_quotes(other)?;
                Ok(self.render(other.span()))
            }
        }
    }
}

/// Each `$x` and `${...}` in the text of a here-document
fn variables(parts: &[Part]) -> Vec<(String, Span)> {
    let mut found = Vec::new();
    for part in parts {
        match part {
            Part::Double { parts, .. } => found.extend(variables(parts)),
            Part::Param { raw, inner, span } => {
                found.push((raw.clone(), *span));
                found.extend(variables(inner));
            }
            _ => {}
        }
    }
    found
}

/// The parts, with those inside double quotes (`true`) in place of the quotes.
fn unquoted<'a>(parts: &'a [Part], quoted: bool) -> Vec<(&'a Part, bool)> {
    let inner = |part: &'a Part| match part {
        Part::Double { parts, .. } => unquoted(parts, true),
        other => vec![(other, quoted)],
    };
    parts.iter().flat_map(inner).collect()
}

fn is_name_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

/// Which characters after this expansion would be read as more of its name: `$ya` is
/// another variable. `$17` is `$1` and a 7, but is written `${1}7` everywhere.
pub(super) fn joins_name(text: &str) -> fn(char) -> bool {
    let name = text.strip_prefix('$').unwrap_or_default();
    match name.chars().next() {
        Some('0'..='9') => |c| c.is_ascii_digit(),
        Some('_' | 'a'..='z' | 'A'..='Z') => is_name_char,
        _ => |_| false,
    }
}

fn unused_delimiter(body: &str) -> String {
    let mut delimiter = "EOF".to_string();
    while body.lines().any(|line| line == delimiter) {
        delimiter.push('_');
    }
    delimiter
}

/// `~` or `~/…`, but not `~name`
fn is_home(word: &Word) -> bool {
    word.text == "~" || word.text.starts_with("~/")
}
