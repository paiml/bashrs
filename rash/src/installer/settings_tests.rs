#![allow(clippy::unwrap_used)]

use super::*;
use proptest::prelude::*;

fn retry(delay: &str, backoff: Option<&str>) -> RetryConfig {
    RetryConfig {
        count: 3,
        delay: Some(delay.to_string()),
        backoff: backoff.map(str::to_string),
    }
}

#[test]
fn test_1419_durations() {
    for (text, millis) in [
        ("500ms", 500),
        ("30s", 30_000),
        ("7", 7_000),
        ("5m", 300_000),
        ("1h", 3_600_000),
        ("0s", 0),
    ] {
        assert_eq!(
            duration(text).unwrap(),
            Duration::from_millis(millis),
            "{text}"
        );
    }
    for text in [
        "",
        "s",
        "soon",
        "-5s",
        "1.5s",
        "5 m",
        "5d",
        "99999999999999999999s",
        "18446744073709551615h",
    ] {
        assert!(duration(text).is_err(), "{text}");
    }
}

#[test]
fn test_1419_delays_grow_as_the_backoff_says() {
    let seconds = |backoff| {
        let retry = retry("2s", backoff);
        [2, 3, 4, 5].map(|next| delay_before(&retry, next).unwrap().as_secs())
    };
    assert_eq!(seconds(None), [2, 2, 2, 2]);
    assert_eq!(seconds(Some("linear")), [2, 4, 6, 8]);
    assert_eq!(seconds(Some("exponential")), [2, 4, 8, 16]);
    assert!(delay_before(&retry("2s", Some("random")), 2).is_err());
    assert!(delay_before(&retry("2h", Some("exponential")), u32::MAX).is_ok());
}

#[test]
fn test_1419_a_pattern_matches_the_whole_value() {
    assert!(matches("ubuntu|debian", "debian").unwrap());
    assert!(!matches("ubuntu|debian", "debian-like").unwrap());
    assert!(!matches("ubuntu|debian", "my-ubuntu").unwrap());
    assert!(matches("(", "").is_err());
}

fn complex(default: Option<&str>, from_env: Option<&str>, required: bool) -> EnvVarSpec {
    EnvVarSpec::Complex {
        default: default.map(str::to_string),
        from_env: from_env.map(str::to_string),
        required,
        validate: Some("[a-z]+".to_string()),
    }
}

#[test]
fn test_1419_where_a_variable_gets_its_value() {
    let outer = |name: &str| match name {
        "A" => Some("outer".to_string()),
        "EMPTY" => Some(String::new()),
        "ODD" => Some("1 2".to_string()),
        _ => None,
    };
    let value = |spec: EnvVarSpec| {
        let specs = HashMap::from([("X".to_string(), spec)]);
        variables(&specs, &outer).map(|values| values.get("X").cloned())
    };
    let is = |text: &str| Some(text.to_string());
    assert_eq!(value(EnvVarSpec::Simple("1 2".into())).unwrap(), is("1 2"));
    assert_eq!(
        value(complex(Some("own"), Some("A"), true)).unwrap(),
        is("outer")
    );
    assert_eq!(
        value(complex(Some("own"), Some("B"), true)).unwrap(),
        is("own")
    );
    assert_eq!(
        value(complex(Some("own"), Some("EMPTY"), true)).unwrap(),
        is("own")
    );
    assert_eq!(value(complex(None, Some("B"), false)).unwrap(), None);
    let missing = value(complex(None, Some("B"), true))
        .unwrap_err()
        .to_string();
    assert!(missing.contains("`X` is required: set `B`"), "{missing}");
    let odd = value(complex(None, Some("ODD"), false))
        .unwrap_err()
        .to_string();
    assert!(odd.contains("`X` is `1 2`, which does not match"), "{odd}");
}

fn host(is_root: bool) -> Host {
    Host {
        os: "ubuntu".to_string(),
        version: "22.04".to_string(),
        arch: "x86_64".to_string(),
        is_root,
    }
}

fn spec(requirements: &str, step: &str) -> InstallerSpec {
    let head = "[installer]\nname = \"n\"\nversion = \"1\"\n[installer.requirements]\n";
    let step = format!("[[step]]\nid = \"a\"\nname = \"a\"\naction = \"script\"\n{step}\n");
    InstallerSpec::parse(&format!("{head}{requirements}\n{step}")).unwrap()
}

#[test]
fn test_1419_the_system_has_to_fit() {
    for (os, fits) in [
        ("ubuntu", true),
        ("debian", false),
        ("ubuntu >= 20.04", true),
        ("ubuntu >= 22.04", true),
        ("ubuntu >= 22.10", false),
        ("ubuntu > 22.04", false),
        ("ubuntu > 20.04", true),
        ("ubuntu < 23", true),
        ("ubuntu < 22.04", false),
        ("ubuntu <= 22.4.0", true),
        ("ubuntu = 22.04", true),
        ("ubuntu==20.04", false),
        ("debian >= 11", false),
        (std::env::consts::OS, true),
    ] {
        let spec = spec(&format!("os = [\"{os}\"]"), "");
        assert_eq!(host(false).check(&spec).is_ok(), fits, "{os}");
    }
    let one_of = spec("os = [\"debian\", \"ubuntu\"]", "");
    assert!(host(false).check(&one_of).is_ok());
    assert!(host(false)
        .check(&spec("arch = [\"arm64\", \"amd64\"]", ""))
        .is_ok());
    assert!(host(false)
        .check(&spec("arch = [\"aarch64\"]", ""))
        .is_err());
    assert!(check_systems(&["ubuntu => 20".to_string()]).is_err());
    assert!(check_systems(&["ubuntu >= 20".to_string(), "linux".to_string()]).is_ok());
}

