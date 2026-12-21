#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use proptest::prelude::*;

fn forks(script: &str) -> u64 {
    static_forks(script).unwrap_or_else(|| panic!("`{script}` should parse"))
}

#[test]
fn test_SPR_010_forks_contract_examples() {
    let cases: [(&str, u64); 12] = [
        ("true", 0),
        ("ls >/dev/null", 1),
        ("echo hi | wc -l", 2),
        ("ls | sort | uniq", 3),
        ("x=$(date)", 2),
        ("(cd /tmp; ls)", 2),
        ("sleep 1 &", 2),
        ("for f in a b; do ls \"$f\"; done", 1),
        ("$cmd x", 1),
        ("echo a; echo b", 0),
        ("ls | sort", 2),
        ("echo ab", 0),
    ];
    for (script, want) in cases {
        assert_eq!(forks(script), want, "{script}");
    }
}

#[test]
fn test_SPR_010_forks_builtin_list_is_closed_at_38_distinct_names() {
    let mut names: Vec<&str> = BUILTINS.to_vec();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 38);
    for name in BUILTINS {
        assert_eq!(forks(name), 0, "{name}");
    }
    assert_eq!(forks("ls"), 1);
    // `command` is in the list, but it counts by what it runs (see the `command` test below).
    assert_eq!(forks("command ls"), 1);
}

#[test]
fn test_SPR_010_forks_nameless_commands_count_nothing() {
    assert_eq!(forks("x=1"), 0);
    assert_eq!(forks("x=1 y=2"), 0);
    assert_eq!(forks(">out"), 0);
    assert_eq!(forks("x=1 ls"), 1);
    assert_eq!(forks(""), 0);
    assert_eq!(forks("# only a comment\n\n"), 0);
}

#[test]
fn test_SPR_010_forks_pipeline_stages() {
    assert_eq!(forks("echo a | cat"), 2);
    assert_eq!(forks("echo a | echo b"), 2);
    assert_eq!(forks("{ echo a; } | cat"), 2);
    assert_eq!(forks("(echo a) | cat"), 2);
    assert_eq!(forks("x=1 | cat"), 1);
    // a function definition as a stage counts none itself: only `ls` in its body and `cat`
    assert_eq!(forks("f() { ls; } | cat"), 2);
    assert_eq!(forks("! ls | wc"), 2);
    assert_eq!(forks("while true; do echo a; done | cat"), 2);
}

#[test]
fn test_SPR_010_forks_substitutions_and_background() {
    assert_eq!(forks("echo $(date)"), 2);
    assert_eq!(forks("echo `date`"), 2);
    assert_eq!(forks("echo \"$(date)\""), 2);
    assert_eq!(forks("echo $(echo $(date))"), 3);
    assert_eq!(forks("echo $((1 + 2))"), 0);
    assert_eq!(forks("echo $(( $(date +%s) + 1 ))"), 2);
    assert_eq!(forks("echo '$(date)'"), 0);
    assert_eq!(forks("echo ${x:-$(date)}"), 2);
    assert_eq!(forks("ls & ls &"), 4);
    assert_eq!(forks("echo a &"), 1);
}

#[test]
fn test_SPR_010_forks_compound_commands_and_lists() {
    assert_eq!(forks("if ls; then echo a; else echo b; fi"), 1);
    assert_eq!(forks("if true; then ls; elif ls; then ls; fi"), 3);
    assert_eq!(forks("while ls; do sleep 1; done"), 2);
    assert_eq!(forks("until true; do :; done"), 0);
    assert_eq!(forks("case $x in a|b) ls;; *) ;; esac"), 1);
    assert_eq!(forks("case $x in (a) ls ;; esac"), 1);
    assert_eq!(forks("case $x in a) ls\nesac"), 1);
    assert_eq!(forks("{ ls; ls; }"), 2);
    assert_eq!(forks("ls && ls || ls"), 3);
    assert_eq!(forks("f() { ls; }\nf"), 2);
    assert_eq!(forks("f() (ls)"), 2);
    assert_eq!(forks("for i; do ls; done"), 1);
    assert_eq!(forks("for i in 1 2 3\ndo\n  ls\ndone"), 1);
}

