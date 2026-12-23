//! Every way to write all arguments, in every place where a word can stand (#1357).

use super::purify_source;
use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// Words that hold `$@` or `$*`. `$v` is empty, `$s` is not, and `$u` is not set.
const WORDS: [&str; 75] = [
    r#""$@""#,
    r#"$@"#,
    r#""$*""#,
    r#"$*"#,
    r#""${@}""#,
    r#""${@}b""#,
    r#""a$@b""#,
    r#"$@b"#,
    r#""$@"'b'"#,
    r#""$@ ""#,
    r#""$v b$@""#,
    r#"""$@"#,
    r#""$@""""#,
    r#""$@"$v"#,
    r#"$v"$@""#,
    r#""$v$@""#,
    r#""$@$v""#,
    r#""$@$@""#,
    r#""$*$@""#,
    r#""$#$@""#,
    r#""$(:)$@""#,
    r#""$v$@"b"#,
    r#""${v}$*""#,
    r#""${@:-none}""#,
    r#""${@:-"none"}""#,
    r#""${@:-'none'}""#,
    r#""${@:-}""#,
    r#""${@:-$v}""#,
    r#""${@:-a b}""#,
    r#""a${@:-none}b""#,
    r#""$v${@:-none}""#,
    r#""${@:-none}${@:-none}""#,
    r#""${1:-}${@:-}""#,
    r#""${@:+x}""#,
    r#""${@:+}""#,
    r#""${@:+$@}""#,
    r#"${@:-none}"#,
    r#"${@:+"$@"}"#,
    r#""${*:-none}""#,
    r#""${*:-}""#,
    r#""${*:+x}""#,
    r#""${*+x}""#,
    r#"${*:-none}"#,
    r#"${*:-"none"}"#,
    r#"${*:+x}"#,
    r#"${@+"$@"}"#,
    r#""${@+$@}""#,
    r#"${1+"$@"}"#,
    r#""${1+$*}""#,
    r#""${1-$@}""#,
    r#""${1:-$*}""#,
    r#""${1:-${@:-none}}""#,
    r#""${1+${@:-x}}""#,
    r#""${v:-$@}""#,
    r#"${v:-"$@"}"#,
    r#"${v:-$@}"#,
    r#""${v:-${@:-none}}""#,
    r#"${v:-${@:-none}}"#,
    r#""${v:+$@}""#,
    r#""${v:+${@:-none}}""#,
    r#""$(printf "<%s>" "${@:-none}")""#,
    r#""$(echo "${@:-none}")""#,
    r#""$s$@""#,
    r#""$@$s""#,
    r#""${1+$@}""#,
    r#""${v+$@}""#,
    r#""${v-$@}""#,
    r#""${u-$@}""#,
    r#"${u-"$@"}"#,
    r#""${s+$@}""#,
    r#"${s+"$@"}"#,
    r#""${s:+$@}""#,
    r#"${s:+"$@"}"#,
    r#"${s:+$@}"#,
    r#""${s:-$@}""#,
];

/// Places for a word, which is `W` here
const PLACES: [&str; 51] = [
    "echo W",
    "echo a W",
    "echo W b",
    "echo -n W",
    "echo -e W",
    r#"echo "a\tb" W"#,
    r#"echo -e "a\tb" W c"#,
    r#"printf "[%s]" W"#,
    r#"printf "%s\n" a W"#,
    r#"x=W; printf "[%s]" "$x""#,
    r#"export x=W; printf "[%s]" "$x""#,
    r#"local x=W; printf "[%s]" "$x""#,
    r#"(readonly x=W; printf "[%s]" "$x")"#,
    "[[ W == a* ]] && echo yes",
    r#"[[ W == "a b" ]] && echo yes"#,
    "[[ a == W ]] && echo yes",
    r#"[[ "a b" == W ]] && echo yes"#,
    "[[ -n W ]] && echo yes",
    "[ W = a ] && echo yes",
    "[ -n W ] && echo yes",
    "test W && echo yes",
    "case W in a*) echo a;; none) echo none;; *) echo other;; esac",
    r#"case "a b" in W) echo yes;; *) echo no;; esac"#,
    "case a in W) echo yes;; *) echo no;; esac",
    "cat <<< W",
    "cat <<E\nW\nE",
    r#"for i in W; do printf "<%s>" "$i"; done"#,
    "set -- W; echo $#",
    "set -- W W; echo $#",
    "show W",
    r#"read -r a b <<< W; echo "$a+$b""#,
    r#"x=$(echo W); echo "$x""#,
    r#"x=`echo W`; echo "$x""#,
    "eval echo W",
    "command echo W",
    "echo $(echo W)",
    "echo W | cat",
    "x=(W); echo ${#x[@]}",
    "echo {a,W}",
    "W 2>/dev/null",
    "W x 2>/dev/null",
    "command W 2>/dev/null",
    "(exec W 2>/dev/null)",
    "x=1 W 2>/dev/null || echo no",
    r#"export W 2>/dev/null; echo "$a+$b""#,
    r#"command export W 2>/dev/null; echo "$a+$b""#,
    r#"local W 2>/dev/null; echo "$a+$b""#,
    r#"(readonly W 2>/dev/null; echo "$a+$b")"#,
    r#"a=1; b=2; unset W 2>/dev/null; echo "${a-u}+${b-u}""#,
    r#"export "p$1"W 2>/dev/null; echo "$pa+$b""#,
    "echo x >W 2>/dev/null; cat a none 2>/dev/null; rm -f a none",
];

