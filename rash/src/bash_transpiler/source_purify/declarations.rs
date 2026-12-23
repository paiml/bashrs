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

    /// As an argument of `local`; the names in `fresh` get an empty value.
    fn local(&self, fresh: &[&str]) -> String {
        if self.value.is_some() {
            return self.text();
        }
        // shellcheck takes the blank after `local x= y` for a mistake (SC1007)
        let empty = fresh.contains(&self.name.as_str());
        format!("{}{}", self.name, if empty { "=''" } else { "" })
    }
}

impl Editor {
    pub(super) fn assignment(&mut self, assign: &Assign) -> Res<()> {
        if assign.elements.is_some() || !text::is_name(&assign.name) {
            return self.refuse_at(assign.span, format!("the array `{}`", assign.name));
        }
        let value = assign.value.as_ref().map_or("", |v| v.text.as_str());
        self.check_setting(&assign.name, value, assign.span)?;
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
        // In a function, `local HOSTNAME` and `declare HOSTNAME` make a new variable
        let is_new = self.in_function && !matches!(keyword, "export" | "readonly");
        for word in names {
            if !is_new {
                self.check_name(word)?;
            }
            declared.push(self.declared(word)?);
        }
        let line = simple.argv[0].span;
        if matches!(keyword, "export" | "readonly") {
            return match flags.as_str() {
                "" | "-p" => {
                    self.survive_errors(keyword, simple);
                    Ok(())
                }
                _ => self.refuse_at(line, format!("`{keyword} {flags}`")),
            };
        }
        if keyword == "local" && !self.in_function {
            return self.refuse_at(line, "`local` outside a function");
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
        let value = source.split_once('=').map_or("", |(_, value)| value);
        self.check_setting(name, value, word.span)?;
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
        if words.is_empty() {
            self.replace(all_words(simple), ":");
            return Ok(());
        }
        // Not trimmed: the last value can end in an escaped space
        let mut text = words.join(" ");
        if !keyword.is_empty() {
            text = format!("{keyword} {text}");
        } else if declared.iter().any(|d| d.runs_command) {
            text = format!("{{ {text} || :; }}");
        }
        self.replace(all_words(simple), text);
        Ok(())
    }

    /// In dash `local x` keeps the value of the outer `x`; in bash it is unset.
    /// Both keep the value of an `x` that is local already.
    fn declare_local(&mut self, declared: &[Declared], simple: &Simple) -> Res<()> {
        let fresh = self.fresh_locals(declared, simple.argv[0].span);
        let mut unset = fresh.clone();
        unset.retain(|name| self.facts.tested_for_unset.contains(*name));
        if !unset.is_empty() {
            let words: Vec<String> = declared.iter().map(|d| d.local(&fresh)).collect();
            let (words, unset) = (words.join(" "), unset.join(" "));
            self.replace(
                all_words(simple),
                format!("{{ local {words}; unset {unset}; }}"),
            );
            return Ok(());
        }
        if simple.argv[0].text != "local" || simple.argv.len() != declared.len() + 1 {
            let words: Vec<String> = declared.iter().map(|d| d.local(&fresh)).collect();
            self.replace(all_words(simple), format!("local {}", words.join(" ")));
            return Ok(());
        }
        for (one, word) in declared.iter().zip(&simple.argv[1..]) {
            if fresh.contains(&one.name.as_str()) {
                self.replace(word.span, one.local(&fresh));
            }
        }
        Ok(())
    }
}

impl Editor {
    /// The names that become local here and get no value.
    fn fresh_locals<'d>(&mut self, declared: &'d [Declared], span: Span) -> Vec<&'d str> {
        let mut fresh = Vec::new();
        for one in declared.iter().filter(|d| text::is_name(&d.name)) {
            if self.locals.insert(one.name.clone()) && one.value.is_none() {
                fresh.push(one.name.as_str());
            }
        }
        if self.in_loop && !fresh.is_empty() {
            let names = fresh.join(" ");
            let message = format!("`local {names}` in a loop empties it each time round; bash does so only the first time. Declare it before the loop");
            self.warn_at(span, message);
        }
        fresh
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

/// The variables that a simple command sets for the rest of the script.
pub(super) fn assigned_names(simple: &Simple) -> Vec<&str> {
    let Some((command, arguments)) = simple.argv.split_first() else {
        let assigned = simple.assignments.iter();
        return assigned.map(|a| a.name.as_str()).collect();
    };
    // `NAME=value command` sets the variable for that command only
    let declares = ["export", "readonly", "declare", "typeset"];
    if !declares.contains(&command.text.as_str()) {
        return Vec::new();
    }
    let with_value = arguments.iter().filter_map(|w| w.text.split_once('='));
    with_value.map(|(name, _)| name).collect()
}
