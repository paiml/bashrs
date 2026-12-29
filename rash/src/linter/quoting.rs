//! Quote-region analysis, shared by every lint rule.
//!
//! GH-226: the shell-syntax rules see a flat stream of physical lines with no
//! notion of where a string literal begins and ends, so they match against the
//! *contents* of quoted strings. Any script containing a regex — which is most
//! non-trivial shell — gets spurious findings, and several of them are
//! `Severity::Error`, so they fail gates rather than merely reporting:
//!
//! ```sh
//! export PATTERN="PMAT-[0-9]{4}"   # SC1020: "missing space before closing ]"
//! grep "^Diff in" file.txt         # SC1035: "missing space after 'in' keyword"
//! ```
//!
//! Neither `]` nor `in` is shell syntax there. This module resolves quoting
//! once, up front, so those rules can be applied to *code* only.
//!
//! ## What counts as literal
//!
//! - `'...'` — the text between the quotes; no escapes inside. The quote
//!   characters themselves are boundaries, not content: rules that tokenise on
//!   them (here-strings, `SC1044`) must keep seeing them.
//! - `"..."` — literal, **except** `$(...)`, `${...}` and backticks, which are
//!   code and stay lintable. This matters: in
//!   `echo "[$(date '+%H:%M')] started"` the brackets and the `+%H:%M` are text
//!   while `date` is a real command.
//! - heredoc bodies — data, not shell syntax. (Quoted-delimiter bodies are
//!   already dropped wholesale by [`crate::linter::heredoc`]; marking them here
//!   too is harmless. Unquoted bodies undergo expansion and are deliberately
//!   still linted by GH-217, but they contain no *syntax* for the rules in
//!   [`QUOTE_SENSITIVE_RULES`] to find.)
//! - trailing comments — `cmd # [0-9]` is a note, not a test expression.
//!
//! ## What does not
//!
//! Backslash escapes outside quotes, and the expansions listed above, are code.
//!
//! Applied once where diagnostics are aggregated, as with the heredoc and
//! embedded-program filters — a per-rule fix cannot generalise, and the next
//! line-oriented rule would reintroduce the bug.

/// A scanner context. The stack's top decides whether a byte is literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    /// Inside `'...'`.
    Single,
    /// Inside `"..."`.
    Double,
    /// Inside `` `...` `` — code.
    Backtick,
    /// Inside `$( ... )` or a nested `( ... )` — code.
    Paren,
    /// Inside `${ ... }` — code.
    Brace,
    /// Inside `$(( ... ))` or a bare `(( ... ))` — code, and `<<` there is a
    /// left shift, not a heredoc.
    Arith,
    /// A grouping `( ... )` inside arithmetic: `<<` there is still a shift.
    ArithParen,
    /// Inside `$'...'` — literal, but `\'` is an escape, unlike `'...'`.
    Ansi,
    /// Between `case … in` and `esac` — code. Tracked only so a pattern's `)`
    /// is not mistaken for the close of an enclosing `$( … )`.
    Case,
}

/// Which kind of quote was left open (GH-272).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteKind {
    /// `'...'` or `$'...'`.
    Single,
    /// `"..."` or `$"..."`.
    Double,
}

/// A quote opened somewhere in the file and never closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnterminatedQuote {
    pub kind: QuoteKind,
    /// 1-indexed line the quote character is on.
    pub line: usize,
    /// 1-indexed column of the quote character.
    pub col: usize,
}

/// A pending or in-progress heredoc body.
#[derive(Debug, Clone)]
struct Heredoc {
    delim: String,
    /// `<<-` strips leading tabs from the terminator.
    strip_tabs: bool,
    /// `<<'X'` / `<<"X"` — the body is literal text with no expansion.
    quoted: bool,
    /// 1-indexed line the body starts on, for the unterminated fail-safe.
    body_start: usize,
    /// Context-stack depth at the opener. The body begins at the first line
    /// start where the stack is back to this depth: a `$(`, `${`, `$((` or
    /// quote opened after the `<<EOF` on the same logical line must close first.
    depth: usize,
}

/// What one physical line is to the shell, for readers of the whole file (#1456).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LineLayout {
    /// The line continues the one before it: a quote, a substitution, a `\`, `|`, `&&` or
    /// a here-document is still open where it starts.
    pub(crate) joins: bool,
    /// A quote, substitution, arithmetic, or here-document body is open at line start.
    pub(crate) open_construct: bool,
    /// The line ends in a `\` that continues it.
    pub(crate) continued: bool,
    /// 0-based byte offset of the `#` that starts a comment.
    pub(crate) comment: Option<usize>,
    pub(crate) heredoc: HeredocLine,
}

/// The part of a here-document that a line is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum HeredocLine {
    #[default]
    None,
    /// A body line that the shell expands.
    Expands,
    /// A body line behind a quoted delimiter.
    Literal,
    /// The line with the delimiter.
    End,
}

/// Column ranges, per line, that are inside a string literal.
///
/// Columns are 1-indexed byte offsets within the line, matching the spans the
/// rules produce.
#[derive(Debug, Default, Clone)]
pub struct QuotedRegions {
    /// Indexed by `line - 1`; each entry is a sorted list of inclusive
    /// `(start_col, end_col)` ranges.
    per_line: Vec<Vec<(usize, usize)>>,
    any: bool,
    /// The same shape for text that can never expand (bashrs#362) — see
    /// [`mask_inert`]. Always a subset of `per_line`.
    inert_per_line: Vec<Vec<(usize, usize)>>,
    /// 1-indexed lines inside a body whose delimiter was quoted. Those bodies
    /// are literal text by definition, so every rule is dropped there — see
    /// [`quoted_heredoc_lines`].
    quoted_heredoc: std::collections::HashSet<usize>,
    /// 1-indexed lines inside ANY heredoc body, quoted delimiter or not.
    ///
    /// An unquoted body still undergoes expansion, so it is not wholly literal
    /// — but it is never shell SYNTAX, and it is not a comment of *this*
    /// script either. See [`heredoc_body_lines`].
    heredoc_body: std::collections::HashSet<usize>,
    /// A quote opened and never closed. See [`unterminated_quote`].
    unterminated: Option<UnterminatedQuote>,
    /// 0-based line where an unclosed construct or heredoc began, if any.
    unclosed_from: Option<usize>,
    /// Indexed by `line - 1`.
    layout: Vec<LineLayout>,
}

impl QuotedRegions {
    /// Resolve the quoting of an entire script in one pass.
    pub fn analyze(source: &str) -> Self {
        let mut scanner = Scanner::default();
        let mut per_line = Vec::new();
        let mut inert_per_line = Vec::new();
        let mut any = false;
        let mut layout: Vec<LineLayout> = Vec::new();

        for (idx, line) in source.lines().enumerate() {
            scanner.line_no = idx + 1;
            let ranges = coalesce(&scanner.scan_line(line));
            layout.push(scanner.layout);
            any |= !ranges.is_empty();
            per_line.push(ranges);
            inert_per_line.push(coalesce(&scanner.inert));
        }

        // Fail-safe: a region that never closes means everything after it was
        // masked on a guess. Discard that part of the mask rather than let the
        // rules go blind for the rest of the file — an unterminated quote is
        // SC1078's finding and an unterminated heredoc is SC1044's, and neither
        // is in the allowlist.
        let mut discard_at = scanner.quote_open_at;
        if let Some(open) = scanner.body.as_ref() {
            // A heredoc still open at EOF never had a terminator. Its body was
            // a guess, so neither mask it nor report it as a heredoc body.
            let from = (open.body_start, 1);
            discard_at = Some(min_position(discard_at, from));
            scanner
                .quoted_heredoc
                .retain(|line| *line < open.body_start);
            scanner.heredoc_body.retain(|line| *line < open.body_start);
        }
        if let Some((line, col)) = discard_at {
            discard_from(&mut per_line, line, col);
            discard_from(&mut inert_per_line, line, col);
            any = per_line.iter().any(|ranges| !ranges.is_empty());
        }
        // The same fail-safe for the layout: nothing after a construct that never closes is
        // read as a part of it.
        let open_line = scanner.construct_open_at;
        let heredoc_line = scanner.body.as_ref().map(|open| open.body_start - 1);
        let unclosed_from = open_line.into_iter().chain(heredoc_line).min();
        if let Some(line) = unclosed_from {
            layout
                .iter_mut()
                .skip(line)
                .for_each(|l| *l = LineLayout::default());
        }

        Self {
            layout,
            per_line,
            any,
            inert_per_line,
            quoted_heredoc: scanner.quoted_heredoc,
            heredoc_body: scanner.heredoc_body,
            // A quote still on the stack at EOF was never closed. Read off the
            // same state the fail-safe above uses, so the mask and the finding
            // can never disagree about whether the file is well-quoted.
            unterminated: scanner
                .quote_open_at
                .zip(scanner.quote_open_kind)
                .map(|((line, col), kind)| UnterminatedQuote { kind, line, col }),
            unclosed_from,
        }
    }

    /// Is the 1-indexed `(line, col)` position inside a string literal?
    #[contract("linter-lexer-context-v1", equation = "literal")]
    pub fn is_literal(&self, line: usize, col: usize) -> bool {
        let Some(ranges) = line.checked_sub(1).and_then(|i| self.per_line.get(i)) else {
            return false;
        };
        ranges.iter().any(|&(s, e)| col >= s && col <= e)
    }

    /// True when no part of the source is a string literal — lets callers skip
    /// the filter entirely.
    pub fn is_empty(&self) -> bool {
        !self.any
    }

    /// 1-indexed lines inside a body whose heredoc delimiter was quoted.
    pub fn quoted_heredoc_lines(&self) -> &std::collections::HashSet<usize> {
        &self.quoted_heredoc
    }

    pub(crate) fn layout(&self) -> &[LineLayout] {
        &self.layout
    }

    pub(crate) fn unclosed_from(&self) -> Option<usize> {
        self.unclosed_from
    }

    pub(crate) fn unterminated_quote(&self) -> Option<UnterminatedQuote> {
        self.unterminated
    }

    /// The literal ranges on a 1-indexed line, in ascending order.
    pub(crate) fn ranges_for(&self, line: usize) -> &[(usize, usize)] {
        line.checked_sub(1)
            .and_then(|i| self.per_line.get(i))
            .map_or(&[], Vec::as_slice)
    }

