//! Assignments and `local`, `declare`, `export`, `readonly`.

use super::{text, Editor, Res};
use crate::bash_parser::shell_ast::*;

/// One `name` or `name=value` of a declaration, translated.
struct Declared {
    name: String,
    value: Option<String>,
    /// The value runs a command, whose failure the declaration hides
    runs_command: bool,
}

impl Declared {
    fn text(&self) -> String {
        format!(
            "{}={}",
            self.name,
            self.value.as_deref().unwrap_or_default()
        )
    }
}

impl Editor {
    pub(super) fn assignment(&mut self, assign: &Assign) -> Res<()> {
        if assign.elements.is_some() || !text::is_name(&assign.name) {
            return self.refuse_at(assign.span, format!("the array `{}`", assign.name));
        }
        if let Some(value) = &assign.value {
            self.unsplit_word(value)?;
        }
        if assign.append {
            let value = assign.value.as_ref().map(|v| self.render(v.span));
            let value = value.unwrap_or_default();
            let name = &assign.name;
            self.replace(assign.span, format!("{name}=\"${{{name}-}}\"{value}"));
        }
        Ok(())
    }

    /// `declare`, `typeset`, `local`, `export` or `readonly`.
    pub(super) fn declaration(&mut self, keyword: &str, simple: &Simple) -> Res<()> {
        let is_flag = |w: &&Word| w.text.starts_with(['-', '+']);
        let arguments = &simple.argv[1..];
        let flags: String = arguments
            .iter()
            .take_while(is_flag)
            .map(|w| w.text.as_str())
            .collect();
        let names = &arguments[arguments.iter().take_while(is_flag).count()..];
        let mut declared = Vec::new();
        for word in names {
            declared.push(self.declared(word)?);
        }
        let line = simple.argv[0].span;
        if matches!(keyword, "export" | "readonly") {
            return match flags.as_str() {
                "" | "-p" => Ok(()),
                _ => self.refuse_at(line, format!("`{keyword} {flags}`")),
            };
        }
        if keyword == "local" && !flags.is_empty() {
            return self.refuse_at(line, format!("`local {flags}`"));
        }
        let new_keyword = self.posix_keyword(keyword, &flags, line)?;
        self.declare_as(new_keyword, &declared, simple)
    }

    fn declared(&mut self, word: &Word) -> Res<Declared> {
        let source = word.text.as_str();
        let (name, has_value) = match source.split_once('=') {
            Some((name, _)) => (name, true),
            None => (source, false),
        };
        let is_array =
            matches!(&word.parts[..], [Part::Param { raw, .. }] if !raw.starts_with('$'));
        if is_array || name.contains('[') {
            return self.refuse_at(word.span, format!("the array `{name}`"));
        }
        if name.ends_with('+') {
            return self.refuse_at(word.span, format!("`{source}` in a declaration"));
        }
        if !text::is_name(name) {
            // `export "$name=1"`, `local "$@"`
            self.unsplit_word(word)?;
            return Ok(Declared {
                name: self.render(word.span),
                value: None,
                runs_command: false,
            });
        }
        self.unsplit_word(word)?;
        let rendered = self.render(word.span);
        Ok(Declared {
            name: name.to_string(),
            value: has_value.then(|| rendered[name.len() + 1..].to_string()),
            runs_command: source.contains("$(") || source.contains('`'),
        })
    }

    fn posix_keyword(&self, keyword: &str, flags: &str, span: Span) -> Res<&'static str> {
        let global = flags.contains('g');
        let rest: String = flags.chars().filter(|c| !matches!(c, '-' | 'g')).collect();
        match (rest.as_str(), self.in_function && !global) {
            ("", true) => Ok("local"),
            ("", false) if keyword == "local" => Ok("local"),
            ("", false) => Ok(""),
            ("x", false) => Ok("export"),
            ("r", false) => Ok("readonly"),
            _ => self.refuse_at(span, format!("`{keyword} {flags}`")),
        }
    }

    fn declare_as(&mut self, keyword: &str, declared: &[Declared], simple: &Simple) -> Res<()> {
        if declared.is_empty() {
            return self.refuse_at(simple.argv[0].span, "listing declarations");
        }
        let all_named = declared.iter().all(|d| text::is_name(&d.name));
        if keyword == "local" {
            return self.declare_local(declared, simple);
        }
        if !all_named {
            return self.refuse_at(simple.argv[0].span, format!("`{}`", simple.argv[0].text));
        }
        let mut words = Vec::new();
        for one in declared {
            match (&one.value, keyword) {
                (Some(_), _) => words.push(one.text()),
                (None, "") => {}
                (None, _) => words.push(one.name.clone()),
            }
        }
        let mut text = [&[keyword.to_string()], &words[..]].concat().join(" ");
        if words.is_empty() {
            text = ":".to_string();
        } else if keyword.is_empty() && declared.iter().any(|d| d.runs_command) {
            text = format!("{{ {} || :; }}", text.trim());
        }
        self.replace(all_words(simple), text.trim());
        Ok(())
    }

    /// In dash `local x` keeps the value of the outer `x`; in bash it is unset.
    fn declare_local(&mut self, declared: &[Declared], simple: &Simple) -> Res<()> {
        if simple.argv[0].text != "local" || simple.argv.len() != declared.len() + 1 {
            let words: Vec<String> = declared.iter().map(Declared::text).collect();
            self.replace(all_words(simple), format!("local {}", words.join(" ")));
            return Ok(());
        }
        for (one, word) in declared.iter().zip(&simple.argv[1..]) {
            if one.value.is_none() && text::is_name(&one.name) {
                self.replace(word.span, one.text());
            }
        }
        Ok(())
    }
}

/// From the command name to its last argument.
fn all_words(simple: &Simple) -> Span {
    let first = simple.argv.first().map(|w| w.span).unwrap_or_default();
    Span {
        start: first.start,
        end: simple.argv.last().map_or(first.end, |w| w.span.end),
    }
}
