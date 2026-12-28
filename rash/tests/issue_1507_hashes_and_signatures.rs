//! #1507: SHA-256 is SHA-256, and a signature is checked.
//!
//! Contract: `.pmat-work/1507/contract.json`.
#![allow(clippy::unwrap_used, deprecated)]

use bashrs::installer::{
    compute_sha256, create_test_signature, verify_sha256, verify_signature, LockedArtifact,
    Lockfile,
};
use ed25519_dalek::{Signer, SigningKey};
use proptest::prelude::*;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn test_1507_sha256_gives_the_values_of_the_standard() {
    for (content, hash) in [
        (
            "",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
    ] {
        assert_eq!(hex(&compute_sha256(content.as_bytes())), hash);
    }
    assert!(verify_sha256(b"a", &compute_sha256(b"a")));
    assert!(!verify_sha256(b"b", &compute_sha256(b"a")));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]

    #[test]
    fn prop_1507_only_the_key_makes_the_signature(secret in any::<[u8; 32]>(), content in any::<Vec<u8>>(), bit in 0_usize..512) {
        let key = SigningKey::from_bytes(&secret);
        let public = key.verifying_key().to_bytes();
        let hash = compute_sha256(&content);
        let signature = key.sign(&hash).to_bytes();
        prop_assert!(verify_signature(&hash, &signature, &public));

        let mut changed = signature;
        changed[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(!verify_signature(&hash, &changed, &public));
        let mut other = secret;
        other[bit / 16] ^= 1;
        let other = SigningKey::from_bytes(&other).verifying_key().to_bytes();
        prop_assert!(!verify_signature(&hash, &signature, &other));
        prop_assert!(!verify_signature(&compute_sha256(&hash), &signature, &public));
        // Anyone could make this one, and it passed up to 8.3.1.
        prop_assert!(!verify_signature(&hash, &create_test_signature(&hash, &public), &public));
    }
}

fn lockfile(artifact: [&str; 4]) -> Lockfile {
    let [id, version, url, sha256] = artifact;
    let mut lockfile = Lockfile::new();
    lockfile.environment.source_date_epoch = 1;
    lockfile.add_artifact(LockedArtifact::new(id, version, url, sha256, 1));
    lockfile.finalize();
    lockfile
}

#[test]
fn test_1507_the_hash_of_a_lockfile() {
    let first = lockfile(["a", "b", "c", "d"]);
    let hash = first.content_hash.strip_prefix("sha256:").unwrap();
    assert!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{hash}"
    );
    assert!(first.verify().is_ok());
    for other in [
        ["x", "b", "c", "d"],
        ["a", "x", "c", "d"],
        ["a", "b", "x", "d"],
        ["a", "b", "c", "x"],
        ["ab", "", "c", "d"],
    ] {
        assert_ne!(
            lockfile(other).content_hash,
            first.content_hash,
            "{other:?}"
        );
    }
    let mut changed = first.clone();
    changed.environment.source_date_epoch = 2;
    let error = changed.verify().unwrap_err().to_string();
    assert!(error.contains("integrity check failed"), "{error}");
}

#[test]
fn test_1507_a_lockfile_of_an_older_bashrs() {
    let folder = tempfile::TempDir::new().unwrap();
    let step = "[[step]]\nid = \"a\"\nname = \"a\"\naction = \"script\"\n[step.script]\ncontent = \"echo a\"\n";
    let toml = format!("[installer]\nname = \"n\"\nversion = \"1\"\n{step}");
    std::fs::write(folder.path().join("installer.toml"), toml).unwrap();
    let old = "[lockfile]\nversion = \"1.0.0\"\ngenerated_at = 1\ngenerator = \"bashrs-installer/8.3.1\"\n\
               content_hash = \"sha256:bca11108539fb2bd\"\n\n[environment]\nsource_date_epoch = 1\n";
    let file = folder.path().join("installer.lock");
    std::fs::write(&file, old).unwrap();
    let lock = |option: &str| {
        let mut bashrs = assert_cmd::cargo_bin_cmd!("bashrs");
        bashrs.args(["installer", "lock"]).arg(folder.path());
        bashrs
            .args(Some(option).filter(|o| !o.is_empty()))
            .output()
            .unwrap()
    };
    let output = lock("--verify");
    let text = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("older bashrs") && text.contains("installer lock"),
        "{text}"
    );
    std::fs::remove_file(&file).unwrap();
    assert!(lock("").status.success());
    assert!(lock("--verify").status.success());
}