    /// The inert ranges on a 1-indexed line — see [`mask_inert`].
    fn inert_ranges_for(&self, line: usize) -> &[(usize, usize)] {
        line.checked_sub(1)
            .and_then(|i| self.inert_per_line.get(i))
            .map_or(&[], Vec::as_slice)
    }

    /// True when nothing in the source is inert.
    fn inert_is_empty(&self) -> bool {
        self.inert_per_line.iter().all(Vec::is_empty)
    }
}

/// The earlier of two optional 1-indexed `(line, col)` positions.
fn min_position(a: Option<(usize, usize)>, b: (usize, usize)) -> (usize, usize) {
    match a {
        Some(a) if a <= b => a,
        _ => b,
    }
}

/// 1-indexed lines inside a body whose heredoc delimiter was quoted (GH-217).
///
/// A quoted-delimiter body is literal text by definition — that is what quoting
/// the delimiter means — so no shell rule should analyse it.
///
/// This resolves quoting first. The previous implementation scanned raw bytes
/// for `<<` with no notion of comments or strings, so a line of documentation
/// mentioning `<<'PY'` opened a body that never closed and silenced EVERY rule
/// for the rest of the file. An unterminated heredoc does not silence anything
/// either: see the fail-safe in [`QuotedRegions::analyze`].
pub fn quoted_heredoc_lines(source: &str) -> std::collections::HashSet<usize> {
    QuotedRegions::analyze(source).quoted_heredoc
}

/// 1-indexed lines inside ANY heredoc body — quoted delimiter or not
/// (GH-268, GH-272).
///
/// For rules whose subject is a property of *the file being linted* rather than
/// of the text — a shebang's position, say. A heredoc that writes a script is
/// the ordinary way to emit one, and the emitted `#!` is on line 1 of the file
/// being written, not a misplaced shebang in the writer.
///
/// For a rule whose subject is a COMMENT, `mask_literals` is the wrong tool:
/// it masks comments too, so masking blinds the rule to the very defect it
/// exists for. SC1128 is the case — a `#!` on line 3 of a script IS a misplaced
/// shebang, but a `#!` on line 3 that happens to be inside
/// `cat > f <<EOF … EOF` is a shebang being WRITTEN INTO ANOTHER FILE, which is
/// the whole point of the heredoc.
///
/// The unterminated-heredoc fail-safe in [`QuotedRegions::analyze`] applies
/// here as well: a body with no terminator was a guess, and a guess must not
/// silence a rule for the rest of the file.
pub fn heredoc_body_lines(source: &str) -> std::collections::HashSet<usize> {
    QuotedRegions::analyze(source).heredoc_body
}

/// The quote that opens somewhere in `source` and never closes, if any.
///
/// GH-272. SC1078 used to carry its own three-state scanner — neutral, in a
/// `'`, in a `"` — which knew nothing of `$( )`, `${ }`, backticks, `$'…'` or
/// `(( ))`. So a perfectly ordinary line like
///
/// ```sh
/// echo "leg(s) [$(printf '%s' "$features" | tr '\n' ' ')] over $scope"
/// ```
///
/// left it convinced a quote was open, and it reported an unterminated string
/// hundreds of lines away from anything wrong. Two scanners answering the same
/// question is one scanner too many; this is the one that already carries the
/// state, and it is the one the mask is built from, so a file cannot now be
/// masked as well-quoted and reported as unterminated at the same time.
pub fn unterminated_quote(source: &str) -> Option<UnterminatedQuote> {
    QuotedRegions::analyze(source).unterminated
}

/// Rules whose subject is shell *syntax*, and which are therefore meaningless
/// inside a string literal.
///
/// Deliberately an allowlist, not "all SC1xxx": rules that are *about* quoting
/// (SC1003 escapes in single quotes, SC1078 unterminated quote, SC1079, SC1117,
/// SC2016, SC2086, SC2089/SC2090 …) must keep seeing literals or they go blind,
/// which would trade a false positive for a false negative.
pub const QUOTE_SENSITIVE_RULES: &[&str] = &[
    // Test-expression and bracket syntax — `[0-9]` in a regex is not a test.
    "SC1020", // Missing space before closing ]
    "SC1026", // ( ) in [[ ]]
    "SC1140", // Unexpected token after ]
    // Keyword syntax — `in` inside "^Diff in" is a word, not the for/case keyword.
    "SC1035", // Missing space after keyword
    "SC1044", // Unclosed do..done
    "SC1045", // Missing ;; in case
    // Function/parameter syntax — `function(a, b)` inside an awk or SQL program.
    "SC1065", // Function parameters in shell
    // Assignment syntax — `"$acc $h=UP"` is a word being built, not `$h=` on
    // the left of an assignment (a `$` there is only an error at command position).
    "SC1066", // Don't use $ on the left side of assignments
    // Redirection/operator syntax appearing as text.
    "SC1007", // Remove space after = — `skip = 0` inside an awk program is awk
    "SC1014", // Use `if cmd; then`
    "SC1036", // ( is invalid here
    "SC1037", // Braces required for positionals > 9
    "SC1041", // Expected EOF
    // Characters that are a typo in code and ordinary text in a message.
    "SC1100", // Unicode dash — an em-dash in `echo "gate FAILED — fix it"` is prose
    // Paren and bracket syntax that is ordinary punctuation in a message.
    "SC1028", // Bare ( ) in a test — `log "waiting (${n}s elapsed)"` is prose
    "SC2104", // Missing space before ] — `"usage: rag [--source|--videos]"` is prose
    // GH-272. Five more found reacting to literal text on the rmedia script
    // corpus; each is guarded, with the construct it misfired on and the
    // must-still-fire case, by `tests/quoting_literal_payload_guard.rs`.
    // NOT SC1128. Its subject is a COMMENT, and `mask_literals` masks comments
    // too, so masking blinds it to the real defect — a genuinely misplaced
    // shebang. `tests/quoting_literal_payload_guard.rs` caught exactly that
    // when SC1128 was put here. It uses [`heredoc_body_lines`] instead.
    // SC2188 arrives here from BOTH GH-268 and GH-272: `<key>` in an embedded
    // XML/plist fragment and `</svg>` in a heredoc are data, not redirections.
    "SC2188", // Redirection without command
    "SC2105", // `break` outside a loop — "could not break the matcher" is prose
    // SC2242 arrives with #332, which made the rule COUNT case/loop nesting
    // instead of flagging it. Counting is right for code and made the literal
    // case worse: `echo "could not break the matcher — this case discriminates
    // nothing"` now opens a case depth on the word "case" and finds `break` in
    // "break the matcher", so a sentence is reported as an error. The rule's
    // own comment says a keyword inside a quoted string "needs the parser";
    // this is the parser-free answer the module already has, and the guard
    // test is what found it.
    "SC2242", // break/continue in a case — prose about a "case" is not one
    "SC2111", // ksh `function` keyword — awk has one too, in a '...' program
    "SC2122", // `>=` in [ ] — `"int($cov >= 85)"` is a program for another parser
    // PMAT-248 (#252): backtick *syntax* is meaningless once the backtick is
    // an escaped `\`` inside "...", which is literal text, not a
    // substitution. A REAL backtick inside "..." is still code and stays
    // visible — `mask_literals` only masks the escaped ones, so these two
    // keep firing on genuine backtick substitutions. See
    // `tests/quoting_literal_payload_guard.rs`.
    "SC2006", // Use $(...) instead of legacy backticks
    // PMAT-248 (#242): an HTML entity inside an unquoted heredoc body is data
    // being emitted, not a typo in this script's own shell code.
    "SC1109", // Unquoted HTML entity
    // PMAT-248 (phase 7 review, #242): a `|` inside a quoted redirect target
    // (`cat <<EOF > "file|name"`) is a literal character in a filename, not
    // a pipe to another command. The heredoc BODY is masked too, but that
    // never hides the operator line itself — only text inside a quote or a
    // heredoc body is filler, and the `cat <<EOF | grep x` line is neither.
    "SC2276", // Useless cat with heredoc
    // bashrs#364. A POSIX awk program in '...' is another language's grammar,
    // and these five read it as shell: `if (…)`, `else if`, `a || b <= c`, a
    // regex `[ \t]+` and a `#` inside a regex. 77 of 129 warnings on one infra
    // guard were its 100-line awk program. None of the five is ABOUT a literal
    // or a comment (the SC1128 caveat above): each bare defect in
    // `tests/quoting_literal_payload_guard.rs` still fires.
    "SC2204", // (..) is a subshell — `if (s ~ /re/)` in awk
    "SC1075", // Use elif — `else if` in awk
    "SC2297", // Redirect after a pipe — `a || b <= c` in awk
    "SC2102", // Ranges match single chars — `/[ \t]+/` in awk
    "SC1099", // Space before # — `/[ \t]+#.*$/` in awk
    "SC1012", // \t is a literal t — a `\t` in an awk regex (info)
    "SC2025", // escape sequences — the same `\t` (info)
    "SC2112", // `function` is non-standard — awk has one too (info)
    // bashrs#431. SC2096 counted `>` characters on the raw line, so the `>` in
    // `printf '%s\n' "a <N>m b N>0" >&2` was a second stdout redirection. It
    // now reads redirection operators from tokens, and masking is what keeps a
    // quoted string or a heredoc body from ever being a token. The bare
    // `echo a >x >y` in `tests/quoting_literal_payload_guard.rs` still fires.
    "SC2096", // Multiple redirections of one stream (BRS0009)
    // bashrs#1382. All 37 findings of this rule on 673 real scripts were an `exit 0`
    // in the text of a here-document or in an awk program.
    "SC2317", // Unreachable code after exit/return
    // #1446, #1449. Quotes, backticks, globs and `=` in a '...' program for awk, jq or grep
    // belong to that program. The quote characters of the shell itself stay visible.
    "SC2036", // Quotes in backticks (BRS0002)
    "SC2053", // Quote the right side of = in [ ]
    "SC2062", // Quote the grep pattern
];

/// Should a diagnostic from `code` be dropped when it lands inside a literal?
pub fn is_quote_sensitive(code: &str) -> bool {
    QUOTE_SENSITIVE_RULES.contains(&code)
}

