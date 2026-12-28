//! Faithful syntax tree for `bashrs parse`.
//!
//! The older `BashAst` in `ast.rs` is built for transpilation and is lossy: it
//! drops here-documents, keeps quoted words as bare literals, and flattens
//! `$(...)` to a string. This tree keeps every construct that can run a command,
//! so a consumer can ask "which commands does this script run?" and get an answer
//! derived from the tree rather than from a second hand-kept list.

use serde::{Serialize, Serializer};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A part of the input the parser could not model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unparsed {
    pub line: usize,
    pub reason: String,
    /// The parser of bashrs has no place for it, or only a string of the script is at fault. A shell
    /// may well read the script.
    #[serde(skip)]
    pub is_limit: bool,
}

/// Where a piece of the script sits, as character offsets. It is left out of the
/// JSON of `bashrs parse`; `purify` uses it to edit the script in place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// A slot filled after the node holding it is built (here-document bodies are
/// read at the next newline, after the redirect that names them).
#[derive(Debug, Clone)]
pub struct Shared<T>(pub Rc<RefCell<T>>);

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.borrow().serialize(s)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Word {
    /// The word exactly as written in the source.
    pub text: String,
    pub line: usize,
    pub parts: Vec<Part>,
    #[serde(skip)]
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Part {
    /// Unquoted literal with escapes removed. `glob` is set when the shell would
    /// expand it (`*`, `?`, `[`, brace lists, leading `~`).
    Lit {
        value: String,
        glob: bool,
        #[serde(skip)]
        span: Span,
    },
    Single {
        value: String,
        #[serde(skip)]
        span: Span,
    },
    Double {
        parts: Vec<Part>,
        #[serde(skip)]
        span: Span,
    },
    AnsiC {
        raw: String,
        #[serde(skip)]
        span: Span,
    },
    /// `$x`, `${...}`; `inner` holds expansions nested inside the braces.
    Param {
        raw: String,
        inner: Vec<Part>,
        #[serde(skip)]
        span: Span,
    },
    Arith {
        raw: String,
        inner: Vec<Part>,
        #[serde(skip)]
        span: Span,
    },
    CmdSubst {
        raw: String,
        backtick: bool,
        /// What the backquotes hold, without the escapes. Empty for `$( )`.
        #[serde(skip)]
        command: String,
        body: Vec<Node>,
        #[serde(skip)]
        span: Span,
    },
    ProcSubst {
        raw: String,
        dir: String,
        body: Vec<Node>,
        #[serde(skip)]
        span: Span,
    },
}

impl Part {
    pub fn is_static(&self) -> bool {
        match self {
            Part::Lit { glob, .. } => !glob,
            Part::Single { .. } => true,
            Part::Double { parts, .. } => parts.iter().all(Part::is_static),
            _ => false,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Part::Lit { span, .. }
            | Part::Single { span, .. }
            | Part::Double { span, .. }
            | Part::AnsiC { span, .. }
            | Part::Param { span, .. }
            | Part::Arith { span, .. }
            | Part::CmdSubst { span, .. }
            | Part::ProcSubst { span, .. } => *span,
        }
    }

    pub(crate) fn value_into(&self, out: &mut String) {
        match self {
            Part::Lit { value, .. } | Part::Single { value, .. } => out.push_str(value),
            Part::Double { parts, .. } => parts.iter().for_each(|p| p.value_into(out)),
            _ => {}
        }
    }

    fn template_into(&self, out: &mut String) {
        match self {
            Part::Lit { value, .. } | Part::Single { value, .. } => out.push_str(value),
            Part::Double { parts, .. } => parts.iter().for_each(|p| p.template_into(out)),
            Part::AnsiC { raw, .. }
            | Part::Param { raw, .. }
            | Part::Arith { raw, .. }
            | Part::CmdSubst { raw, .. }
            | Part::ProcSubst { raw, .. } => out.push_str(raw),
        }
    }
}

impl Word {
    pub fn is_static(&self) -> bool {
        self.parts.iter().all(Part::is_static)
    }

    /// The word after quote removal, when nothing in it expands.
    pub fn value(&self) -> Option<String> {
        self.is_static().then(|| self.literal())
    }

    /// The text of the word without quotes and without its expansions.
    pub fn literal(&self) -> String {
        let mut s = String::new();
        self.parts.iter().for_each(|p| p.value_into(&mut s));
        s
    }

    /// The text a nested shell would receive: quotes removed, expansions kept
    /// as written so the nested parse still sees them.
    pub fn template(&self) -> String {
        let mut s = String::new();
        self.parts.iter().for_each(|p| p.template_into(&mut s));
        s
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Node {
    #[serde(flatten)]
    pub kind: Kind,
    pub line: usize,
    pub end_line: usize,
    #[serde(skip)]
    pub span: Span,
}

impl Node {
    /// A loop of any kind
    pub fn is_loop(&self) -> bool {
        matches!(
            self.kind,
            Kind::Loop { .. } | Kind::For { .. } | Kind::Select { .. } | Kind::ArithFor { .. }
        )
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Simple(Simple),
    Pipeline {
        negated: bool,
        timed: bool,
        stages: Vec<Node>,
        /// The `|&` operators among the pipes
        #[serde(skip)]
        both: Vec<Span>,
    },
    AndOr {
        op: String,
        left: Box<Node>,
        right: Box<Node>,
    },
    Background {
        body: Box<Node>,
    },
    Subshell {
        body: Vec<Node>,
    },
    Group {
        body: Vec<Node>,
    },
    If {
        cond: Vec<Node>,
        then_body: Vec<Node>,
        elifs: Vec<Elif>,
        else_body: Option<Vec<Node>>,
    },
    Loop {
        until: bool,
        cond: Vec<Node>,
        body: Vec<Node>,
    },
    For {
        var: String,
        items: Option<Vec<Word>>,
        body: Vec<Node>,
    },
    Select {
        var: String,
        items: Option<Vec<Word>>,
        body: Vec<Node>,
    },
    Case {
        word: Word,
        arms: Vec<Arm>,
    },
    Function {
        name: String,
        body: Box<Node>,
        /// From the start up to the body
        #[serde(skip)]
        header: Span,
    },
    Coproc {
        name: Option<String>,
        body: Box<Node>,
    },
    ArithCmd {
        inner: Vec<Part>,
    },
    ArithFor {
        inner: Vec<Part>,
        body: Vec<Node>,
        /// `for ((...))`
        #[serde(skip)]
        header: Span,
    },
    Cond {
        words: Vec<Word>,
    },
    Redirected {
        body: Box<Node>,
        redirects: Vec<Redirect>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct Elif {
    pub cond: Vec<Node>,
    pub body: Vec<Node>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Arm {
    pub patterns: Vec<Word>,
    pub body: Vec<Node>,
    pub terminator: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Simple {
    pub argv: Vec<Word>,
    pub assignments: Vec<Assign>,
    pub redirects: Vec<Redirect>,
    /// Leading wrappers (`sudo`, `env`, ...) peeled off `argv`.
    pub wrappers: Vec<Wrapper>,
    /// Index into `argv` of the command the wrappers run.
    pub exec_index: usize,
    /// Scripts the command passes to a nested shell (`sh -c`, `eval`), parsed.
    pub embedded: Vec<Embedded>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Embedded {
    pub kind: String,
    pub shell: String,
    pub nodes: Vec<Node>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Wrapper {
    pub name: String,
    pub args: Vec<String>,
    pub assignments: Vec<String>,
    /// The wrapper appends words read from stdin to the command (`xargs`).
    pub stdin_args: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Assign {
    pub name: String,
    pub append: bool,
    pub value: Option<Word>,
    pub elements: Option<Vec<Word>>,
    #[serde(skip)]
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct Redirect {
    pub fd: Option<String>,
    pub op: String,
    pub target: Option<Word>,
    pub heredoc: Option<Heredoc>,
    #[serde(skip)]
    pub span: Span,
    /// For `<<<`: where a here-document would put its body
    #[serde(skip)]
    pub body_at: Rc<Cell<BodyAt>>,
}

/// The place for a here-document body, and whether a newline must come first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BodyAt {
    pub at: usize,
    pub needs_newline: bool,
    /// A `$( )` puts a line break between the operator and the body. bash and
    /// dash skip it, busybox and shellcheck look for the body there.
    pub split: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Heredoc {
    pub delimiter: String,
    pub expand: bool,
    pub strip_tabs: bool,
    pub body: Shared<Option<HeredocBody>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HeredocBody {
    pub line: usize,
    pub lines: usize,
    pub parts: Vec<Part>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(parts: Vec<Part>) -> Word {
        Word {
            text: String::new(),
            line: 1,
            parts,
            span: Span::default(),
        }
    }

    fn lit(value: &str, glob: bool) -> Part {
        Part::Lit {
            value: value.to_string(),
            glob,
            span: Span::default(),
        }
    }

    fn param(raw: &str) -> Part {
        Part::Param {
            raw: raw.to_string(),
            inner: Vec::new(),
            span: Span::default(),
        }
    }

    #[test]
    fn value_concatenates_literal_single_and_double_quoted_parts() {
        let w = word(vec![
            lit("echo", false),
            Part::Single {
                value: "x y".to_string(),
                span: Span::default(),
            },
            Part::Double {
                parts: vec![lit("z", false)],
                span: Span::default(),
            },
        ]);
        assert!(w.is_static());
        assert_eq!(w.value(), Some("echox yz".to_string()));
    }

    #[test]
    fn glob_literal_is_not_static_and_has_no_value() {
        let w = word(vec![lit("*.rs", true)]);
        assert!(!w.is_static());
        assert_eq!(w.value(), None);
    }

    #[test]
    fn double_quoted_expansion_makes_the_word_dynamic() {
        let w = word(vec![Part::Double {
            parts: vec![lit("a", false), param("$x")],
            span: Span::default(),
        }]);
        assert!(!w.is_static());
        assert_eq!(w.value(), None);
    }

    #[test]
    fn word_is_static_only_when_every_part_is_static() {
        let dynamic_last = word(vec![lit("a", false), param("$x")]);
        assert!(!dynamic_last.is_static());
        assert_eq!(dynamic_last.value(), None);

        let dynamic_first = word(vec![param("$y"), lit("b", false)]);
        assert!(!dynamic_first.is_static());
        assert_eq!(dynamic_first.value(), None);

        let all_static = word(vec![
            lit("a", false),
            Part::Single {
                value: "b".to_string(),
                span: Span::default(),
            },
        ]);
        assert!(all_static.is_static());
        assert_eq!(all_static.value(), Some("ab".to_string()));
    }

    #[test]
    fn template_keeps_expansions_as_written() {
        let w = word(vec![lit("a", false), param("$x")]);
        assert_eq!(w.template(), "a$x");
        assert_eq!(w.literal(), "a");
    }
}
