//! Redirects, here-documents and here-strings.

use super::{text, Editor, Res};
use crate::bash_parser::shell_ast::*;

impl Editor {
    pub(super) fn redirect(&mut self, redirect: &Redirect) -> Res<()> {
        let span = redirect.span;
        if redirect.fd.as_ref().is_some_and(|fd| fd.len() > 1) {
            return self.refuse_at(span, "a file descriptor above 9");
        }
        if let Some(heredoc) = &redirect.heredoc {
            return match heredoc.body.0.borrow().as_ref() {
                Some(body) => body.parts.iter().try_for_each(|p| self.part_in_quotes(p)),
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
        self.unsplit_word(target)?;
        let file = self.render(target.span);
        match redirect.op.as_str() {
            "&>" => self.replace(span, format!(">{file} 2>&1"), "sh has no `&>`"),
            "&>>" => self.replace(span, format!(">>{file} 2>&1"), "sh has no `&>>`"),
            ">&" | "<&" => return self.copied_descriptor(redirect, target, &file),
            _ => {}
        }
        Ok(())
    }

    fn check_target(&self, target: &Word) -> Res<()> {
        let path = target.template();
        if path.starts_with("/dev/tcp/") || path.starts_with("/dev/udp/") {
            return self.refuse_at(target.span, "a network connection through `/dev/tcp`");
        }
        let expands =
            |p: &Part| matches!(p, Part::Lit { glob: true, value, .. } if !value.starts_with('~'));
        if target.parts.iter().any(expands) {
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
        if (word.text.starts_with('~') && !home) || rest.contains("<<") {
            return self.refuse_at(span, format!("`{}`", self.source(span)));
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
        let place = redirect.body_at.get();
        let has_newline =
            !place.needs_newline || self.inserts.iter().any(|(at, _)| *at == place.at);
        let before = if has_newline { "" } else { "\n" };
        let why = "sh has no `<<<`";
        self.replace(span, format!("{fd}<<{marker}"), why);
        self.reasons.push((place.at.saturating_sub(1), why));
        self.inserts
            .push((place.at, format!("{before}{body}\n{delimiter}\n")));
        Ok(())
    }

    /// The shell does not expand `~` in a here-document.
    fn here_word(&mut self, word: &Word, home: bool) -> Res<String> {
        let text = self.here_text(&word.parts)?;
        let rest = text.strip_prefix('~').filter(|_| home);
        Ok(rest.map_or(text.clone(), |rest| format!("${{HOME}}{rest}")))
    }

    /// The parts as a here-document that expands variables has them.
    fn here_text(&mut self, parts: &[Part]) -> Res<String> {
        let mut out = String::new();
        for part in parts {
            match part {
                Part::Lit { value, .. } | Part::Single { value, .. } => {
                    out.push_str(&text::in_here_document(value));
                }
                Part::Double { parts, .. } => out.push_str(&self.here_text(parts)?),
                Part::AnsiC { raw, span } => {
                    out.push_str(&text::in_here_document(&self.ansi_c(raw, *span)?));
                }
                Part::ProcSubst { raw, span, .. } => {
                    return self.refuse_at(*span, format!("process substitution, `{raw}`"));
                }
                Part::Param { raw, .. } if raw == "$@" || raw == "${@}" => out.push_str("$*"),
                other => {
                    self.part_in_quotes(other)?;
                    out.push_str(&self.render(other.span()));
                }
            }
        }
        Ok(out)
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