/// Rules whose subject is a `$name` EXPANSION (bashrs#362): they must see
/// every place one can occur — `"..."` and an unquoted heredoc body included —
/// and nothing where one cannot. Both are line scanners keyed on `$name` that
/// knew neither `'...'` nor a trailing `#`, so a GraphQL query, a jq filter or
/// an awk program in single quotes, and a comment naming a variable, each read
/// as an unquoted expansion of an unset variable.
///
/// They must NOT be in [`QUOTE_SENSITIVE_RULES`]. [`mask_literals`] blanks
/// every heredoc body whole, and an UNQUOTED body expands `$name`: SC2154
/// would lose `cat <<EOF` / `$undefined` / `EOF`, a real reference (it keeps
/// `$name` inside `"..."` visible, so that case alone does not tell the masks
/// apart). SC2086 inspects quoting and is pinned out of that list by
/// `test_GH226_quoting_allowlist_excludes_quote_rules`. They see [`mask_inert`]
/// instead: only text that can never expand is filler.
pub const EXPANSION_RULES: &[&str] = &[
    "SC2086", // Double quote to prevent globbing and word splitting
    "SC2154", // Variable is referenced but not assigned
    "SC1087", // Use braces when expanding arrays (bashrs#375: `$s[0]` in a jq program)
];

/// Is `code` one of [`EXPANSION_RULES`]?
pub fn is_expansion_rule(code: &str) -> bool {
    EXPANSION_RULES.contains(&code)
}

/// [`is_expansion_rule`], asked with the MODULE name, for the same reason as
/// [`is_quote_sensitive_module`].
pub fn is_expansion_module(module: &str) -> bool {
    EXPANSION_RULES
        .iter()
        .any(|rule| rule.eq_ignore_ascii_case(module))
}

/// The views a rule can be linted against, resolved once per file.
///
/// GH-272 made the choice between masked and raw source a function of the
/// rule's NAME, so a call site could not disagree with the allowlist. With a
/// third view (bashrs#362) the choice lives here, in one place, and both
/// dispatchers ask it — two `if`s at two call sites would be the two
/// hand-maintained lists again.
pub struct RuleInputs<'a> {
    source: &'a str,
    literal: String,
    inert: String,
}

impl<'a> RuleInputs<'a> {
    /// Analyse `source` once and render both masks from the same regions.
    pub fn new(source: &'a str) -> Self {
        let regions = QuotedRegions::analyze(source);
        let literal = if regions.is_empty() {
            source.to_string()
        } else {
            render_masked(source, |n| regions.ranges_for(n))
        };
        let inert = if regions.inert_is_empty() {
            source.to_string()
        } else {
            render_masked(source, |n| regions.inert_ranges_for(n))
        };
        Self {
            source,
            literal,
            inert,
        }
    }

    /// The source with every literal masked — what [`mask_literals`] returns.
    pub fn literal(&self) -> &str {
        &self.literal
    }

    /// What the rule with id `code` (`SC2086`) is linted against.
    pub fn for_code(&self, code: &str) -> &str {
        if is_quote_sensitive(code) {
            &self.literal
        } else if is_expansion_rule(code) {
            &self.inert
        } else {
            self.source
        }
    }

    /// What the rule in module `module` (`sc2086`) is linted against.
    pub fn for_module(&self, module: &str) -> &str {
        if is_quote_sensitive_module(module) {
            &self.literal
        } else if is_expansion_module(module) {
            &self.inert
        } else {
            self.source
        }
    }
}

/// The same question, asked with the rule's MODULE name (`sc1078`) instead of
/// its id (`SC1078`).
///
/// GH-272: `lint_shell` used to choose `&masked` or `source` by hand at each of
/// its 378 call sites, so [`QUOTE_SENSITIVE_RULES`] and that dispatch were two
/// hand-maintained lists that had to agree and nothing checked that they did.
/// Adding a rule to the allowlist changed the behaviour of `lint_shell_filtered`
/// and silently did nothing for the CLI, which reaches `lint_shell`. Same shape
/// as bashrs#266. Letting the call site name only the module and deriving the
/// input from this makes the two impossible to diverge.
pub fn is_quote_sensitive_module(module: &str) -> bool {
    QUOTE_SENSITIVE_RULES
        .iter()
        .any(|rule| rule.eq_ignore_ascii_case(module))
}

/// Rewrite `source` so every string literal becomes inert filler, preserving
/// byte offsets, line structure and every byte of code (GH-226).
///
/// Rules in [`QUOTE_SENSITIVE_RULES`] are run against this instead of the
/// original, so they cannot react to literal content at all — neither by
/// matching it nor by reporting a position derived from it. Filler is `x`:
/// alphanumeric, so it can never be mistaken for an operator, bracket, keyword
/// or quote, and it cannot introduce a finding the original did not have.
pub fn mask_literals(source: &str) -> String {
    let regions = QuotedRegions::analyze(source);
    if regions.is_empty() {
        return source.to_string();
    }
    render_masked(source, |n| regions.ranges_for(n))
}

/// Rewrite `source` so only text that can never EXPAND becomes filler:
/// `'...'`, `$'...'`, comments and quoted-delimiter heredoc bodies (bashrs#362).
/// `"..."` and unquoted heredoc bodies are left as they are, because `$name`
/// inside them is a real expansion. [`EXPANSION_RULES`] are run against this.
pub fn mask_inert(source: &str) -> String {
    let regions = QuotedRegions::analyze(source);
    if regions.inert_is_empty() {
        return source.to_string();
    }
    render_masked(source, |n| regions.inert_ranges_for(n))
}

/// Replace every byte inside `ranges_for(line)` with filler.
pub(crate) fn render_masked<'r>(
    source: &str,
    ranges_for: impl Fn(usize) -> &'r [(usize, usize)],
) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(source.len());
    for (idx, line) in source.split('\n').enumerate() {
        if idx > 0 {
            out.push(b'\n');
        }
        mask_line(line, ranges_for(idx + 1), &mut out);
    }
    // A literal region always begins and ends on an ASCII delimiter, so a
    // multi-byte character is masked whole; the result stays valid UTF-8 and
    // the same length in bytes.
    String::from_utf8(out).unwrap_or_else(|_| source.to_string())
}

fn mask_line(line: &str, ranges: &[(usize, usize)], out: &mut Vec<u8>) {
    // Walk the line's ranges with a cursor rather than calling `is_literal` per
    // byte: that was a linear scan of the range list for every byte, so a long
    // single line with many literals went quadratic (a 400 KB one-line script
    // took 15s).
    let mut next = 0;

    for (col, byte) in line.bytes().enumerate() {
        let col = col + 1;
        while next < ranges.len() && ranges[next].1 < col {
            next += 1;
        }
        let literal = ranges
            .get(next)
            .is_some_and(|&(start, end)| col >= start && col <= end);
        out.push(if literal && byte != b'\r' { b'x' } else { byte });
    }
}

/// Restore original text in messages produced against the masked source.
///
/// A rule that quotes the offending token (SC1140 does) would otherwise print
/// filler. The diagnostic's own span identifies the text exactly, so the
/// substitution is not a guess.
pub fn restore_masked_messages(source: &str, masked: &str, result: &mut crate::linter::LintResult) {
    if result.diagnostics.is_empty() {
        return;
    }
    // Index the lines once. `lines().nth(n)` per diagnostic is quadratic on a
    // large file with many findings.
    let src_lines: Vec<&str> = source.lines().collect();
    let masked_lines: Vec<&str> = masked.lines().collect();

    for diag in result.diagnostics.iter_mut() {
        if !is_quote_sensitive(&diag.code) {
            continue;
        }
        let (line, lo, hi) = (diag.span.start_line, diag.span.start_col, diag.span.end_col);
        let (Some(from), Some(to)) = (
            span_text(&masked_lines, line, lo, hi),
            span_text(&src_lines, line, lo, hi),
        ) else {
            continue;
        };
        if from != to && !from.is_empty() && diag.message.contains(&from) {
            diag.message = diag.message.replace(&from, &to);
        }
    }
}

/// The bytes of a 1-indexed line between 1-indexed `[start, end)` columns.
fn span_text(lines: &[&str], line: usize, start: usize, end: usize) -> Option<String> {
    if start == 0 || end <= start {
        return None;
    }
    let bytes = lines.get(line.checked_sub(1)?)?.as_bytes();
    let hi = end.saturating_sub(1).min(bytes.len());
    let lo = start.saturating_sub(1).min(hi);
    Some(String::from_utf8_lossy(&bytes[lo..hi]).into_owned())
}

/// Drop every marked range at or after 1-indexed `(line, col)`.
fn discard_from(per_line: &mut [Vec<(usize, usize)>], line: usize, col: usize) {
    for (idx, ranges) in per_line.iter_mut().enumerate() {
        let ln = idx + 1;
        if ln > line {
            ranges.clear();
        } else if ln == line {
            ranges.retain_mut(|range| {
                if range.0 >= col {
                    return false;
                }
                range.1 = range.1.min(col - 1);
                true
            });
        }
    }
}

/// Coalesce a per-byte literal mask into inclusive 1-indexed column ranges.
fn coalesce(marks: &[bool]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;

    for (i, &m) in marks.iter().enumerate() {
        match (m, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s + 1, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s + 1, marks.len()));
    }
    out
}

/// A character scanner that carries quoting state across lines.
#[derive(Debug, Default)]
struct Scanner {
    stack: Vec<Ctx>,
    /// 1-indexed lines inside a quoted-delimiter heredoc body.
    quoted_heredoc: std::collections::HashSet<usize>,
    /// 1-indexed lines inside any heredoc body, quoted delimiter or not.
    heredoc_body: std::collections::HashSet<usize>,
    /// 1-indexed line currently being scanned.
    line_no: usize,
    /// Where the outermost currently-open quote started, for the EOF fail-safe.
    quote_open_at: Option<(usize, usize)>,
    /// Which kind of quote that was, so SC1078 can say which one to close.
    quote_open_kind: Option<QuoteKind>,
    /// Heredocs opened on this line, awaiting their bodies, in POSIX order.
    pending: std::collections::VecDeque<Heredoc>,
    /// The body currently being consumed.
    body: Option<Heredoc>,
    /// The line being scanned ends in an unescaped `\`: it continues on the
    /// next physical line.
    continued: bool,
    /// That `\` stands right after a word, so a `#` at the start of the next line is part of the
    /// word and opens no comment (#1287).
    word_open: bool,
    /// Per-byte mask for the line being scanned: text that can never EXPAND —
    /// `'...'`, `$'...'`, a comment, a quoted-delimiter heredoc body. A strict
    /// subset of the literal mask: `"..."` and an unquoted heredoc body are
    /// literal but still expand `$name`, so they are not inert (bashrs#362).
    inert: Vec<bool>,
    /// What the line being scanned is, see [`LineLayout`].
    layout: LineLayout,
    /// The last line of code ended in `|` or `&&`: the command goes on.
    operator_open: bool,
    /// The line on which the outermost construct that is open now (not a `case`) began.
    construct_open_at: Option<usize>,
}

