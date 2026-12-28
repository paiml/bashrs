//! #1503: scopes, blocks, matches, arrays and calls in the script of `bashrs build` mean what they
//! mean in Rust, or the build is refused.
//!
//! Contract: `.pmat-work/1503/contract.json`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;

include!("fragments/rustc_judges_programs.rs");

#[test]
fn test_1503_programs_match_rustc_or_are_refused() {
    assert_faithful(include_str!("fixtures/issue_1503.txt"), 307);
}

/// SCOPE-003, and the form of the script: what needs no rewriting is not rewritten.
#[test]
fn test_1503_a_program_without_collisions_keeps_its_names_and_its_form() {
    let source = r#"
        fn show(level: u32) -> u32 { return if level > 3 { 1 } else { 2 }; }
        fn main() {
            let count = 4;
            match count { 1 => println!("one"), other => println!("many") }
            let size = if count > 3 { 5 } else { 6 };
            println!("{} {}", size, show(count));
            match count { n if n > 3 => println!("{}", n), _ => println!("few") }
            match size { n if n > 9 => println!("{}", n), _ => println!("small") }
        }"#;
    let script = bashrs::transpile(source, &bashrs::Config::default()).unwrap();
    let body = script.split("# Cleanup").next().unwrap();
    let start = body.find("show() {").unwrap();
    let expected = include_str!("fixtures/issue_1503_form.sh");
    assert_eq!(body[start..].trim_end(), expected.trim_end());
}

/// An error names the line, and a number is written with `echo` in the indent of its block.
#[test]
fn test_1503_errors_name_the_line_and_values_have_an_indent() {
    let build = |source: &str| bashrs::transpile(source, &bashrs::Config::default());
    let source = "fn main() {\n\n    let n = 2;\n    let a = [0; n];\n}";
    let error = build(source).unwrap_err().to_string();
    assert!(error.contains("line 4"), "{error}");

    let source = "fn f(a: u32) -> u32 { if a > 1 { return a + 1; } a - 1 }\n\
                  fn main() { println!(\"{}\", f(3)); }";
    let script = build(source).unwrap();
    assert!(
        script.contains("\n            echo $((a + 1))\n"),
        "{script}"
    );
    assert!(script.contains("\n        echo $((a - 1))\n"), "{script}");

    let source = "fn tell(word: &str) { println!(\"{}\", word); }\n\
                  fn main() { let n = 1; tell(\"a\"); println!(\"{}\", n); }";
    let script = build(source).unwrap();
    assert!(
        script.contains("word=\"$1\"") && script.contains("n='1'"),
        "{script}"
    );

    let script = build("fn main() { let n = arg(1); if n == 5 { println!(\"a\"); } }").unwrap();
    assert!(script.contains("-eq 5"), "{script}");
}

/// One step of a random program. The numbers choose among the names in scope.
#[derive(Debug, Clone)]
enum Step {
    Let(usize, u32),
    LetFrom(usize, usize, u32),
    Assign(usize, usize, u32),
    Print(usize),
    If(usize, Vec<Step>, Vec<Step>),
    For(usize, u32, Vec<Step>),
    Block(Vec<Step>),
    Call(usize),
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let leaf = prop_oneof![
        (0..3usize, 0..50u32).prop_map(|(name, value)| Step::Let(name, value)),
        (0..3usize, 0..9usize, 1..9u32).prop_map(|(to, from, k)| Step::LetFrom(to, from, k)),
        (0..9usize, 0..9usize, 1..9u32).prop_map(|(to, from, k)| Step::Assign(to, from, k)),
        (0..9usize).prop_map(Step::Print),
        (0..9usize).prop_map(Step::Call),
    ];
    let step = leaf.prop_recursive(3, 24, 5, |inner| {
        let block = || prop::collection::vec(inner.clone(), 1..5);
        prop_oneof![
            (0..9usize, block(), block()).prop_map(|(of, a, b)| Step::If(of, a, b)),
            (0..3usize, 1..3u32, block()).prop_map(|(name, n, body)| Step::For(name, n, body)),
            block().prop_map(Step::Block),
        ]
    });
    prop::collection::vec(step, 2..8)
}

const NAMES: [&str; 3] = ["x", "y", "z"];

/// Runs the steps by the rules of Rust: a `let` lives until the end of its block.
struct Interpreter {
    scopes: Vec<Vec<(usize, u32)>>,
    out: String,
}