#[test]
fn test_1419_this_system() {
    let host = Host::current();
    let folder = tempfile::tempdir().unwrap();
    let owner = std::process::Command::new("stat")
        .args(["-c", "%u"])
        .arg(folder.path())
        .output();
    if let Some(owner) = owner.ok().filter(|owner| owner.status.success()) {
        assert_eq!(host.is_root, owner.stdout == b"0\n");
    }
    if let Ok(release) = std::fs::read_to_string("/etc/os-release") {
        let is_id = |line: &str| line.replace('"', "") == format!("ID={}", host.os);
        assert!(release.lines().any(is_id), "{}", host.os);
    }
}

#[test]
fn test_1419_the_limit_of_the_executor() {
    for (timeout_secs, passes) in [(0, true), (1, false), (60, true)] {
        let config = crate::installer::ExecutorConfig {
            timeout_secs,
            ..Default::default()
        };
        let executor = crate::installer::StepExecutor::with_config(config);
        let step = &spec("", "[step.script]\ncontent = \"sleep 1.5\"").step[0];
        let result = executor.execute_step(step);
        let passed = result.is_ok_and(|result| result.success);
        assert_eq!(passed, passes, "{timeout_secs}");
    }
}

#[test]
fn test_1419_who_needs_root() {
    let root = "privileges = \"root\"";
    let user = "privileges = \"user\"";
    for (installer, step, needs_root) in [
        ("", "", false),
        (user, user, false),
        (root, "", true),
        ("", root, true),
    ] {
        let spec = spec(installer, step);
        assert_eq!(
            host(false).check(&spec).is_err(),
            needs_root,
            "{installer} {step}"
        );
        assert!(host(true).check(&spec).is_ok());
    }
    assert!(check_privileges("admin").is_err());
}

#[test]
fn test_1419_the_hash_in_a_list() {
    let (a, b) = ("a".repeat(64), "B".repeat(64));
    let list = format!("{a}  x.tar\n{b} *y.tar\n{a}  ./z.tar\n");
    assert_eq!(hash_of(&list, "y.tar"), Some(b.as_str()));
    assert_eq!(hash_of(&list, "z.tar"), Some(a.as_str()));
    assert_eq!(hash_of(&list, "tar"), None);
    assert_eq!(hash_of(&format!("{a}\n"), "x"), Some(a.as_str()));
    assert_eq!(hash_of(&format!("{a}  other"), "x"), None);
    assert_eq!(hash_of("<html> </html>", "x"), None);
    assert!(!is_sha256(&"g".repeat(64)) && !is_sha256("abc"));
}

#[test]
fn test_1419_small_values() {
    assert_eq!(
        artifact_variable("docker-gpg.key"),
        "ARTIFACT_docker_gpg_key"
    );
    assert_eq!(file_and_mode("/a:b:0644").unwrap(), ("/a:b", 0o644));
    assert!(file_and_mode("/a").is_err() && file_and_mode("/a:rw").is_err());
}

#[test]
fn test_1419_values_of_a_step_that_bashrs_cannot_read() {
    for (step, wanted) in [
        ("timing = { timeout = \"soon\" }", "`soon` is no duration"),
        (
            "timing = { retry = { count = 1, delay = \"x\" } }",
            "`x` is no duration",
        ),
        (
            "timing = { retry = { count = 1, backoff = \"x\" } }",
            "write `linear`",
        ),
        (
            "postconditions = { file_mode = \"/a\" }",
            "such as `/etc/a.conf:644`",
        ),
        (
            "preconditions = { env_matches = { A = \"(\" } }",
            "`(` is not a regular",
        ),
        (
            "postconditions = { env_matches = { A = \"(\" } }",
            "`(` is not a regular",
        ),
        (
            "environment = { A = { validate = \"(\" } }",
            "`(` is not a regular",
        ),
        ("privileges = \"admin\"", "write `root` or `user`"),
        (
            "on_failure = { action = \"retry\" }",
            "needs `timing.retry`",
        ),
        ("on_failure = { action = \"shrug\" }", "write `stop`"),
        (
            "on_failure = { action = \"stop\", notify = [\"a\"] }",
            "sends no messages",
        ),
    ] {
        let error = check_step(&spec("", step).step[0]).unwrap_err().to_string();
        assert!(error.contains(wanted), "{step}: {error}");
    }
    for step in [
        "",
        "on_failure = { action = \"continue\" }",
        "on_failure = { action = \"abort\" }",
        "on_failure = { action = \"retry\" }\ntiming = { retry = { count = 1 } }",
    ] {
        assert!(check_step(&spec("", step).step[0]).is_ok(), "{step}");
    }
}

proptest! {
    /// `order` puts versions in the order of their numbers.
    #[test]
    fn prop_1419_versions_have_an_order(a in prop::collection::vec(0_u64..30, 1..4), b in prop::collection::vec(0_u64..30, 1..4)) {
        let text = |v: &[u64]| v.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
        let padded = |v: &[u64]| { let mut v = v.to_vec(); v.resize(4, 0); v };
        prop_assert_eq!(order(&text(&a), &text(&b)), padded(&a).cmp(&padded(&b)));
    }

    #[test]
    fn prop_1419_no_text_makes_a_duration_panic(text in "\\PC{0,12}") {
        let _ = duration(&text);
        let _ = file_and_mode(&text);
        let _ = hash_of(&text, &text);
    }
}