impl Scanner {
    /// Scan one physical line, returning a per-byte "is literal" mask.
    fn scan_line(&mut self, line: &str) -> Vec<bool> {
        let bytes = line.as_bytes();
        let mut marks = vec![false; bytes.len()];
        self.inert = vec![false; bytes.len()];
        self.layout = LineLayout {
            joins: self.construct_open_at.is_some() || self.continued || self.operator_open,
            open_construct: self.construct_open_at.is_some() || self.body.is_some(),
            ..LineLayout::default()
        };
        self.word_open &= self.continued;

        if self.consume_heredoc_body(line, &mut marks) {
            return marks;
        }
        self.continued = false;

        let mut i = 0;
        while i < bytes.len() {
            i = match self.stack.last().copied() {
                Some(Ctx::Single) => self.step_single(bytes, i, &mut marks),
                Some(Ctx::Ansi) => self.step_ansi(bytes, i, &mut marks),
                Some(Ctx::Double) => self.step_double(bytes, i, &mut marks),
                _ => self.step_code(bytes, i, &mut marks),
            };
        }

        // A heredoc body starts after the LOGICAL line ends (POSIX 2.7.4). A
        // trailing `\` joins the next physical line, and a newline inside an
        // open quote belongs to the quoted text, so in both cases the pending
        // opener waits for a later line.
        let depth_closed = self
            .pending
            .front()
            .is_some_and(|d| self.stack.len() <= d.depth);
        if self.body.is_none() && !self.continued && depth_closed {
            self.body = self.take_pending();
        }
        self.end_code_line(line);
        marks
    }

    /// Record what the line that was just scanned leaves open for the next one.
    fn end_code_line(&mut self, line: &str) {
        self.layout.continued = self.continued;
        let code = line.get(..self.layout.comment.unwrap_or(line.len()));
        let code = code.unwrap_or(line).trim_end();
        // A blank line or a comment does not end `a |`.
        if !code.is_empty() {
            self.operator_open = code.ends_with('|') || code.ends_with("&&");
        }
        if self.stack.iter().all(|c| *c == Ctx::Case) {
            self.construct_open_at = None;
        } else if self.construct_open_at.is_none() {
            self.construct_open_at = Some(self.line_no);
        }
    }

    /// If a heredoc body is open, mark the whole line and check for its
    /// terminator. Returns true when the line was consumed as body.
    fn consume_heredoc_body(&mut self, line: &str, marks: &mut [bool]) -> bool {
        let Some(doc) = self.body.clone() else {
            return false;
        };

        let candidate = if doc.strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        self.layout.joins = true;
        if candidate.strip_suffix('\r').unwrap_or(candidate) == doc.delim {
            self.layout.heredoc = HeredocLine::End;
            self.body = self.take_pending();
            return true;
        }
        self.layout.heredoc = if doc.quoted {
            HeredocLine::Literal
        } else {
            HeredocLine::Expands
        };

        if doc.quoted {
            self.quoted_heredoc.insert(self.line_no);
            self.inert.iter_mut().for_each(|m| *m = true);
        }
        self.heredoc_body.insert(self.line_no);
        marks.iter_mut().for_each(|m| *m = true);
        true
    }

    /// The next pending heredoc, with its body starting on the next line.
    fn take_pending(&mut self) -> Option<Heredoc> {
        let mut doc = self.pending.pop_front()?;
        doc.body_start = self.line_no + 1;
        Some(doc)
    }

    /// Inside `'...'`: everything is literal, the next `'` closes.
    fn step_single(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        if bytes[i] == b'\'' {
            self.pop_quote();
        } else {
            marks[i] = true;
            self.inert[i] = true;
        }
        i + 1
    }

    /// Inside `$'...'`: literal, but backslash escapes — so `$'don\'t'` is one
    /// word, not two. Treating it as a plain `'...'` flipped quote parity for
    /// the rest of the file.
    fn step_ansi(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        match bytes[i] {
            b'\\' => {
                marks[i] = true;
                self.inert[i] = true;
                if let Some(m) = marks.get_mut(i + 1) {
                    *m = true;
                }
                if let Some(m) = self.inert.get_mut(i + 1) {
                    *m = true;
                }
                i + 2
            }
            b'\'' => {
                self.pop_quote();
                i + 1
            }
            _ => {
                marks[i] = true;
                self.inert[i] = true;
                i + 1
            }
        }
    }

    /// Remember where the OUTERMOST open quote began, and of which kind, so the
    /// EOF fail-safe can discard a mask built on an unterminated one and SC1078
    /// can say which quote to close.
    fn push_quote(&mut self, ctx: Ctx, i: usize) {
        if self.quote_open_at.is_none() {
            self.quote_open_at = Some((self.line_no, i + 1));
            self.quote_open_kind = Some(match ctx {
                Ctx::Double => QuoteKind::Double,
                _ => QuoteKind::Single,
            });
        }
        self.stack.push(ctx);
    }

    fn pop_quote(&mut self) {
        self.stack.pop();
        if !self
            .stack
            .iter()
            .any(|c| matches!(c, Ctx::Single | Ctx::Double | Ctx::Ansi))
        {
            self.quote_open_at = None;
            self.quote_open_kind = None;
        }
    }

    /// Inside `"..."`: literal, except the expansions that re-enter code.
    fn step_double(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        match bytes[i] {
            b'\\' => {
                marks[i] = true;
                self.continued = i + 1 == bytes.len();
                if let Some(m) = marks.get_mut(i + 1) {
                    *m = true;
                }
                i + 2
            }
            b'"' => {
                self.pop_quote();
                i + 1
            }
            b'`' => {
                self.stack.push(Ctx::Backtick);
                i + 1
            }
            // GH-546: inside "..." a `$` directly before `"` or `'` is literal
            // text — the `"` CLOSES the string (`"v4[.]52[.]2$"`), and `$'`
            // is not ANSI-C quoting here. `$"` / `$'` only open a string in
            // code position (see `step_code`).
            b'$' if matches!(bytes.get(i + 1), Some(b'"' | b'\'')) => {
                marks[i] = true;
                i + 1
            }
            b'$' => self.open_expansion(bytes, i, marks),
            _ => {
                marks[i] = true;
                i + 1
            }
        }
    }

    /// Any code context: top level, `$( )`, `${ }`, backticks, `$(( ))`.
    fn step_code(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        // `case … esac` is tracked so a pattern's `)` is not read as the close
        // of a command substitution. Neither context is literal, so this only
        // affects paren balance, never the mask.
        let in_case = self.stack.last() == Some(&Ctx::Case);
        if bytes[i] == b'c' && Self::keyword_at(bytes, i, b"case", in_case) {
            self.stack.push(Ctx::Case);
            return i + 4;
        }
        if bytes[i] == b'e' && Self::keyword_at(bytes, i, b"esac", in_case) {
            self.pop_if(Ctx::Case);
            return i + 4;
        }
        match bytes[i] {
            b'\\' => {
                self.continued = i + 1 == bytes.len();
                self.word_open = self.is_in_word(bytes, i);
                i + 2
            }
            b'\'' => {
                // POSIX 2.2.3/2.6.2: inside double-quoted `"${...}"`, `'` is literal.
                let in_double_brace =
                    self.stack.iter().rev().find(|c| **c != Ctx::Brace) == Some(&Ctx::Double);
                if !in_double_brace {
                    self.push_quote(Ctx::Single, i);
                }
                i + 1
            }
            b'"' => {
                self.push_quote(Ctx::Double, i);
                i + 1
            }
            b'`' => {
                self.toggle_backtick();
                i + 1
            }
            b'$' => self.open_expansion(bytes, i, marks),
            b'#' => self.maybe_comment(bytes, i, marks),
            b'(' => self.open_paren(bytes, i),
            b')' => self.close_paren(bytes, i),
            b'}' => {
                self.pop_if(Ctx::Brace);
                i + 1
            }
            b'<' => self.maybe_heredoc(bytes, i),
            _ => i + 1,
        }
    }

    /// `$(`, `$((` and `${` open code regions; a bare `$` is just text.
    fn open_expansion(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        match (bytes.get(i + 1), bytes.get(i + 2)) {
            (Some(b'('), Some(b'(')) => {
                self.stack.push(Ctx::Arith);
                i + 3
            }
            (Some(b'('), _) => {
                self.stack.push(Ctx::Paren);
                i + 2
            }
            (Some(b'{'), _) => {
                self.stack.push(Ctx::Brace);
                i + 2
            }
            // `$'...'` is ANSI-C quoting and `$"..."` is locale translation;
            // both are string literals whose opening delimiter is two bytes.
            (Some(b'\''), _) => {
                self.push_quote(Ctx::Ansi, i);
                i + 2
            }
            (Some(b'"'), _) => {
                self.push_quote(Ctx::Double, i);
                i + 2
            }
            _ => {
                // `$VAR`, `$1`, `$@` … are expansions: code, not text. Leaving
                // them visible keeps rules that tokenise on them (here-strings,
                // SC1044) seeing what they saw before.
                if let Some(next) = end_of_simple_expansion(bytes, i) {
                    return next;
                }
                if self.stack.last() == Some(&Ctx::Double) {
                    marks[i] = true;
                }
                i + 1
            }
        }
    }

    fn toggle_backtick(&mut self) {
        if self.stack.last() == Some(&Ctx::Backtick) {
            self.stack.pop();
        } else {
            self.stack.push(Ctx::Backtick);
        }
    }

    /// A `(` only nests when we are already inside one; a stray `(` at top
    /// level (a subshell, or `((` arithmetic) must not unbalance the stack.
    fn open_paren(&mut self, bytes: &[u8], i: usize) -> usize {
        // A bare `(( … ))` is bash's arithmetic COMMAND. Without this it left
        // the stack empty, so the `<<` in `(( a << b ))` looked like a heredoc
        // opener and masked the rest of the file as its body.
        // Inside arithmetic every `(` is a grouping paren, `((` included.
        if matches!(self.stack.last(), Some(Ctx::Arith | Ctx::ArithParen)) {
            self.stack.push(Ctx::ArithParen);
            return i + 1;
        }
        if bytes.get(i + 1) == Some(&b'(') {
            self.stack.push(Ctx::Arith);
            return i + 2;
        }
        if matches!(self.stack.last(), Some(Ctx::Paren | Ctx::Arith)) {
            self.stack.push(Ctx::Paren);
        }
        i + 1
    }

