//! Ed25519 Signature Verification for Installer Artifacts (#108)
//!
//! Provides cryptographic verification of downloaded artifacts using:
//! - SHA256 content hashing
//! - Ed25519 signature verification
//! - Keyring management (explicit and TOFU modes)
//!
//! # Security Model
//!
//! - Fail closed: reject unsigned artifacts by default
//! - Support both explicit keyring and TOFU (Trust On First Use)
//! - Detect key changes (potential MITM attacks)

use crate::models::{Error, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// SHA256 hash (32 bytes)
pub type Sha256Hash = [u8; 32];

/// Ed25519 public key (32 bytes)
pub type PublicKey = [u8; 32];

/// Ed25519 signature (64 bytes)
pub type Signature = [u8; 64];

/// Result of signature verification
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationResult {
    /// Signature is valid
    Valid {
        /// Key ID that signed the artifact
        signer: String,
        /// SHA256 hash of content
        content_hash: String,
    },
    /// Signature is invalid
    Invalid {
        /// Reason for failure
        reason: String,
    },
    /// No signature provided (unsigned artifact)
    Unsigned,
}

impl VerificationResult {
    /// Check if verification succeeded
    pub fn is_valid(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }
}

/// Trust decision for TOFU mode
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustDecision {
    /// Key was already trusted
    AlreadyTrusted,
    /// Key is newly trusted (first use)
    NewlyTrusted,
    /// Key was rejected by user
    Rejected,
}

/// A trusted signing key
#[derive(Debug, Clone)]
pub struct TrustedKey {
    /// Key identifier
    pub id: String,
    /// Ed25519 public key bytes
    pub public_key: PublicKey,
    /// Human-readable description
    pub description: Option<String>,
    /// When the key was added to the keyring
    pub added_at: u64,
    /// Whether this is a TOFU-trusted key
    pub is_tofu: bool,
}

impl TrustedKey {
    /// Create a new trusted key
    pub fn new(id: &str, public_key: PublicKey) -> Self {
        Self {
            id: id.to_string(),
            public_key,
            description: None,
            added_at: current_timestamp(),
            is_tofu: false,
        }
    }

    /// Create a TOFU-trusted key
    pub fn new_tofu(id: &str, public_key: PublicKey) -> Self {
        let mut key = Self::new(id, public_key);
        key.is_tofu = true;
        key
    }

    /// Get key fingerprint (first 8 bytes as hex)
    pub fn fingerprint(&self) -> String {
        hex_encode(&self.public_key[..8])
    }
}

/// Keyring for managing trusted signing keys
#[derive(Debug, Clone)]
pub struct Keyring {
    /// Trusted keys by ID
    keys: HashMap<String, TrustedKey>,
    /// Path to keyring storage
    storage_path: Option<PathBuf>,
    /// Whether TOFU mode is enabled
    tofu_enabled: bool,
}

impl Default for Keyring {
    fn default() -> Self {
        Self::new()
    }
}

impl Keyring {
    /// Create a new empty keyring
    pub fn new() -> Self {
        Self {
            keys: HashMap::new(),
            storage_path: None,
            tofu_enabled: false,
        }
    }

    /// Create a keyring with storage path
    pub fn with_storage(path: &Path) -> Result<Self> {
        let mut keyring = Self::new();
        keyring.storage_path = Some(path.to_path_buf());

        // Load existing keys if file exists
        if path.exists() {
            keyring.load()?;
        }

        Ok(keyring)
    }

    /// Enable TOFU mode
    pub fn enable_tofu(&mut self) {
        self.tofu_enabled = true;
    }

    /// Check if TOFU mode is enabled
    pub fn is_tofu_enabled(&self) -> bool {
        self.tofu_enabled
    }

    /// Add a trusted key
    pub fn add_key(&mut self, key: TrustedKey) -> Result<()> {
        if self.keys.contains_key(&key.id) {
            return Err(Error::Validation(format!(
                "Key '{}' already exists in keyring",
                key.id
            )));
        }
        self.keys.insert(key.id.clone(), key);
        self.save()
    }

    /// Get a key by ID
    pub fn get_key(&self, id: &str) -> Option<&TrustedKey> {
        self.keys.get(id)
    }

    /// Remove a key
    pub fn remove_key(&mut self, id: &str) -> Result<bool> {
        let removed = self.keys.remove(id).is_some();
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    /// List all keys
    pub fn list_keys(&self) -> Vec<&TrustedKey> {
        self.keys.values().collect()
    }

    /// Number of keys in keyring
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Check if keyring is empty
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Trust On First Use: add key if not seen before, error if changed
    pub fn trust_on_first_use(&mut self, id: &str, public_key: PublicKey) -> Result<TrustDecision> {
        if !self.tofu_enabled {
            return Err(Error::Validation(
                "TOFU mode is not enabled - use explicit keyring".to_string(),
            ));
        }

        if let Some(existing) = self.keys.get(id) {
            // Key exists - verify it matches
            if existing.public_key != public_key {
                return Err(Error::Validation(format!(
                    "Key '{}' has changed! Previous fingerprint: {}, New fingerprint: {}. \
                     This could indicate a MITM attack.",
                    id,
                    existing.fingerprint(),
                    hex_encode(&public_key[..8])
                )));
            }
            return Ok(TrustDecision::AlreadyTrusted);
        }

        // New key - trust it
        let key = TrustedKey::new_tofu(id, public_key);
        self.keys.insert(id.to_string(), key);
        self.save()?;

        Ok(TrustDecision::NewlyTrusted)
    }

    /// Save the keyring to its storage path, if it has one.
    ///
    /// Public since #341: `keyring init` has to persist an EMPTY keyring — the file (and the TOFU flag
    /// it just announced) is what every later command looks for.
    pub fn save(&self) -> Result<()> {
        if let Some(ref path) = self.storage_path {
            let data = KeyringData {
                keys: self.keys.values().cloned().collect(),
                tofu_enabled: self.tofu_enabled,
            };

            let json = serde_json::to_string_pretty(&data)
                .map_err(|e| Error::Validation(format!("Failed to serialize keyring: {}", e)))?;

            std::fs::write(path, json).map_err(|e| {
                Error::Io(std::io::Error::new(
                    e.kind(),
                    format!("Failed to write keyring: {}", e),
                ))
            })?;
        }
        Ok(())
    }

    /// Load keyring from storage
    fn load(&mut self) -> Result<()> {
        if let Some(ref path) = self.storage_path {
            let json = std::fs::read_to_string(path).map_err(|e| {
                Error::Io(std::io::Error::new(
                    e.kind(),
                    format!("Failed to read keyring: {}", e),
                ))
            })?;

            let data: KeyringData = serde_json::from_str(&json)
                .map_err(|e| Error::Validation(format!("Failed to parse keyring: {}", e)))?;

            self.keys = data.keys.into_iter().map(|k| (k.id.clone(), k)).collect();
            self.tofu_enabled = data.tofu_enabled;
        }
        Ok(())
    }
}

/// Serializable keyring data
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct KeyringData {
    keys: Vec<TrustedKey>,
    tofu_enabled: bool,
}

// Implement serde for TrustedKey
impl serde::Serialize for TrustedKey {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("TrustedKey", 5)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("public_key", &hex_encode(&self.public_key))?;
        state.serialize_field("description", &self.description)?;
        state.serialize_field("added_at", &self.added_at)?;
        state.serialize_field("is_tofu", &self.is_tofu)?;
        state.end()
    }
}

impl<'de> serde::Deserialize<'de> for TrustedKey {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(serde::Deserialize)]
        struct KeyHelper {
            id: String,
            public_key: String,
            description: Option<String>,
            added_at: u64,
            is_tofu: bool,
        }

        let helper = KeyHelper::deserialize(deserializer)?;
        let public_key = hex_decode(&helper.public_key)
            .map_err(|e| serde::de::Error::custom(format!("Invalid public key: {}", e)))?;

        Ok(TrustedKey {
            id: helper.id,
            public_key,
            description: helper.description,
            added_at: helper.added_at,
            is_tofu: helper.is_tofu,
        })
    }
}