#[test]
fn test_SPR_010_forks_quoting_escapes_and_heredocs() {
    assert_eq!(forks("echo \"a b\" 'c d' e\\ f"), 0);
    assert_eq!(forks("echo a\\\nb"), 0);
    assert_eq!(forks("ls \\\n  -l"), 1);
    assert_eq!(forks("cat <<EOF\nhello $(date)\nEOF\n"), 3);
    assert_eq!(forks("cat <<'EOF'\nhello $(date)\nEOF\n"), 1);
    assert_eq!(forks("cat <<-EOF\n\t$(date)\n\tEOF\nls"), 4);
    assert_eq!(forks("echo a 2>&1"), 0);
    assert_eq!(forks("ls 2>/dev/null >&2"), 1);
    assert_eq!(forks("echo a#b # trailing"), 0);
    assert_eq!(forks("echo $# $? $$ $@ ${#x} ${x%%.*}"), 0);
}

#[test]
fn test_SPR_010_forks_syntax_errors_have_no_count() {
    let broken = [
        "echo 'unterminated",
        "echo \"unterminated",
        "echo $(date",
        "echo `date",
        "(ls",
        "ls)",
        "fi",
        "if true; then ls",
        "if true; fi",
        "while true; do ls",
        "for 1x; do ls; done",
        "case x in a) ls;;",
        "cat <<EOF\n$(date\nEOF\n",
        "ls &&",
        "| ls",
        "ls | | ls",
        "ls >",
        "echo a foo()",
        "()",
        "{ }",
        "echo ${x",
        "echo $((1 + 2",
        ";;",
        // dash accepts this; the reader does not, so it has no count (stated in the contract).
        "a() b() { :; }",
        "do",
    ];
    for script in broken {
        assert_eq!(static_forks(script), None, "{script}");
    }
}

#[test]
fn test_SPR_010_forks_depth_limit_gives_none() {
    let deep = format!("{}ls{}", "(".repeat(150), ")".repeat(150));
    assert_eq!(static_forks(&deep), None);
    let fine = format!("{}ls{}", "(".repeat(20), ")".repeat(20));
    assert_eq!(static_forks(&fine), Some(21));
}

#[test]
fn test_SPR_010_forks_count_is_deterministic() {
    for script in ["ls | sort | uniq", "x=$(date)", "echo a; echo b"] {
        assert_eq!(static_forks(script), static_forks(script));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn test_SPR_010_forks_never_panics_and_is_deterministic(
        script in proptest::string::string_regex("[a-z=$(){}|&;<>\"'`\\\\ \n#!0-9-]{0,60}").unwrap()
    ) {
        let first = static_forks(&script);
        prop_assert_eq!(first, static_forks(&script));
        if let Some(n) = first {
            prop_assert!(n <= u64::try_from(script.len()).unwrap() + 1);
        }
    }

    #[test]
    fn test_SPR_010_forks_never_panics_on_arbitrary_text(script in ".{0,80}") {
        let _ = static_forks(&script);
    }
}

// D3: `command` runs what it is given; dash measured with strace (clone count) on this host.
#[test]
fn test_SPR_010_forks_command_counts_by_what_it_runs() {
    // `command <external>` starts a process; a builtin operand and the -v/-V lookups start none.
    for (script, want) in [
        ("command ls", 1),
        ("command -p ls", 1),
        ("command -- ls", 1),
        ("command command ls", 1),
        ("command $x", 1),
        ("command ls | cat", 2),
        ("command echo hi", 0),
        ("command -p echo hi", 0),
        ("command command echo hi", 0),
        ("command exec echo hi", 0),
        ("command exit 0", 0),
        ("command", 0),
        ("command -v ls", 0),
        ("command -V ls", 0),
        ("command -pv ls", 0),
        ("command -vp ls", 0),
        ("command -p -v ls", 0),
        ("command -v -- ls", 0),
        ("command -v ls | cat", 2),
        // After `--` the word is the command name: `-v` is looked up as a program and fails to run.
        ("command -- -v ls", 1),
        // dash rejects the option and starts nothing; the count is conservative.
        ("command -x ls", 1),
    ] {
        assert_eq!(forks(script), want, "{script}");
    }
}

// D4: the function-definition chain recurses through `command`; it must stop at the depth limit.
#[test]
fn test_SPR_010_forks_function_definition_chain_is_depth_bounded() {
    let chain = "a() ".repeat(1_000_000);
    assert_eq!(static_forks(&chain), None);
    let shorter = "a() ".repeat(150);
    assert_eq!(static_forks(&shorter), None);
}

// The same overflow class through `${ ... ${ ... }}`.
#[test]
fn test_SPR_010_forks_nested_parameter_expansions_are_depth_bounded() {
    let nested = format!("echo {}", "${x:-".repeat(1_000_000));
    assert_eq!(static_forks(&nested), None);
    let fine = format!("echo {}x{}", "${x:-".repeat(10), "}".repeat(10));
    assert_eq!(static_forks(&fine), Some(0));
}

// D5: dash 0.5 (this host), `dash -n`: these bodies are syntax errors, these are not.
#[test]
fn test_SPR_010_forks_heredoc_body_errors_have_no_count() {
    for script in [
        "cat <<EOF\n$(date\nEOF\n",
        "cat <<EOF\n`date\nEOF\n",
        "cat <<EOF\n${x\nEOF\n",
        "cat <<EOF\n$((1+\nEOF\n",
        "cat <<EOF\n$(date",
        "cat <<EOF\n$(date\n",
        "echo $(cat <<EOF\n$(date\nEOF\n)",
        "echo `cat <<EOF\n$(date\nEOF\n`",
    ] {
        assert_eq!(static_forks(script), None, "{script}");
    }
    for (script, want) in [
        ("cat <<EOF\n\"unterminated\nEOF\n", 1),
        ("cat <<EOF\n'unterminated\nEOF\n", 1),
        ("cat <<'EOF'\n$(date\nEOF\n", 1),
        ("cat <<EOF\n$(date)\nEOF\n", 3),
        ("cat <<EOF", 1),
    ] {
        assert_eq!(static_forks(script), Some(want), "{script}");
    }
}

// #1304: a run of `command` words must not use one stack frame per word. The count runs on
// a thread with a small stack, so recursion per word would overflow it and abort the test
// binary; a loop does not.
#[test]
fn test_SPR_010_forks_a_long_chain_of_command_words_uses_bounded_stack() {
    let run = |tail: &'static str| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut script = "command ".repeat(100_000);
                script.push_str(tail);
                static_forks(&script)
            })
            .expect("thread starts")
            .join()
            .expect("thread ends without a panic")
    };
    // The last word decides: a builtin runs in the shell, anything else is one process.
    assert_eq!(run("cd /"), Some(0));
    assert_eq!(run("ls"), Some(1));
    assert_eq!(run("-- ls"), Some(1));
    assert_eq!(run("-v ls"), Some(0));
    // The chain with nothing after it runs nothing.
    assert_eq!(run(""), Some(0));
}