    fn close_paren(&mut self, bytes: &[u8], i: usize) -> usize {
        if self.stack.last() == Some(&Ctx::ArithParen) {
            self.stack.pop();
            return i + 1;
        }
        if self.stack.last() == Some(&Ctx::Arith) {
            if bytes.get(i + 1) == Some(&b')') {
                self.stack.pop();
                return i + 2;
            }
            return i + 1;
        }
        // Inside a `case`, this `)` terminates a pattern (`*.gz)`), it does not
        // close a command substitution. Popping here made the scanner think it
        // had left the `$(` and returned to the enclosing `"…"`.
        if self.stack.last() == Some(&Ctx::Case) {
            return i + 1;
        }
        self.pop_if(Ctx::Paren);
        i + 1
    }

    fn is_cmd_sep(b: u8) -> bool {
        matches!(b, b';' | b'&' | b'|' | b'(')
    }

    fn prev_word_range(bytes: &[u8], mut j: usize) -> Option<(usize, usize)> {
        while j > 0 && bytes[j - 1].is_ascii_whitespace() {
            j -= 1;
        }
        if j == 0 || Self::is_cmd_sep(bytes[j - 1]) {
            return None;
        }
        let end = j;
        while j > 0 && !bytes[j - 1].is_ascii_whitespace() && !Self::is_cmd_sep(bytes[j - 1]) {
            j -= 1;
        }
        Some((j, end))
    }

    fn ends_with_func_parens(bytes: &[u8], j: usize) -> bool {
        if j < 2 || bytes[j - 1] != b')' {
            return false;
        }
        let mut k = j - 1;
        while k > 0 && bytes[k - 1].is_ascii_whitespace() {
            k -= 1;
        }
        k > 0 && bytes[k - 1] == b'('
    }

    fn is_cmd_start_word(bytes: &[u8], start: usize, end: usize) -> bool {
        let tok = &bytes[start..end];
        if tok == b"-p" {
            return Self::prev_word_range(bytes, start)
                .is_some_and(|(s, e)| &bytes[s..e] == b"time");
        }
        if tok == b"--" {
            return Self::prev_word_range(bytes, start).is_some_and(|(s, e)| {
                &bytes[s..e] == b"time"
                    || (&bytes[s..e] == b"-p"
                        && Self::prev_word_range(bytes, s)
                            .is_some_and(|(ps, pe)| &bytes[ps..pe] == b"time"))
            });
        }
        if matches!(
            tok,
            b"then"
                | b"else"
                | b"elif"
                | b"do"
                | b"if"
                | b"while"
                | b"until"
                | b"!"
                | b"time"
                | b"{"
                | b"function"
        ) {
            return true;
        }
        Self::prev_word_range(bytes, start).is_some_and(|(s, e)| &bytes[s..e] == b"function")
    }

    /// True when `bytes[..i]` ends at index 0, a command separator, a case pattern
    /// `)`, a POSIX `f()` header, or a chain of command-introducing keywords.
    fn preceded_by_cmd_start(bytes: &[u8], mut j: usize, in_case: bool) -> bool {
        while let Some((start, end)) = Self::prev_word_range(bytes, j) {
            if !Self::is_cmd_start_word(bytes, start, end) {
                let case_pat_end = in_case
                    && bytes[end - 1] == b')'
                    && !(end >= 2 && bytes[end - 2] == b'\\')
                    && !bytes[start..end].contains(&b'$')
                    && !bytes[start..end].contains(&b'(');
                return case_pat_end || Self::ends_with_func_parens(bytes, end);
            }
            j = start;
        }
        true
    }

    /// Is the word at `i` a shell keyword in *command* position?
    fn keyword_at(bytes: &[u8], i: usize, word: &[u8], in_case: bool) -> bool {
        if !bytes[i..].starts_with(word) {
            return false;
        }
        // Followed by a word boundary.
        match bytes.get(i + word.len()) {
            None => {}
            Some(b) if b.is_ascii_whitespace() || matches!(b, b';' | b'&' | b'|') => {}
            Some(b')' | b'}') if word == b"esac" => {}
            _ => return false,
        }
        Self::preceded_by_cmd_start(bytes, i, in_case)
    }

    fn pop_if(&mut self, ctx: Ctx) {
        if self.stack.last() == Some(&ctx) {
            self.stack.pop();
        }
    }

    /// Whether the byte before `i`, in the logical line, belongs to a word.
    fn is_in_word(&self, bytes: &[u8], i: usize) -> bool {
        match i.checked_sub(1).and_then(|p| bytes.get(p)) {
            None => self.word_open,
            Some(b) => !b.is_ascii_whitespace() && !matches!(b, b';' | b'&' | b'|' | b'('),
        }
    }

    /// `#` starts a comment only at the start of a word — `${#v}` and `a#b` do
    /// not. The rest of the line is then text.
    fn maybe_comment(&mut self, bytes: &[u8], i: usize, marks: &mut [bool]) -> usize {
        if self.is_in_word(bytes, i) {
            return i + 1;
        }
        // GH-272: from `i + 1`, NOT `i`. The `#` is the boundary that says a
        // comment starts here — masking it turned `> log  # note` into
        // `> log  xxxxxx`, and SC2188, which strips the comment before asking
        // whether a redirection has a command, then saw a command that was not
        // there. Same rule the quote characters already follow: the delimiter
        // is a boundary, not content.
        self.layout.comment = Some(i);
        marks[i + 1..].iter_mut().for_each(|m| *m = true);
        self.inert[i + 1..].iter_mut().for_each(|m| *m = true);
        bytes.len()
    }

    /// Register a heredoc opener. `<<<` is a here-string (no body), and inside
    /// `$(( ))` a `<<` is a left shift.
    fn maybe_heredoc(&mut self, bytes: &[u8], i: usize) -> usize {
        if bytes.get(i + 1) != Some(&b'<') {
            return i + 1;
        }
        if bytes.get(i + 2) == Some(&b'<') {
            return i + 3;
        }
        // An opener needs command context. Arithmetic (`<<` is a shift), `${…}`
        // (`<<` is literal expansion text) and quotes are not.
        if !matches!(
            self.stack.last(),
            None | Some(Ctx::Paren | Ctx::Backtick | Ctx::Case)
        ) {
            return i + 2;
        }

        let (doc, next) = parse_heredoc_opener(bytes, i + 2);
        if let Some(mut doc) = doc {
            doc.depth = self.stack.len();
            self.pending.push_back(doc);
        }
        next
    }
}

/// The index just past a `$NAME`, `$1` or `$@`-style expansion at `i`, or
/// `None` when `$` is just a dollar sign.
fn end_of_simple_expansion(bytes: &[u8], i: usize) -> Option<usize> {
    let first = *bytes.get(i + 1)?;
    if matches!(first, b'@' | b'*' | b'#' | b'?' | b'!' | b'$' | b'-') {
        return Some(i + 2);
    }
    if !(first.is_ascii_alphanumeric() || first == b'_') {
        return None;
    }
    let mut end = i + 1;
    while bytes
        .get(end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        end += 1;
    }
    Some(end)
}

/// Parse `[-][ ]DELIM` after a `<<`, returning the heredoc and the index past
/// the delimiter.
fn parse_heredoc_opener(bytes: &[u8], start: usize) -> (Option<Heredoc>, usize) {
    let mut i = start;
    let strip_tabs = bytes.get(i) == Some(&b'-');
    if strip_tabs {
        i += 1;
    }
    while bytes.get(i).is_some_and(|b| *b == b' ' || *b == b'\t') {
        i += 1;
    }

    match bytes.get(i) {
        Some(&q @ (b'\'' | b'"')) => parse_quoted_delim(bytes, i, q, strip_tabs),
        Some(b) if b.is_ascii_alphabetic() || *b == b'_' => parse_bare_delim(bytes, i, strip_tabs),
        // `<<\EOF`: a backslash quotes the delimiter, so the body is literal.
        Some(b'\\')
            if bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_') =>
        {
            let (doc, next) = parse_bare_delim(bytes, i + 1, strip_tabs);
            (doc.map(|d| Heredoc { quoted: true, ..d }), next)
        }
        // A numeric or operator "delimiter" is a left shift, not a heredoc.
        _ => (None, i.max(start + 1)),
    }
}

fn parse_quoted_delim(
    bytes: &[u8],
    open: usize,
    quote: u8,
    strip_tabs: bool,
) -> (Option<Heredoc>, usize) {
    let mut end = open + 1;
    while end < bytes.len() && bytes[end] != quote {
        end += 1;
    }
    if end >= bytes.len() {
        return (None, bytes.len());
    }
    let delim = String::from_utf8_lossy(&bytes[open + 1..end]).into_owned();
    let doc = (!delim.is_empty()).then_some(Heredoc {
        delim,
        strip_tabs,
        quoted: true,
        body_start: 0,
        depth: 0,
    });
    (doc, end + 1)
}

