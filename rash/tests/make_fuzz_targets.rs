#![allow(clippy::unwrap_used)] // Tests can use unwrap() for simplicity
#![allow(clippy::expect_used)]
//! The Makefile fuzz recipes must run only the bins that fuzz/Cargo.toml defines.

const MAKEFILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../Makefile");
const FUZZ_MANIFEST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../fuzz/Cargo.toml");

/// Names of the `[[bin]]` tables in fuzz/Cargo.toml.
fn fuzz_bins() -> Vec<String> {
    let manifest = std::fs::read_to_string(FUZZ_MANIFEST).unwrap();
    let mut bins = Vec::new();
    let mut in_bin = false;
    for line in manifest.lines() {
        let t = line.trim();
        if t == "[[bin]]" {
            in_bin = true;
        } else if t.starts_with('[') {
            in_bin = false;
        } else if in_bin && t.starts_with("name = \"") {
            let name = t.trim_start_matches("name = \"").trim_end_matches('"');
            bins.push(name.to_string());
        }
    }
    bins
}

fn makefile() -> String {
    std::fs::read_to_string(MAKEFILE).unwrap()
}

/// The word after `marker` on a Makefile line, if the line holds it.
fn word_after<'a>(line: &'a str, marker: &str) -> Option<&'a str> {
    let at = line.find(marker)? + marker.len();
    let word = line[at..].split_whitespace().next()?;
    Some(
        word.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
            .next()
            .unwrap_or(""),
    )
}

#[test]
fn every_fuzz_run_names_a_bin_and_each_bin_runs() {
    let bins = fuzz_bins();
    assert_eq!(
        bins.len(),
        2,
        "fuzz/Cargo.toml should define two bins: {bins:?}"
    );
    let mut seen = vec![false; bins.len()];
    for line in makefile().lines() {
        for marker in ["fuzz run ", "fuzz coverage "] {
            if let Some(bin) = word_after(line, marker) {
                let idx = bins.iter().position(|b| b == bin).unwrap_or_else(|| {
                    panic!("Makefile runs '{bin}', not a bin in fuzz/Cargo.toml: {line}")
                });
                seen[idx] = true;
            }
        }
    }
    for (bin, ran) in bins.iter().zip(seen) {
        assert!(ran, "bin '{bin}' is never run by the Makefile");
    }
}

#[test]
fn fuzz_target_has_no_swallowed_failure_or_missing_seeds() {
    let text = makefile();
    let mut in_fuzz = false;
    for line in text.lines() {
        if line.starts_with("fuzz:") {
            in_fuzz = true;
        } else if line.starts_with("fuzz-trophies:") {
            break;
        }
        if in_fuzz {
            assert!(
                !line.contains("|| true"),
                "fuzz recipe swallows failure: {line}"
            );
            assert!(
                !line.contains("seeds/"),
                "fuzz recipe names missing seeds: {line}"
            );
        }
    }
    assert!(in_fuzz, "Makefile has no fuzz: target");
}

#[test]
fn makefile_has_no_removed_fuzz_target_names() {
    let text = makefile();
    for removed in ["fuzz-emitter", "fuzz-verifier", "fuzz-differential"] {
        assert!(
            !text.contains(removed),
            "Makefile still names removed target {removed}"
        );
    }
}