/// The calls that each script gets
const CALLS: [&str; 13] = [
    "t",
    r#"t """#,
    r#"t "" """#,
    "t a",
    "t a b",
    r#"t "a b" c """#,
    r#"t "a  b" " c""#,
    r#"t "" a"#,
    r"t 'a\tb' c",
    "t 1 2 3",
    "t a=1 b=2",
    r#"t echo "b  c""#,
    r#"t "a=1 b=2" a=3"#,
];

struct Case {
    what: String,
    bash: String,
    sh: String,
    has_warning: bool,
}

/// The script with `word` at `place`, or `None` if `purify` refuses it.
fn case(ifs: &str, place: &str, word: &str) -> Option<Case> {
    let before = place.starts_with("case W").then_some("case W");
    let command = match before {
        Some(start) => format!("case {word}{}", &place[start.len()..]),
        None => replaced(place, word),
    };
    let calls = CALLS.join("\n");
    let bash = format!(
        "#!/bin/bash\nshow() {{ printf '(%s)' \"$#\" \"$@\"; }}\n{ifs}v=\ns=x\nt() {{\n{command}\n}}\n{calls}\n"
    );
    let purified = purify_source(&bash).ok()?;
    Some(Case {
        what: format!("{ifs}{command}"),
        bash,
        sh: purified.code,
        has_warning: !purified.warnings.is_empty(),
    })
}

/// `place` with `word` for each `W` that is a word of its own.
fn replaced(place: &str, word: &str) -> String {
    let own_word = regex::Regex::new(r"\bW\b").unwrap();
    own_word
        .replace_all(place, regex::NoExpand(word))
        .into_owned()
}

/// What each script prints, and whether it succeeds. All run in one process.
fn run(shell: &str, scripts: impl Iterator<Item = String>, dir: &Path) -> Vec<String> {
    let mut all = String::new();
    for script in scripts {
        writeln!(
            all,
            "(\n{script}\n) && echo ' ok' || echo ' failed'\necho '=='"
        )
        .unwrap();
    }
    let file = dir.join(shell);
    std::fs::write(&file, all).unwrap();
    let output = Command::new(shell)
        .arg(&file)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.split("==\n").map(str::to_string).collect()
}

#[derive(Default)]
struct Found {
    same: usize,
    warned: usize,
    wrong: Vec<String>,
}

/// `word` in every place, with and without an `IFS` that the script sets
fn compare(word: &str, dir: &Path) -> Found {
    let places = ["", "IFS=:\n"]
        .into_iter()
        .flat_map(|ifs| PLACES.map(|place| (ifs, place)));
    let cases: Vec<Case> = places
        .filter_map(|(ifs, place)| case(ifs, place, word))
        .collect();
    let bash = run("bash", cases.iter().map(|c| c.bash.clone()), dir);
    let sh = run("sh", cases.iter().map(|c| c.sh.clone()), dir);
    assert_eq!((bash.len(), sh.len()), (cases.len() + 1, cases.len() + 1));
    let mut found = Found::default();
    for ((case, bash), sh) in cases.iter().zip(&bash).zip(&sh) {
        if bash == sh {
            found.same += 1;
        } else if case.has_warning {
            found.warned += 1;
        } else {
            let what = &case.what;
            let line = format!("{what}\n  bash: {bash:?}\n  sh: {sh:?}");
            found.wrong.push(line);
        }
    }
    found
}

/// F-PURIFY-023
#[test]
fn falsify_PURIFY_023_all_arguments_are_the_same_in_every_place_or_refused() {
    let dir = tempfile::tempdir().unwrap();
    // Nearly all the time goes to starting shells, so several run at once
    let found: Vec<Found> = std::thread::scope(|scope| {
        let threads: Vec<_> = WORDS
            .chunks(WORDS.len().div_ceil(8))
            .enumerate()
            .map(|(n, words)| {
                let own = dir.path().join(n.to_string());
                std::fs::create_dir(&own).unwrap();
                scope.spawn(move || words.iter().map(|word| compare(word, &own)).collect())
            })
            .collect();
        let found = threads.into_iter().map(|t| t.join().unwrap());
        found.flat_map(|found: Vec<Found>| found).collect()
    });
    let same: usize = found.iter().map(|f| f.same).sum();
    let warned: usize = found.iter().map(|f| f.warned).sum();
    let wrong: Vec<String> = found.into_iter().flat_map(|f| f.wrong).collect();
    let tried = 2 * WORDS.len() * PLACES.len();
    eprintln!("{tried} scripts: {same} the same, {warned} differ with a warning");
    assert!(same * 3 > tried, "only {same} of {tried} are the same");
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