impl Interpreter {
    fn visible(&self) -> Vec<usize> {
        let mut names: Vec<usize> = self
            .scopes
            .iter()
            .flatten()
            .map(|(name, _)| *name)
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn slot(&mut self, choice: usize) -> &mut (usize, u32) {
        let visible = self.visible();
        let name = visible[choice % visible.len()];
        let mut slots = self
            .scopes
            .iter_mut()
            .rev()
            .flat_map(|s| s.iter_mut().rev());
        slots.find(|(n, _)| *n == name).unwrap()
    }

    fn bind(&mut self, name: usize, value: u32) {
        self.scopes.last_mut().unwrap().push((name, value));
    }

    fn block(&mut self, steps: &[Step], bound: Option<(usize, u32)>) {
        self.scopes.push(bound.into_iter().collect());
        steps.iter().for_each(|step| self.step(step));
        self.scopes.pop();
    }

    fn step(&mut self, step: &Step) {
        match step {
            Step::Let(name, value) => self.bind(*name, *value),
            Step::LetFrom(name, from, k) => {
                let value = self.slot(*from).1 + k;
                self.bind(*name, value);
            }
            Step::Assign(to, from, k) => {
                let value = self.slot(*from).1 + k;
                self.slot(*to).1 = value;
            }
            Step::Print(of) => {
                let value = self.slot(*of).1;
                self.out.push_str(&format!("{value}\n"));
            }
            Step::If(of, yes, no) => {
                let branch = if self.slot(*of).1 > 20 { yes } else { no };
                self.block(branch, None);
            }
            Step::For(name, n, body) => (0..*n).for_each(|i| self.block(body, Some((*name, i)))),
            Step::Block(body) => self.block(body, None),
            Step::Call(of) => {
                let x = self.slot(*of).1;
                self.out.push_str(&format!("{} {x}\n", x + 1));
            }
        }
    }
}

/// The Rust source of the steps. `scopes` has the names, to choose the same ones.
fn render(steps: &[Step], scopes: &mut Vec<Vec<usize>>, out: &mut String) {
    let pick = |scopes: &[Vec<usize>], choice: usize| {
        let mut names: Vec<usize> = scopes.iter().flatten().copied().collect();
        names.sort_unstable();
        names.dedup();
        NAMES[names[choice % names.len()]]
    };
    let block = |body: &[Step], bound: Option<usize>, scopes: &mut Vec<Vec<usize>>| {
        let mut text = String::new();
        scopes.push(bound.into_iter().collect());
        render(body, scopes, &mut text);
        scopes.pop();
        text
    };
    for step in steps {
        let line = match step {
            Step::Let(name, value) => {
                scopes.last_mut().unwrap().push(*name);
                format!("let mut {} = {value};", NAMES[*name])
            }
            Step::LetFrom(name, from, k) => {
                let from = pick(scopes, *from);
                scopes.last_mut().unwrap().push(*name);
                format!("let mut {} = {from} + {k};", NAMES[*name])
            }
            Step::Assign(to, from, k) => {
                format!("{} = {} + {k};", pick(scopes, *to), pick(scopes, *from))
            }
            Step::Print(of) => format!("println!(\"{{}}\", {});", pick(scopes, *of)),
            Step::If(of, yes, no) => {
                let of = pick(scopes, *of);
                let (yes, no) = (block(yes, None, scopes), block(no, None, scopes));
                format!("if {of} > 20 {{\n{yes}}} else {{\n{no}}}")
            }
            Step::For(name, n, body) => {
                let body = block(body, Some(*name), scopes);
                format!("for {} in 0..{n} {{\n{body}}}", NAMES[*name])
            }
            Step::Block(body) => format!("{{\n{}}}", block(body, None, scopes)),
            Step::Call(of) => format!("p({});", pick(scopes, *of)),
        };
        out.push_str(&line);
        out.push('\n');
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// SCOPE-001, SCOPE-002: a script has the output that the scopes of Rust give, also around a call
    /// to a function that uses the same names.
    #[test]
    fn prop_1503_random_scopes_print_what_rust_prints(steps in steps()) {
        let mut interpreter = Interpreter { scopes: vec![vec![(0, 7)]], out: String::new() };
        steps.iter().for_each(|step| interpreter.step(step));
        let mut body = String::new();
        render(&steps, &mut vec![vec![0]], &mut body);
        let source = format!(
            "fn p(x: u32) {{ let y = x + 1; for z in 0..1 {{ println!(\"{{}} {{}}\", y + z, x); }} }}\n\
             fn main() {{\nlet mut x = 7;\n{body}}}\n"
        );
        let script = bashrs::transpile(&source, &bashrs::Config::default()).expect("builds");
        let (stdout, stderr, code) = run(std::process::Command::new("dash").arg("-c").arg(&script));
        prop_assert_eq!(code, Some(0), "{}\n{}\n{}", stderr, source, script);
        prop_assert_eq!(stdout, interpreter.out, "{}\n{}", source, script);
    }
}