/// Artifact specification with signature info
#[derive(Debug, Clone)]
pub struct ArtifactSpec {
    /// Artifact identifier
    pub id: String,
    /// Download URL
    pub url: String,
    /// Expected SHA256 hash
    pub sha256: Option<Sha256Hash>,
    /// Signature URL or path
    pub signature_url: Option<String>,
    /// Key ID that should have signed this
    pub signed_by: Option<String>,
}

/// Verify a SHA256 hash
pub fn verify_sha256(content: &[u8], expected: &Sha256Hash) -> bool {
    let actual = compute_sha256(content);
    actual == *expected
}

/// Compute SHA256 hash of content
pub fn compute_sha256(content: &[u8]) -> Sha256Hash {
    use sha2::Digest;
    sha2::Sha256::digest(content).into()
}

/// The SHA-256 of `content`, as `sha256sum` prints it.
pub(crate) fn sha256_hex(content: &[u8]) -> String {
    hex_encode(&compute_sha256(content))
}

/// Verify an Ed25519 signature (RFC 8032) over the 32 bytes of a content hash.
///
/// A weak public key is refused, because one signature can fit more than one content there.
pub fn verify_signature(
    content_hash: &Sha256Hash,
    signature: &Signature,
    public_key: &PublicKey,
) -> bool {
    let signature = ed25519_dalek::Signature::from_bytes(signature);
    ed25519_dalek::VerifyingKey::from_bytes(public_key)
        .is_ok_and(|key| key.verify_strict(content_hash, &signature).is_ok())
}

/// Create 64 bytes that depend on the content and the public key.
///
/// This is no signature: it needs no secret, and [`verify_signature`] refuses it.
#[deprecated(since = "8.4.0", note = "sign with the secret key instead")]
pub fn create_test_signature(content_hash: &Sha256Hash, public_key: &PublicKey) -> Signature {
    let mut signature = [0u8; 64];

    // XOR first 8 bytes
    for (s, (c, p)) in signature
        .iter_mut()
        .take(8)
        .zip(content_hash.iter().zip(public_key.iter()))
    {
        *s = c ^ p;
    }

    // Fill rest with deterministic data
    for (i, s) in signature.iter_mut().enumerate().skip(8) {
        let idx = i % 32;
        // SAFETY: idx is always 0..31 due to modulo, and both arrays are 32 bytes
        let c = content_hash.get(idx).copied().unwrap_or(0);
        let p = public_key.get(idx).copied().unwrap_or(0);
        *s = c ^ p ^ (i as u8);
    }

    signature
}

/// Hex encode bytes
fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Hex decode string to fixed-size array
fn hex_decode(s: &str) -> Result<PublicKey> {
    if s.len() != 64 {
        return Err(Error::Validation(format!(
            "Invalid hex string length: expected 64, got {}",
            s.len()
        )));
    }

    let mut result = [0u8; 32];
    for (dest, chunk) in result.iter_mut().zip(s.as_bytes().chunks(2)) {
        let hex_str = std::str::from_utf8(chunk)
            .map_err(|_| Error::Validation("Invalid hex string".to_string()))?;
        *dest = u8::from_str_radix(hex_str, 16)
            .map_err(|_| Error::Validation("Invalid hex character".to_string()))?;
    }

    Ok(result)
}

/// Get current timestamp
fn current_timestamp() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "signature_tests_signature_10.rs"]
mod tests_extracted;
