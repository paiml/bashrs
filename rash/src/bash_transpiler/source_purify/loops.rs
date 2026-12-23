//! `for ((i = 0; i < n; i++))`

use super::arith::{is_not_zero, without_blanks, Token};
use super::{Editor, Place, Res};
use crate::bash_parser::shell_ast::*;

/// What the third part of the header does to the variable.
struct Step {
    variable: String,
    /// `+` or `-`
    direction: String,
    by: String,
}

const NO_ARITH_FOR: &str = "sh has no `for (( ))` loop";

impl Editor {
    /// The loop becomes `i=-1; while i=$((i+1)); [ test ]; do`. The step comes
    /// before the test, so `continue` still takes it.
    pub(super) fn arith_for(
        &mut self,
        span: Span,
        header: Span,
        inner: &[Part],
        body: &[Node],
        place: Place,
    ) -> Res<()> {
        let source = self.source(header);
        let open = source.find("((").unwrap_or(0) + 2;
        let content = Span {
            start: header.start + open,
            end: header.end - 2,
        };
        let tokens = self.arith_tokens(content, inner)?;
        let pieces: Vec<&[Token]> = tokens.split(|t| t.is(";")).collect();
        let [first, test, step] = pieces[..] else {
            return self.refuse_at(header, format!("`{source}`"));
        };
        let start = first_value(first);
        let (Some((variable, value)), Some(step)) = (start, counting_step(step)) else {
            return self.refuse_at(header, format!("the loop `{source}`"));
        };
        if variable != step.variable {
            return self.refuse_at(header, format!("the loop `{source}`"));
        }
        self.check_change(&variable, header);
        let value = self.posix_arith(&value, header)?;
        let test = self.posix_arith(test, header)?;
        self.status_in_loop_test(&test, header)?;
        let test = if test.trim().is_empty() {
            "true".to_string()
        } else {
            is_not_zero(test.trim())
        };
        let Step { direction, by, .. } = step;
        let before = one_step_before(&value, &direction, &by);
        let mut text = format!(
            "{variable}={before}; while {variable}=$(({variable} {direction} {by})); {test}"
        );
        let after = self.src[header.end..]
            .iter()
            .find(|c| !matches!(c, ' ' | '\t'));
        if !matches!(after, Some(';' | '\n')) {
            text.push(';');
        }
        self.replace(header, text, NO_ARITH_FOR);
        self.nodes(body, Place::List)?;
        if place != Place::List {
            let one = format!("{{ {}; }}", self.render(span));
            self.replace(span, one, NO_ARITH_FOR);
        }
        Ok(())
    }
}

/// `i = VALUE`
fn first_value(tokens: &[Token]) -> Option<(String, Vec<Token>)> {
    let tokens = without_blanks(tokens);
    match &tokens[..] {
        [Token::Name(name), equals, value @ ..] if equals.is("=") && !value.is_empty() => {
            let several = value.iter().any(|t| t.is(","));
            (!several).then(|| (name.clone(), value.to_vec()))
        }
        _ => None,
    }
}

/// `i++`, `--i`, `i += 2`
fn counting_step(tokens: &[Token]) -> Option<Step> {
    let tokens = without_blanks(tokens);
    let (variable, change, by) = match &tokens[..] {
        [Token::Name(name), Token::Operator(op)] | [Token::Operator(op), Token::Name(name)]
            if op == "++" || op == "--" =>
        {
            (name, op, "1")
        }
        [Token::Name(name), Token::Operator(op), Token::Number(n)] if op == "+=" || op == "-=" => {
            (name, op, n.as_str())
        }
        _ => return None,
    };
    Some(Step {
        variable: variable.clone(),
        direction: change[..1].to_string(),
        by: by.to_string(),
    })
}

fn one_step_before(value: &str, direction: &str, by: &str) -> String {
    let decimal = |s: &str| {
        let plain = s.len() == 1 || !s.starts_with('0');
        s.parse::<i64>().ok().filter(|_| plain)
    };
    if let (Some(value), Some(by)) = (decimal(value), decimal(by)) {
        return if direction == "+" {
            value - by
        } else {
            value + by
        }
        .to_string();
    }
    let undo = if direction == "+" { "-" } else { "+" };
    let is_simple = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if is_simple {
        format!("$(({value} {undo} {by}))")
    } else {
        // The blank keeps `$((` apart from the next `(`
        format!("$(( ({value}) {undo} {by}))")
    }
}