// F-SPR-014: the opaque-command reader.

fn opaque(script: &str) -> Vec<(String, bool)> {
    opaque_commands(script)
        .unwrap_or_else(|| panic!("`{script}` should parse"))
        .into_iter()
        .map(|c| (c.text, c.literal))
        .collect()
}

fn one(text: &str, literal: bool) -> Vec<(String, bool)> {
    vec![(text.to_string(), literal)]
}

#[test]
fn test_SPR_014_opaque_commands_reads_every_hiding_form() {
    assert_eq!(opaque("eval \"echo a\""), one("eval \"echo a\"", true));
    assert_eq!(opaque("x=1 eval y"), one("eval y", true));
    assert_eq!(opaque("command eval y"), one("command eval y", true));
    assert_eq!(
        opaque("command command exec y"),
        one("command command exec y", true)
    );
    assert_eq!(opaque("command -- eval y"), one("command -- eval y", true));
    assert_eq!(opaque("command -p eval y"), one("command -p eval y", true));
    assert_eq!(
        opaque("FOO=1 env ls >/dev/null"),
        one("env ls >/dev/null", true)
    );
    for name in [
        "eval", "exec", ".", "source", "trap", "sh", "bash", "dash", "ash", "zsh", "ksh",
        "busybox", "env", "xargs", "nohup", "nice", "timeout", "time", "setsid", "builtin", "sudo",
        "doas", "su", "chroot", "flock", "ssh", "stdbuf", "ionice", "chrt", "taskset", "unshare",
        "nsenter", "parallel", "watch",
    ] {
        let script = format!("{name} x");
        assert_eq!(opaque(&script), one(&script, true), "{name}");
    }
    // Inside every nesting the reader goes into.
    assert_eq!(opaque("echo $(eval y)"), one("eval y", true));
    assert_eq!(opaque("( . x )"), one(". x", true));
    assert_eq!(opaque("f() { exec ls; }"), one("exec ls", true));
    assert_eq!(opaque("echo `eval y`"), one("eval y", true));
    assert_eq!(opaque("cat <<EOF\n$(eval y)\nEOF\n"), one("eval y", true));
    assert_eq!(opaque("if true; then eval y; fi"), one("eval y", true));
    assert_eq!(opaque("ls | eval y"), one("ls | eval y ||> eval y", true));
    // Words that merely mention a name, and commands that start nothing.
    for quiet in [
        "echo eval",
        "ls eval",
        "echo \"eval x\"",
        ": eval",
        "a=eval",
        "# eval x",
        "command -v eval",
        "command -V exec",
        "command",
        "echo a; ls",
    ] {
        assert_eq!(opaque(quiet), Vec::new(), "`{quiet}` starts nothing opaque");
    }
    // A name or an operand from an expansion is opaque and not literal.
    assert_eq!(opaque("$cmd x"), one("$cmd x", false));
    assert_eq!(opaque("${cmd} x"), one("${cmd} x", false));
    assert_eq!(opaque("eval \"$x\""), one("eval \"$x\"", false));
    assert_eq!(opaque("eval 'echo $x'"), one("eval 'echo $x'", false));
    assert_eq!(opaque("command $x"), one("command $x", false));
    // Order of the text, two commands, and a script with no count.
    assert_eq!(
        opaque("eval a; ls; exec b"),
        vec![("eval a".to_string(), true), ("exec b".to_string(), true)]
    );
    assert!(opaque_commands("if").is_none());
    assert!(opaque_commands("echo $(eval").is_none());
    assert_eq!(opaque(""), Vec::new());
}