fn parse_bare_delim(bytes: &[u8], start: usize, strip_tabs: bool) -> (Option<Heredoc>, usize) {
    let mut end = start;
    while bytes
        .get(end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        end += 1;
    }
    let delim = String::from_utf8_lossy(&bytes[start..end]).into_owned();
    (
        Some(Heredoc {
            delim,
            strip_tabs,
            quoted: false,
            body_start: 0,
            depth: 0,
        }),
        end,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The literal text of a line, as the scanner sees it — `.` marks code.
    fn mask(source: &str) -> Vec<String> {
        let regions = QuotedRegions::analyze(source);
        source
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                line.bytes()
                    .enumerate()
                    .map(|(col, b)| {
                        if regions.is_literal(idx + 1, col + 1) {
                            b as char
                        } else {
                            '.'
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn test_GH226_quoting_single_quotes_are_literal() {
        assert_eq!(mask("echo 'abc'"), vec![".....'abc'".replace('\'', ".")]);
    }

    #[test]
    fn test_GH226_quoting_double_quotes_are_literal() {
        assert_eq!(mask(r#"echo "abc""#), vec!["......abc."]);
    }

    #[test]
    fn test_GH226_quoting_regex_class_in_double_quotes() {
        // The reproduction from the issue: `[0-9]{4}` is regex, not a test.
        let m = mask(r#"export PATTERN="PMAT-[0-9]{4}""#);
        assert_eq!(m[0], "................PMAT-[0-9]{4}.");
    }

    #[test]
    fn test_GH226_quoting_command_substitution_inside_double_quotes_is_code() {
        // `date` must stay lintable; the brackets around it must not.
        let m = mask(r#"echo "[$(date '+%H:%M')] started""#);
        assert_eq!(m[0], "......[........+%H:%M.._ started.".replace('_', "]"));
    }

    #[test]
    fn test_GH226_quoting_nested_quotes_in_command_substitution() {
        // Nothing here is literal *text*: the quotes are boundaries, `curl` is
        // code, and `$url` is an expansion.
        let m = mask(r#"out="$(curl -sSfL "$url")""#);
        assert_eq!(m[0], "..........................");
    }

    #[test]
    fn test_GH226_quoting_expansion_in_quotes_is_not_masked() {
        // GH-226 regression: masking `$HOSTS` made `read -a X <<< "$HOSTS"`
        // look like an unclosed heredoc to SC1044.
        let m = mask(r#"read -r -a HOST_ARR <<< "$HOSTS""#);
        assert_eq!(m[0], "................................");
        let m = mask(r#"echo "prefix ${x[0]} $1 $@ suffix""#);
        // `${x[0]}`, `$1` and `$@` show as code; only the plain words are text.
        assert_eq!(m[0], "......prefix ....... .. .. suffix.");
    }

    #[test]
    fn test_GH226_quoting_escape_outside_quotes_is_code() {
        let m = mask(r#"echo \" hi"#);
        assert_eq!(m[0], "..........");
    }

    #[test]
    fn test_GH226_quoting_escaped_quote_inside_double_quotes() {
        let m = mask(r#"echo "a\"b""#);
        assert_eq!(m[0], r#"......a\"b."#);
    }

    #[test]
    fn test_PMAT248_gh252_escaped_backtick_inside_double_quotes_opens_no_code_region() {
        // POSIX 2.2.3: inside "..." a backslash escapes exactly $, `, " and \.
        // The escaped backtick is literal text, not the start of a Backtick
        // context.
        let src = r#"echo "a \`b\` c""#;
        let regions = QuotedRegions::analyze(src);
        let backtick_col = src.find('`').expect("fixture has a backtick") + 1;
        assert!(
            regions.is_literal(1, backtick_col),
            "an escaped backtick inside \"...\" must be literal text"
        );
        let masked = mask_literals(src);
        assert!(
            !masked.contains('`') || masked == src.replace('`', "x"),
            "the escaped backticks must be masked as filler, got: {masked}"
        );
    }

    #[test]
    fn test_PMAT248_gh252_escaped_dollar_inside_double_quotes_opens_no_expansion() {
        let src = r#"echo "cost: \$5""#;
        let regions = QuotedRegions::analyze(src);
        let dollar_col = src.find('$').expect("fixture has a dollar sign") + 1;
        assert!(
            regions.is_literal(1, dollar_col),
            "an escaped $ inside \"...\" must be literal text, not an expansion"
        );
    }

    #[test]
    fn test_PMAT248_gh252_real_command_substitution_inside_double_quotes_still_code() {
        let src = r#"echo "x $(date) y""#;
        let regions = QuotedRegions::analyze(src);
        let paren_col = src.find('(').expect("fixture has $(") + 1;
        assert!(
            !regions.is_literal(1, paren_col),
            "a real $(...) inside \"...\" must stay a code region"
        );
    }

    #[test]
    fn test_PMAT248_gh252_escaped_backslash_then_real_backtick_is_substitution() {
        // `\\` is itself the escaped-backslash pair; the backtick that follows
        // is NOT escaped and opens a real command substitution.
        let src = r#"x="\\`date`""#;
        let regions = QuotedRegions::analyze(src);
        let d_col = src.find('d').expect("fixture has `date`") + 1;
        assert!(
            !regions.is_literal(1, d_col),
            "`date` after an escaped backslash must be a real substitution"
        );
    }

    #[test]
    fn test_GH226_quoting_multiline_single_quote() {
        let m = mask("echo 'a\nb' done");
        assert_eq!(m[0], "......a");
        assert_eq!(m[1], "b......");
    }

    #[test]
    fn test_GH226_quoting_trailing_comment_is_literal() {
        // GH-272: the `#` itself stays CODE. It is the boundary that says a
        // comment starts here, exactly as the quote characters are boundaries
        // rather than content. Masking it away turned `> log  # note` into
        // `> log  xxxxxx`, and SC2188 — which strips the comment before
        // deciding whether a redirection has a command — then saw a command
        // that was not there and stopped reporting a real defect.
        let m = mask("cmd arg  # [0-9]");
        assert_eq!(m[0], ".......... [0-9]");
    }

    #[test]
    fn test_GH272_quoting_a_masked_comment_is_still_recognisably_a_comment() {
        let masked = mask_literals("> deploy.log  # ERROR (SC2188: no command)");
        assert!(
            masked.contains('#'),
            "the comment marker must survive masking, got: {masked}"
        );
        assert!(
            masked.starts_with("> deploy.log"),
            "code before the comment must be untouched, got: {masked}"
        );
    }

    #[test]
    fn test_GH226_quoting_hash_in_parameter_expansion_is_not_a_comment() {
        let m = mask("echo ${#arr}");
        assert_eq!(m[0], "............");
    }

    #[test]
    fn test_GH226_quoting_heredoc_body_is_literal() {
        let src = "cat <<EOF\nnot [shell] syntax\nEOF\necho ok";
        let m = mask(src);
        assert_eq!(m[0], ".........");
        assert_eq!(m[1], "not [shell] syntax");
        assert_eq!(m[2], "...");
        assert_eq!(m[3], ".......");
    }

    #[test]
    fn test_GH226_quoting_heredoc_apostrophe_does_not_leak() {
        // An apostrophe in a heredoc body must not open a quote for the rest
        // of the file.
        let src = "cat <<EOF\ndon't panic\nEOF\necho 'x'";
        let m = mask(src);
        assert_eq!(m[3], "......x.");
    }

    #[test]
    fn test_GH226_quoting_here_string_has_no_body() {
        let src = "cmd <<< 'word'\necho ok";
        let m = mask(src);
        assert_eq!(m[0], ".........word.");
        assert_eq!(m[1], ".......");
    }

    #[test]
    fn test_GH226_quoting_arith_left_shift_is_not_a_heredoc() {
        let src = "x=$(( 1 << n ))\necho ok";
        let m = mask(src);
        assert_eq!(
            m[1], ".......",
            "the rest of the file must not be a heredoc body"
        );
    }

    #[test]
    fn test_GH226_quoting_backtick_substitution_is_code() {
        let m = mask("x=`echo 'a'`");
        assert_eq!(m[0], ".........a..");
    }

    #[test]
    fn test_GH226_quoting_is_empty_for_pure_code() {
        assert!(QuotedRegions::analyze("mkdir -p /tmp/x\nexit 0").is_empty());
        assert!(!QuotedRegions::analyze("echo 'x'").is_empty());
    }

    #[test]
    fn test_GH226_quoting_out_of_range_positions_are_not_literal() {
        let r = QuotedRegions::analyze("echo 'x'");
        assert!(!r.is_literal(0, 1), "line 0 does not exist (1-indexed)");
        assert!(!r.is_literal(99, 1));
        assert!(!r.is_literal(1, 999));
    }

    #[test]
    fn test_GH226_quoting_allowlist_excludes_quote_rules() {
        // Rules whose subject IS the literal must keep seeing it.
        for code in ["SC1003", "SC1078", "SC1079", "SC1117", "SC2016", "SC2086"] {
            assert!(
                !is_quote_sensitive(code),
                "{code} inspects quoting and must not be filtered"
            );
        }
        for code in ["SC1020", "SC1035", "SC1140"] {
            assert!(is_quote_sensitive(code), "{code} is shell syntax");
        }
    }

    #[test]
    fn test_GH226_quoting_unterminated_quote_does_not_blind_later_lines() {
        // Fail-safe: without it, the unclosed quote on line 2 masks everything
        // after it and SC1020 stops seeing the real defect on line 3.
        let src = "echo start\necho 'unterminated\n[ -f x]\n";
        let regions = QuotedRegions::analyze(src);
        assert!(!regions.is_literal(3, 7), "line 3 must stay lintable");
        assert!(
            !regions.is_literal(2, 8),
            "the guessed region is discarded too"
        );
        assert_eq!(mask_literals(src), src, "nothing may be masked");
    }

    #[test]
    fn test_GH226_quoting_terminated_multiline_quote_is_still_masked() {
        // The fail-safe must not fire when the quote does close.
        let src = "echo 'a\nb'\n[ -f x]\n";
        let regions = QuotedRegions::analyze(src);
        assert!(regions.is_literal(1, 7), "the quoted text is still literal");
        assert!(!regions.is_literal(3, 7));
    }

    /// Every allowlist entry, paired with the rule it names.
    ///
    /// Each right-hand side is a compile-time reference to the rule module, so
    /// an entry naming a rule that does not exist cannot be added — which is
    /// how 11 of the original 22 entries (SC1046..SC1073) went unnoticed.
    type LintCheck = fn(&str) -> crate::linter::LintResult;

    fn allowlisted_checks() -> Vec<(&'static str, LintCheck)> {
        use crate::linter::rules::*;
        vec![
            ("SC1014", sc1014::check),
            ("SC1020", sc1020::check),
            ("SC1026", sc1026::check),
            ("SC1035", sc1035::check),
            ("SC1036", sc1036::check),
            ("SC1037", sc1037::check),
            ("SC1007", sc1007::check),
            ("SC1041", sc1041::check),
            ("SC1100", sc1100::check),
            ("SC1044", sc1044::check),
            ("SC1045", sc1045::check),
            ("SC1065", sc1065::check),
            ("SC1066", sc1066::check),
            ("SC1140", sc1140::check),
            ("SC1028", sc1028::check),
            ("SC2104", sc2104::check),
            // GH-272
            ("SC2105", sc2105::check),
            ("SC2242", sc2242::check),
            ("SC2317", sc2317::check),
            // #1446, #1449
            ("SC2036", sc2036::check),
            ("SC2053", sc2053::check),
            ("SC2062", sc2062::check),
            ("SC2111", sc2111::check),
            ("SC2122", sc2122::check),
            ("SC2188", sc2188::check),
            // PMAT-248
            ("SC2006", sc2006::check),
            ("SC1109", sc1109::check),
            ("SC2276", sc2276::check),
            // bashrs#364
            ("SC2204", sc2204::check),
            ("SC1075", sc1075::check),
            ("SC2297", sc2297::check),
            ("SC2102", sc2102::check),
            ("SC1099", sc1099::check),
            ("SC1012", sc1012::check),
            ("SC2025", sc2025::check),
            ("SC2112", sc2112::check),
            // bashrs#431
            ("SC2096", sc2096::check),
        ]
    }

    #[test]
    fn test_GH226_quoting_allowlist_names_only_rules_that_exist() {
        let known = allowlisted_checks();
        for code in QUOTE_SENSITIVE_RULES {
            assert!(
                known.iter().any(|(c, _)| c == code),
                "{code} is allowlisted but names no rule module"
            );
        }
        assert_eq!(
            known.len(),
            QUOTE_SENSITIVE_RULES.len(),
            "allowlist and module list must stay in step"
        );
    }

    /// The negative control for #332's row of the test above. That row proves
    /// SC2242 is SILENT on the masked sentence — which a rule that never fires
    /// at all also satisfies. This asserts the rule fires on the sentence
    /// UNMASKED, so the silence above is the masking working and not the rule
    /// being inert. Without it the row is a test that cannot fail.
    #[test]
    fn test_PMAT355_sc2242_fires_on_the_unmasked_sentence() {
        use crate::linter::rules::sc2242;
        let src = r#"echo "could not break the matcher — this case discriminates nothing""#;
        assert!(
            !sc2242::check(src).diagnostics.is_empty(),
            "SC2242 must report the RAW sentence — otherwise the masked row \
             below passes for a rule that fires on nothing"
        );
        assert!(
            sc2242::check(&mask_literals(src)).diagnostics.is_empty(),
            "and must be silent once the literal is masked"
        );
    }

    #[test]
    fn test_GH226_quoting_allowlisted_rules_find_nothing_in_a_pure_literal() {
        // The property the allowlist exists for: given a line that is entirely
        // a quoted string, no allowlisted rule may report anything once the
        // literal is masked — whatever shell-looking text the string contains.
        let sources = [
            // No `$10` here: an expansion inside double quotes is real code,
            // and SC1037 is right to report it. Only the *text* is masked.
            r#"echo "if [ x] ; then for i in done ] function(a,b) ( ) fi""#,
            r#"echo 'case x in [0-9]) do done esac ] { } function f(a) [[ ]] $10'"#,
            r#"printf '  x Found [[ ]] (bash-specific) and function keyword
'"#,
            // #332's own sentence. `case` opens a depth and `break` is found
            // inside `break the matcher`, so SC2242 reported prose as a
            // break outside a case. Masked, there is no keyword to count.
            r#"echo "could not break the matcher — this case discriminates nothing""#,
        ];
        for src in sources {
            let masked = mask_literals(src);
            for (code, check) in allowlisted_checks() {
                let found = check(&masked);
                assert!(
                    found.diagnostics.is_empty(),
                    "{code} fired inside a string literal: {:?} on {src}",
                    found
                        .diagnostics
                        .iter()
                        .map(|d| &d.message)
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    // ---- adversarial review regressions ----

    #[test]
    fn test_GH226_quoting_heredoc_marker_in_a_comment_opens_nothing() {
        // The worst regression the review found: a line of documentation
        // mentioning `<<'PY'` opened a body that never closed, and once the
        // heredoc filter reached the CLI that silenced EVERY rule for the rest
        // of the file.
        let src = "#!/bin/sh\n# embed python with <<'PY' ... PY\neval \"$USER_INPUT\"\n";
        assert!(quoted_heredoc_lines(src).is_empty());
        assert_eq!(mask_literals(src).lines().nth(2), src.lines().nth(2));
    }

    #[test]
    fn test_GH226_quoting_heredoc_marker_in_a_string_opens_nothing() {
        let src = "sed -i \"s/<<'EOF'/<<EOF/\" gen.sh\neval \"$X\"\n";
        assert!(quoted_heredoc_lines(src).is_empty());
    }

    #[test]
    fn test_GH226_quoting_unterminated_heredoc_does_not_blind_the_file() {
        // Mirror of the unterminated-quote fail-safe.
        let src = "cat <<'EOF'\nreport\neval \"$USER_INPUT\"\n";
        assert!(quoted_heredoc_lines(src).is_empty());
        assert_eq!(mask_literals(src), src);
    }

    #[test]
    fn test_GH226_quoting_terminated_heredoc_is_still_reported() {
        let src = "cat <<'EOF'\nreport [0-9]\nEOF\necho ok\n";
        assert_eq!(quoted_heredoc_lines(src), [2].into_iter().collect());
    }

    #[test]
    fn test_GH226_quoting_unquoted_heredoc_is_not_a_quoted_region() {
        let src = "cat <<EOF\nvalue $x\nEOF\n";
        assert!(quoted_heredoc_lines(src).is_empty());
    }

    #[test]
    fn test_GH226_quoting_bare_arithmetic_left_shift_is_not_a_heredoc() {
        // `(( a << b ))` left the stack empty, so `<<` looked like a heredoc
        // opener and masked the rest of the file as its body.
        let src = "(( mask = one << shift ))\nif [ -f y]; then :; fi\n";
        assert_eq!(mask_literals(src), src);
        assert!(quoted_heredoc_lines(src).is_empty());
    }

    #[test]
    fn test_GH226_quoting_ansi_c_escaped_apostrophe_keeps_parity() {
        // `$'don\'t'` is ONE word. Treating `$'` as a bare `$` plus an ordinary
        // `'` flipped quote parity for the rest of the file, in both directions.
        let src = concat!(r#"x=$'don\'t' ; echo 'ok'"#, "\n");
        let regions = QuotedRegions::analyze(src);
        // The ANSI-C literal body is text ...
        assert!(
            regions.is_literal(1, 7),
            "the `don` inside $'...' is literal"
        );
        // ... and the trailing `'ok'` is still recognised as its own literal,
        // which only holds if the escaped apostrophe did not close the region.
        assert!(regions.is_literal(1, 21), "'ok' must still be a literal");
    }

    #[test]
    fn test_GH226_quoting_ansi_c_does_not_leak_into_later_lines() {
        let src = concat!(
            r#"printf $'bad \'%s\'' "$c""#,
            "\n",
            "if [ -f y]; then :; fi\n"
        );
        let regions = QuotedRegions::analyze(src);
        assert!(!regions.is_literal(2, 10), "line 2 must stay lintable");
    }

    #[test]
    fn test_GH226_quoting_unterminated_quote_does_not_panic() {
        for src in [
            "echo 'unterminated",
            "echo \"unterminated",
            "x=$(",
            "x=${",
            "cat <<",
        ] {
            let _ = QuotedRegions::analyze(src);
        }
    }

    /// No allowlisted rule may report a position that lies inside a literal —
    /// checked through `lint_shell`, the path callers actually use.
    ///
    /// This is general over the whole allowlist, so it needs no per-rule
    /// fixture, and it guards a divergence the module-existence test above
    /// cannot see: `mod_lint_2.rs` derives masked-vs-unmasked from
    /// [`is_quote_sensitive`], but `mod_lint.rs` HARDCODES the choice at each
    /// call site (`sc1014::check(&masked)` beside `sc1017::check(source)`).
    /// Adding a code to the allowlist therefore did nothing on that path, and
    /// nothing failed. SC1028 and SC2104 were added and were still quote-blind
    /// until their call sites were changed by hand; this test is what makes the
    /// next such addition fail loudly instead of silently.
    #[test]
    fn test_GH226_no_allowlisted_rule_reports_inside_a_literal() {
        // Real lines from the infra fleet's machine scripts, each of which put
        // shell-looking punctuation inside a string where it is prose.
        let corpus = [
            r#"[ $# -gt 0 ] || { echo 'usage: rag [--source|--videos]' >&2; exit 2; }"#,
            r#"log "still waiting for the NAS (${waited}s elapsed)""#,
            r#"echo "corpus built; intel's rag-reindex.timer runs daily." >&2"#,
            r#"die "usage: nas-move.sh <source-dir> [--execute]""#,
            r#"grep "^Diff in" "$file""#,
            r#"export PATTERN="PMAT-[0-9]{4}""#,
        ];

        for src in corpus {
            let regions = QuotedRegions::analyze(src);
            for d in crate::linter::lint_shell(src).diagnostics {
                if !is_quote_sensitive(&d.code) {
                    continue;
                }
                assert!(
                    !regions.is_literal(d.span.start_line, d.span.start_col),
                    "{} reported at {}:{}, which is inside a string literal — \
                     it is allowlisted, so it should have been given masked source.\n  {src}",
                    d.code,
                    d.span.start_line,
                    d.span.start_col
                );
            }
        }
    }
}

#[cfg(test)]
mod tests_case_pattern_paren {
    use super::*;

    /// A `case` pattern's `)` must not close an enclosing `$( … )`.
    ///
    /// Found in infra's `ci-blackbox.sh`. The `)` of `*.gz)` popped the
    /// `Ctx::Paren` that `$(` had pushed, so the scanner believed it was back
    /// inside the outer `"…"`. The `'` opening the embedded awk program then
    /// read as literal text, the awk body was never masked, and every
    /// quote-sensitive rule fired on awk syntax (SC1007 on `ts = 1`, SC1065 on
    /// `function f(a, b)`). `bash -n` and `shellcheck` both accept the script.
    const CASE_IN_SUBSHELL: &str = r#"raw="$(
    case "$f" in
        *.gz) echo a ;;
    esac
    awk '
        match($0, /"a":"[^"]+"/) {
            ts = 1
        }'
)"
"#;

    #[test]
    fn case_pattern_paren_does_not_close_command_substitution() {
        let masked = mask_literals(CASE_IN_SUBSHELL);
        // The awk body is a single-quoted literal, so `ts = 1` must be masked.
        let body = masked.lines().nth(6).unwrap_or_default();
        assert!(
            !body.contains("ts = 1"),
            "awk body left unmasked: {body:?}\nfull:\n{masked}"
        );
    }

    /// The leading-paren spelling `(*.gz)` is the same pattern, balanced.
    #[test]
    fn leading_paren_case_pattern_also_balances() {
        let src = "x=\"$(\n    case \"$f\" in\n        (*.gz) echo a ;;\n    esac\n    awk '\n        ts = 1\n    '\n)\"\n";
        let masked = mask_literals(src);
        let body = masked.lines().nth(5).unwrap_or_default();
        assert!(!body.contains("ts = 1"), "unmasked: {body:?}");
    }

    /// MUST STILL WORK: a real `$( … )` still closes, so text after it is code
    /// again and is NOT masked.
    #[test]
    fn command_substitution_still_closes_without_a_case() {
        let src = "x=\"$(echo hi)\"\nts = 1\n";
        let masked = mask_literals(src);
        assert!(
            masked.lines().nth(1).unwrap_or_default().contains("ts = 1"),
            "code after the substitution was masked: {masked:?}"
        );
    }

    /// MUST STILL WORK: a genuine single-quoted literal is still masked, so
    /// quote-sensitive rules stay blind to its contents.
    #[test]
    fn plain_single_quoted_literal_is_still_masked() {
        let masked = mask_literals("echo 'ts = 1'\n");
        assert!(!masked.contains("ts = 1"), "literal not masked: {masked:?}");
    }

    /// MUST STILL WORK: `esac` ends the case, so a later `)` closes its `$(`
    /// normally and the following line is code.
    #[test]
    fn paren_after_esac_still_closes_the_substitution() {
        let src = "x=\"$(\n    case \"$f\" in\n        a) echo a ;;\n    esac\n)\"\nts = 1\n";
        let masked = mask_literals(src);
        assert!(
            masked.lines().nth(5).unwrap_or_default().contains("ts = 1"),
            "code after esac+) was masked:\n{masked}"
        );
    }
}

#[cfg(test)]
mod tests_allowlist_is_wired {
    use super::{is_quote_sensitive, is_quote_sensitive_module, QUOTE_SENSITIVE_RULES};

    /// Every rule named in [`QUOTE_SENSITIVE_RULES`] must actually be invoked
    /// by `lint_shell`, and no call site may choose its input by hand.
    ///
    /// The allowlist and that dispatch used to be two hand-maintained lists
    /// with nothing tying them together — the shape of bashrs#266, where the
    /// stdlib whitelist and the emitter dispatch disagreed and the suite
    /// asserted the wrong thing. Adding `SC2188` to the allowlist changed
    /// nothing at the CLI because the call site still passed `source`, while a
    /// rule-level unit test passed.
    ///
    /// GH-272 removed the second list: `lint_shell` now writes `apply!(scNNNN)`
    /// and the macro asks [`is_quote_sensitive_module`] which input to hand
    /// over, so a call site can no longer disagree with the allowlist. This
    /// test kept the guarantee the textual check gave, in the two ways it can
    /// still be broken:
    ///
    /// 1. a rule named in the allowlist that `lint_shell` never invokes at all
    ///    (the allowlist entry then does nothing, and nobody finds out);
    /// 2. a call site that goes back to naming its own input, which puts the
    ///    hand-maintained second list straight back.
    #[test]
    fn every_quote_sensitive_rule_receives_the_masked_source() {
        let dispatch = include_str!("rules/mod_lint.rs");
        let mut hand_wired = Vec::new();
        let mut missing = Vec::new();

        for code in QUOTE_SENSITIVE_RULES {
            let module = code.to_ascii_lowercase();
            // A hand-written input choice is exactly what `apply!` exists to
            // remove; catching either spelling catches a partial revert too.
            if dispatch.contains(&format!("{module}::check(source)"))
                || dispatch.contains(&format!("{module}::check(&masked)"))
            {
                hand_wired.push(*code);
                continue;
            }
            if !dispatch.contains(&format!("apply!({module});")) {
                missing.push(*code);
            }
        }

        assert!(
            hand_wired.is_empty(),
            "quote-sensitive rules whose input is chosen BY HAND in \
             mod_lint.rs — that is the second list GH-272 deleted, and it can \
             drift from the allowlist again: {hand_wired:?}"
        );
        assert!(
            missing.is_empty(),
            "quote-sensitive rules not dispatched from mod_lint.rs at all: \
             {missing:?}"
        );
    }

    /// The macro asks by MODULE name (`sc2188`); the suppression paths ask by
    /// CODE (`SC2188`). Both must answer from the one allowlist, or the CLI and
    /// `lint_shell_filtered` diverge again by a different route.
    #[test]
    fn the_module_spelling_and_the_code_spelling_agree() {
        for code in QUOTE_SENSITIVE_RULES {
            assert!(is_quote_sensitive(code), "{code} not sensitive by code");
            assert!(
                is_quote_sensitive_module(&code.to_ascii_lowercase()),
                "{code} not sensitive by module name"
            );
        }
        // ...and a rule that is NOT in the allowlist must answer no to both,
        // so this test cannot be passed by a function that returns `true`.
        assert!(!is_quote_sensitive("SC2086"));
        assert!(!is_quote_sensitive_module("sc2086"));
    }
}

/// bashrs#362: the inert mask, and the list that routes rules to it.
#[cfg(test)]
mod tests_expansion_rules {
    use super::*;

    /// One of each: `'...'`, `"..."`, `$'...'`, a trailing comment, a
    /// quoted-delimiter heredoc and an unquoted one.
    const MIXED: &str = "a='$x' b=\"$y\" c=$'\\$z' # $w\ncat <<'Q'\n$v\nQ\ncat <<U\n$u\nU\n";

    #[test]
    fn inert_masks_only_text_that_cannot_expand() {
        let m = mask_inert(MIXED);
        assert_eq!(m.len(), MIXED.len(), "masking must preserve byte offsets");
        for gone in ["$x", "$z", "$w", "$v"] {
            assert!(
                !m.contains(gone),
                "{gone} cannot expand and must be masked: {m}"
            );
        }
        for kept in ["\"$y\"", "$u"] {
            assert!(
                m.contains(kept),
                "{kept} expands and must stay visible: {m}"
            );
        }
        assert!(
            m.contains(" #"),
            "the comment marker survives, as in mask_literals: {m}"
        );
    }

    /// Everything inert is literal; the reverse is what the inert mask is for.
    #[test]
    fn inert_is_a_subset_of_literal() {
        let (lit, inert) = (mask_literals(MIXED), mask_inert(MIXED));
        for ((s, l), i) in MIXED.bytes().zip(lit.bytes()).zip(inert.bytes()) {
            assert!(
                i == s || l != s,
                "a byte masked as inert was left alone by mask_literals:\n{lit}\n{inert}"
            );
        }
        // The literal mask keeps `$y` inside "..." visible too; what separates
        // the two is the unquoted heredoc body, blanked by one and not the other.
        assert_ne!(lit, inert, "the unquoted heredoc body must differ");
        assert!(!lit.contains("$u") && inert.contains("$u"));
    }

    /// The EOF fail-safe covers the inert mask too: an unterminated quote must
    /// not blind the expansion rules for the rest of the file.
    #[test]
    fn an_unterminated_quote_does_not_blind_the_expansion_rules() {
        let src = "echo ok\necho 'never closed $x\necho $y\n";
        assert_eq!(mask_inert(src), src);
    }

    #[test]
    fn expansion_rules_are_disjoint_from_quote_sensitive_rules() {
        for code in EXPANSION_RULES {
            assert!(
                !is_quote_sensitive(code),
                "{code} is in both lists; mask_literals would hide \"$x\" from it"
            );
        }
    }

    #[test]
    fn rule_inputs_route_each_list_to_its_own_view() {
        let inputs = RuleInputs::new(MIXED);
        let (lit, inert) = (mask_literals(MIXED), mask_inert(MIXED));
        for code in EXPANSION_RULES {
            assert_eq!(inputs.for_code(code), inert, "{code} by code");
            assert_eq!(
                inputs.for_module(&code.to_ascii_lowercase()),
                inert,
                "{code} by module name"
            );
        }
        assert_eq!(inputs.for_code("SC1020"), lit, "a quote-sensitive rule");
        assert_eq!(inputs.for_module("sc1020"), lit);
        // A rule on neither list sees the source, so this cannot be passed by
        // routing everything to one view.
        assert_eq!(inputs.for_code("SC2034"), MIXED);
        assert_eq!(inputs.for_module("sc2034"), MIXED);
        assert!(!is_expansion_rule("SC2034") && !is_expansion_module("sc2034"));
        assert_eq!(inputs.literal(), lit);
    }
}

#[cfg(test)]
mod heredoc_opener_tests {
    use super::*;

    fn body(src: &str) -> Vec<usize> {
        let mut v: Vec<usize> = heredoc_body_lines(src).into_iter().collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn arith_paren_shift_is_not_an_opener() {
        assert!(body("m=$(( (1 << shift) - 1 ))\nls $F\nshift\n").is_empty());
        assert!(body("(( f |= (1 << n) ))\nls $F\nn\n").is_empty());
    }

    #[test]
    fn brace_expansion_is_not_an_opener() {
        assert!(body("x=${y:-<<EOF}\nls $F\nEOF\n").is_empty());
        assert!(body("m=\"${1:-cat <<EOF}\"\nls $F\nEOF\n").is_empty());
    }

    #[test]
    fn multiline_expansion_after_opener_delays_body() {
        assert_eq!(
            body("cmd <<EOF $(\n echo $D\n) $F\nbody\nEOF\nls $G\n"),
            [4]
        );
        assert_eq!(
            body("cmd <<EOF \"$(\n echo $D\n)\" $F\nbody\nEOF\nls $G\n"),
            [4]
        );
        assert_eq!(body("cmd <<EOF ${V:-\n d} $F\nbody\nEOF\nls $G\n"), [3]);
    }

    #[test]
    fn continued_opener_line_delays_body() {
        assert_eq!(body("cmd <<EOF \\\n  $F\nbody\nEOF\nls $G\n"), [3]);
    }

    #[test]
    fn plain_and_backslash_quoted_heredocs_still_work() {
        assert_eq!(body("cat <<EOF\nb $A\nEOF\nls $F\n"), [2]);
        assert_eq!(body("cat <<\\EOF\nb $A\nEOF\nls $F\n"), [2]);
        assert_eq!(body("x=$(cat <<EOF\nb\nEOF\n)\nls $F\n"), [2]);
    }
}
