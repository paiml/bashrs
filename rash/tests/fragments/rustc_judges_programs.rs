/// One program of a fixture file: `## same: name`, or `## refused: name | text of the error`, and
/// then the Rust source.
struct Program {
    name: String,
    refused_with: Option<String>,
    source: String,
}

fn programs(fixture: &str) -> Vec<Program> {
    let parts = fixture.split("## ").filter(|part| !part.trim().is_empty());
    let read = parts.map(|part| {
        let (header, source) = part.split_once('\n').expect("a header and a source");
        let (kind, rest) = header.split_once(": ").expect("`same: ` or `refused: `");
        let (name, refused_with) = match kind {
            "same" => (rest, None),
            "refused" => {
                let (name, error) = rest.split_once(" | ").expect("the text of the error");
                (name, Some(error.to_string()))
            }
            kind => panic!("unknown kind `{kind}`"),
        };
        Program {
            name: name.to_string(),
            refused_with,
            source: source.to_string(),
        }
    });
    read.collect()
}

/// Stdout, stderr and exit code.
fn run(command: &mut std::process::Command) -> (String, String, Option<i32>) {
    let output = command.output().expect("the program starts");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code(),
    )
}

/// `None` if `bashrs build` keeps its promise: the script does what the program does, or the build
/// is refused and says why.
fn fault(program: &Program) -> Option<String> {
    let built = bashrs::transpile(&program.source, &bashrs::Config::default());
    let script = match (&program.refused_with, built) {
        (Some(text), Err(error)) if error.to_string().contains(text.as_str()) => return None,
        (Some(text), other) => return Some(format!("expected the error {text:?}, got {other:?}")),
        (None, Err(error)) => return Some(format!("refused: {error}")),
        (None, Ok(script)) => script,
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let path = |name: &str| dir.path().join(name);
    std::fs::write(path("a.rs"), &program.source).expect("write the source");
    std::fs::write(path("a.sh"), &script).expect("write the script");
    let mut rustc = std::process::Command::new("rustc");
    rustc.args(["--edition", "2021", "-Awarnings", "-o"]);
    let (_, errors, code) = run(rustc.arg(path("a")).arg(path("a.rs")));
    if code != Some(0) {
        return Some(format!("not a Rust program: {errors}"));
    }
    let rust = run(&mut std::process::Command::new(path("a")));
    let dash = run(std::process::Command::new("dash").arg(path("a.sh")));
    (rust != dash).then(|| format!("rust: {rust:?}\ndash: {dash:?}\n{script}"))
}

/// Judges each program of the fixture, and expects `count` of them.
fn assert_faithful(fixture: &str, count: usize) {
    let programs = programs(fixture);
    assert_eq!(programs.len(), count, "programs in the fixture");
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let faults: Vec<String> = std::thread::scope(|scope| {
        let parts: Vec<_> = programs
            .chunks(programs.len().div_ceil(threads))
            .map(|part| {
                scope.spawn(move || {
                    let faults = part.iter().filter_map(|program| {
                        fault(program).map(|fault| format!("== {}\n{fault}", program.name))
                    });
                    faults.collect::<Vec<_>>()
                })
            })
            .collect();
        let part = |handle: std::thread::ScopedJoinHandle<'_, _>| handle.join().unwrap();
        parts.into_iter().flat_map(part).collect()
    });
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