// #1304 again, for the opaque reader: a run of `command` words is read in one loop. The reader
// runs on a thread with a small stack, so one call per word would overflow it.
#[test]
fn test_SPR_014_opaque_long_chain_of_command_words_uses_bounded_stack() {
    let run = |tail: &'static str| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut script = "command ".repeat(100_000);
                script.push_str(tail);
                opaque_commands(&script).map(|found| found.len())
            })
            .expect("thread starts")
            .join()
            .expect("thread ends without a panic")
    };
    // The last word decides.
    assert_eq!(run("eval x"), Some(1));
    assert_eq!(run("-- eval x"), Some(1));
    assert_eq!(run("-p sh -c x"), Some(1));
    assert_eq!(run("$x"), Some(1));
    assert_eq!(run("ls"), Some(0));
    assert_eq!(run("-- ls"), Some(0));
    assert_eq!(run("-- -v"), Some(1)); // `-v` after `--` is an unlisted command name (default deny)
    assert_eq!(run("-v eval"), Some(0));
    assert_eq!(run(""), Some(0));
}

// F-SPR-015 (#1313): a command name that holds a `/` is opaque, whatever it is, and the name read
// is the value of the word (what the parser gives), not its spelling.

#[test]
fn test_SPR_015_opaque_commands_reads_a_name_with_a_slash() {
    for (script, text) in [
        ("/bin/sh -c 'a; b; c'", "/bin/sh -c 'a; b; c'"),
        ("/usr/bin/env sh -c x", "/usr/bin/env sh -c x"),
        ("/usr/bin/xargs ls", "/usr/bin/xargs ls"),
        ("./x", "./x"),
        ("../x a b", "../x a b"),
        ("/tmp/x >/dev/null", "/tmp/x >/dev/null"),
        ("~/x", "~/x"),
        ("dir/x", "dir/x"),
        ("A=1 /bin/sh y", "/bin/sh y"),
        ("command /bin/sh -c x", "command /bin/sh -c x"),
        ("command -p /bin/sh -c x", "command -p /bin/sh -c x"),
        ("command -- ./x", "command -- ./x"),
        ("command command ../x", "command command ../x"),
        ("command -p -- /tmp/x", "command -p -- /tmp/x"),
    ] {
        assert_eq!(opaque(script), one(text, true), "`{script}`");
    }
    // A name with a `/` that is partly an expansion is opaque and not literal.
    assert_eq!(opaque("/bin/$x"), one("/bin/$x", false));
    assert_eq!(opaque("command ./$x"), one("command ./$x", false));
}

#[test]
fn test_SPR_015_opaque_commands_reads_the_value_of_a_quoted_name() {
    // Every spelling below has the value `/bin/sh` (or `./x`), so each is one literal command.
    let missed: Vec<&str> = [
        "\"/bin/sh\" -c x",
        "'/bin/sh' -c x",
        "\\/bin/sh -c x",
        "'/bin'/sh -c x",
        "/bin\"/\"sh -c x",
        "\"/bin\"'/'sh -c x",
        "\"./x\"",
        "'./x'",
        "\\./x",
        "command \"/bin/sh\" -c x",
        "command '/bin/sh' -c x",
        "command \\/bin/sh -c x",
        "command -p '/bin'/sh -c x",
    ]
    .into_iter()
    .filter(|script| {
        let found = opaque(script);
        found.len() != 1 || !found[0].1
    })
    .collect();
    assert!(
        missed.is_empty(),
        "each names a path, so is one literal opaque command; missed: {missed:?}"
    );
}

