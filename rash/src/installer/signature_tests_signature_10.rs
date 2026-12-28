use super::*;
use tempfile::TempDir;

// =========================================================================
// EXTREME TDD Tests for Signature Verification (#108)
// =========================================================================

#[test]
fn test_SIGNATURE_108_keyring_create() {
    let keyring = Keyring::new();
    assert!(keyring.is_empty());
    assert!(!keyring.is_tofu_enabled());
}

#[test]
fn test_SIGNATURE_108_keyring_add_key() {
    let mut keyring = Keyring::new();
    let key = TrustedKey::new("test-key", [1u8; 32]);

    keyring.add_key(key).unwrap();
    assert_eq!(keyring.len(), 1);
    assert!(keyring.get_key("test-key").is_some());
}

#[test]
fn test_SIGNATURE_108_keyring_duplicate_key_fails() {
    let mut keyring = Keyring::new();
    let key1 = TrustedKey::new("test-key", [1u8; 32]);
    let key2 = TrustedKey::new("test-key", [2u8; 32]);

    keyring.add_key(key1).unwrap();
    let result = keyring.add_key(key2);
    assert!(result.is_err());
}

#[test]
fn test_SIGNATURE_108_keyring_remove_key() {
    let mut keyring = Keyring::new();
    let key = TrustedKey::new("test-key", [1u8; 32]);

    keyring.add_key(key).unwrap();
    assert!(keyring.remove_key("test-key").unwrap());
    assert!(keyring.is_empty());
}

#[test]
fn test_SIGNATURE_108_tofu_first_use() {
    let mut keyring = Keyring::new();
    keyring.enable_tofu();

    let result = keyring.trust_on_first_use("new-key", [1u8; 32]).unwrap();
    assert_eq!(result, TrustDecision::NewlyTrusted);

    // Second time should be AlreadyTrusted
    let result = keyring.trust_on_first_use("new-key", [1u8; 32]).unwrap();
    assert_eq!(result, TrustDecision::AlreadyTrusted);
}

#[test]
fn test_SIGNATURE_108_tofu_key_changed_error() {
    let mut keyring = Keyring::new();
    keyring.enable_tofu();

    keyring.trust_on_first_use("test-key", [1u8; 32]).unwrap();

    // Different key should fail
    let result = keyring.trust_on_first_use("test-key", [2u8; 32]);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("changed"));
}

#[test]
fn test_SIGNATURE_108_tofu_disabled_error() {
    let mut keyring = Keyring::new();
    // TOFU not enabled

    let result = keyring.trust_on_first_use("test-key", [1u8; 32]);
    assert!(result.is_err());
}

#[test]
fn test_SIGNATURE_108_keyring_persistence() {
    let temp_dir = TempDir::new().unwrap();
    let keyring_path = temp_dir.path().join("keyring.json");

    // Create and save
    {
        let mut keyring = Keyring::with_storage(&keyring_path).unwrap();
        keyring.enable_tofu();
        keyring
            .add_key(TrustedKey::new("key-1", [1u8; 32]))
            .unwrap();
        keyring
            .add_key(TrustedKey::new("key-2", [2u8; 32]))
            .unwrap();
    }

    // Load and verify
    {
        let keyring = Keyring::with_storage(&keyring_path).unwrap();
        assert_eq!(keyring.len(), 2);
        assert!(keyring.is_tofu_enabled());
        assert!(keyring.get_key("key-1").is_some());
        assert!(keyring.get_key("key-2").is_some());
    }
}

#[test]
fn test_SIGNATURE_108_sha256_verify() {
    let content = b"Hello, World!";
    let hash = compute_sha256(content);

    assert!(verify_sha256(content, &hash));
    assert!(!verify_sha256(b"Different content", &hash));
}

/// RFC 8032, 7.1, test 2, and the same key with the content hash of the API
#[test]
fn test_SIGNATURE_108_signature_verify() {
    use ed25519_dalek::{Signer, SigningKey};
    let secret = hex_decode("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb");
    let key = SigningKey::from_bytes(&secret.unwrap());
    let public_key = key.verifying_key().to_bytes();
    let expected = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
    assert_eq!(hex_encode(&public_key), expected);
    assert!(hex_encode(&key.sign(&[0x72]).to_bytes()).starts_with("92a009a9f0d4cab8720e820b5f64"));

    let content_hash = compute_sha256(b"Test content");
    let signature = key.sign(&content_hash).to_bytes();
    assert!(verify_signature(&content_hash, &signature, &public_key));

    // Wrong key should fail
    assert!(!verify_signature(&content_hash, &signature, &[0x43u8; 32]));
}

#[test]
fn test_SIGNATURE_108_zero_signature_invalid() {
    let content_hash = [0u8; 32];
    let signature = [0u8; 64];
    let public_key = [1u8; 32];

    assert!(!verify_signature(&content_hash, &signature, &public_key));
}

#[test]
fn test_SIGNATURE_108_key_fingerprint() {
    let key = TrustedKey::new(
        "test",
        [
            0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ],
    );

    assert_eq!(key.fingerprint(), "0102030405060708");
}

#[test]
fn test_SIGNATURE_108_verification_result() {
    let valid = VerificationResult::Valid {
        signer: "test".to_string(),
        content_hash: "abc".to_string(),
    };
    assert!(valid.is_valid());

    let invalid = VerificationResult::Invalid {
        reason: "bad".to_string(),
    };
    assert!(!invalid.is_valid());

    let unsigned = VerificationResult::Unsigned;
    assert!(!unsigned.is_valid());
}