#[test]
fn test_SPR_015_opaque_commands_reads_no_bare_name_and_no_mention_of_a_path() {
    for quiet in [
        "ls",
        "ls x",
        "command ls",
        "command -p ls x",
        "command -v /bin/sh",
        "command -V ./x",
        "command -pv /bin/sh",
        "echo /bin/sh",
        "ls /bin/sh ./x",
        "x=/bin/sh",
        "x=/bin/sh ls",
        "echo \"/bin/sh\" '/bin'/sh",
        "ls >/bin/sh",
        "# /bin/sh -c x",
    ] {
        assert_eq!(opaque(quiet), Vec::new(), "`{quiet}` starts nothing opaque");
    }
}

// #1304 again, for a name with a `/` after a run of `command` words: still one loop.
#[test]
fn test_SPR_015_opaque_long_chain_of_command_words_before_a_path_uses_bounded_stack() {
    let run = |tail: &'static str| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut script = "command ".repeat(100_000);
                script.push_str(tail);
                opaque_commands(&script).map(|found| found.len())
            })
            .expect("thread starts")
            .join()
            .expect("thread ends without a panic")
    };
    assert_eq!(run("/bin/sh -c x"), Some(1));
    assert_eq!(run("-p -- ./x"), Some(1));
    assert_eq!(run("-v ./x"), Some(0));
    assert_eq!(run("ls"), Some(0));
}

// F-SPR-016 (#1313): a command name with an unquoted glob character is opaque; a quoted or
// escaped one, an argument, and the builtin `[` are not.

#[test]
fn test_SPR_016_opaque_commands_reads_a_name_with_an_unquoted_glob() {
    for (script, text) in [
        ("s? -c 'a;b'", "s? -c 'a;b'"),
        ("[s]h -c x", "[s]h -c x"),
        ("s* -c x", "s* -c x"),
        ("/bin/s* x", "/bin/s* x"),
        ("[!x]h x", "[!x]h x"),
        ("s?'' x", "s?'' x"),
        ("A=1 s? x", "s? x"),
        ("command s? x", "command s? x"),
        ("command -p [s]h x", "command -p [s]h x"),
        ("command -- s* x", "command -- s* x"),
        ("command command s? x", "command command s? x"),
    ] {
        assert_eq!(opaque(script), one(text, true), "`{script}`");
    }
}

#[test]
fn test_SPR_016_opaque_commands_reads_no_quoted_glob_and_no_test_command() {
    // Under default deny (#1319), quoted/escaped unknown names are opaque because they are not
    // in the allowlist.
    for unknown in [
        "'s?' x",
        "s\\? x",
        "\"s*\" x",
        "s'?' x",
        "\\[s]h x",
        "command 's?' x",
        "command -p s\\* x",
    ] {
        assert_eq!(
            opaque(unknown),
            one(unknown, true),
            "`{unknown}` is an unlisted name and must be opaque"
        );
    }
    for quiet in [
        "'ls' x",
        "l\\s x",
        "command 'ls' x",
        "ls *.c",
        "echo s? [a] *",
        "x=s? ls",
        "[ -f x ]",
        "[ -f x ] && ls",
        "command [ -f x ]",
        "command -v s?",
        "command -V [s]h",
    ] {
        assert_eq!(opaque(quiet), Vec::new(), "`{quiet}` starts nothing opaque");
    }
}

// #1304 again, for a glob name after a run of `command` words: still one loop.
#[test]
fn test_SPR_016_opaque_long_chain_of_command_words_before_a_glob_uses_bounded_stack() {
    let run = |tail: &'static str| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut script = "command ".repeat(100_000);
                script.push_str(tail);
                opaque_commands(&script).map(|found| found.len())
            })
            .expect("thread starts")
            .join()
            .expect("thread ends without a panic")
    };
    assert_eq!(run("s? -c x"), Some(1));
    assert_eq!(run("-p -- [s]h"), Some(1));
    assert_eq!(run("-v s?"), Some(0));
    assert_eq!(run("'s?'"), Some(1));
    assert_eq!(run("'ls'"), Some(0));
    assert_eq!(run("["), Some(0));
}
