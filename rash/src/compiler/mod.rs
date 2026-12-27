//! Compiler module for bashrs
//!
//! ## Safety Note
//! Compiler uses unwrap() on validated AST operations and checked invariants.
#![allow(clippy::unwrap_used)]
#![allow(clippy::indexing_slicing)]

use crate::models::{Error, Result};
use std::io::Write;

pub mod loader;
pub mod optimize;

#[derive(Debug, Clone, Copy)]
pub enum RuntimeType {
    Dash,    // 180KB static binary
    Busybox, // 900KB with coreutils
    Minimal, // 50KB custom interpreter
}

#[derive(Debug, Clone, Copy)]
pub enum CompressionLevel {
    Fast,
    Balanced,
    Best,
}

impl CompressionLevel {
    pub fn level(&self) -> i32 {
        match self {
            CompressionLevel::Fast => 3,
            CompressionLevel::Balanced => 11,
            CompressionLevel::Best => 19,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum StripLevel {
    None,
    Debug,
    All,
}

/// Settings for a binary with a shell and a script in it. [`BinaryCompiler::compile`] is not
/// implemented; [`create_self_extracting_script`] is.
#[derive(Debug)]
pub struct BinaryCompiler {
    runtime: RuntimeType,
    #[allow(dead_code)]
    compression: CompressionLevel,
    #[allow(dead_code)]
    strip_level: StripLevel,
}

impl BinaryCompiler {
    pub fn new(runtime: RuntimeType) -> Self {
        Self {
            runtime,
            compression: CompressionLevel::Balanced,
            strip_level: StripLevel::All,
        }
    }

    pub fn with_compression(mut self, level: CompressionLevel) -> Self {
        self.compression = level;
        self
    }

    pub fn with_strip_level(mut self, level: StripLevel) -> Self {
        self.strip_level = level;
        self
    }

    /// Not implemented: returns an error for every script.
    ///
    /// Up to 8.0.0 this returned the shell of the host with the script behind it, which nothing
    /// ever ran (#1423).
    pub fn compile(&self, _script: &str) -> Result<Vec<u8>> {
        Err(Error::Unsupported(format!(
            "a binary with the runtime {:?} cannot be built yet; \
             a self-extracting script can (`create_self_extracting_script`)",
            self.runtime
        )))
    }
}

/// Create a self-extracting shell script
///
/// The program runs in the shell that starts the file, so it gets the arguments and the input, and
/// its exit status is that of the file. It needs `base64`, and `zstd` or `gzip`, to unpack itself.
pub fn create_self_extracting_script(script: &str, output_path: &str) -> Result<()> {
    let compressed = zstd::encode_all(script.as_bytes(), 11)
        .map_err(|e| Error::Internal(format!("Compression failed: {e}")))?;

    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &compressed);

    let self_extract = format!(
        r#"#!/bin/sh
# Self-extracting RASH script
set -euf

# Unpack the script. It runs in this shell, so that it gets the arguments and the input
if command -v base64 >/dev/null && command -v zstd >/dev/null; then
    script=$(printf '%s' '{}' | base64 -d | zstd -dc)
elif command -v base64 >/dev/null && command -v gzip >/dev/null; then
    script=$(printf '%s' '{}' | base64 -d | gzip -dc)
else
    echo "Error: base64, and zstd or gzip, are needed to unpack this script" >&2
    exit 1
fi
eval "$script"
"#,
        encoded,
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            compress_gzip(script.as_bytes())
        )
    );

    std::fs::write(output_path, self_extract)
        .map_err(|e| Error::Internal(format!("Failed to write output: {e}")))?;

    // Make executable
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(output_path)
            .map_err(|e| Error::Internal(format!("Failed to get metadata: {e}")))?
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(output_path, perms)
            .map_err(|e| Error::Internal(format!("Failed to set permissions: {e}")))?;
    }

    Ok(())
}

fn compress_gzip(data: &[u8]) -> Vec<u8> {
    use flate2::write::GzEncoder;
    use flate2::Compression;

    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ===== CompressionLevel Tests =====

    #[test]
    fn test_compression_level_fast() {
        assert_eq!(CompressionLevel::Fast.level(), 3);
    }

    #[test]
    fn test_compression_level_balanced() {
        assert_eq!(CompressionLevel::Balanced.level(), 11);
    }

    #[test]
    fn test_compression_level_best() {
        assert_eq!(CompressionLevel::Best.level(), 19);
    }

    // ===== RuntimeType Tests =====

    #[test]
    fn test_runtime_type_debug() {
        let dash = RuntimeType::Dash;
        let busybox = RuntimeType::Busybox;
        let minimal = RuntimeType::Minimal;

        // Just test that Debug trait is implemented
        let _ = format!("{:?}", dash);
        let _ = format!("{:?}", busybox);
        let _ = format!("{:?}", minimal);
    }

    #[test]
    fn test_runtime_type_clone() {
        let dash = RuntimeType::Dash;
        let cloned = dash;
        assert!(matches!(cloned, RuntimeType::Dash));
    }

    // ===== StripLevel Tests =====

    #[test]
    fn test_strip_level_debug() {
        let none = StripLevel::None;
        let debug = StripLevel::Debug;
        let all = StripLevel::All;

        let _ = format!("{:?}", none);
        let _ = format!("{:?}", debug);
        let _ = format!("{:?}", all);
    }

    // ===== BinaryCompiler Tests =====

    #[test]
    fn test_binary_compiler_new() {
        let compiler = BinaryCompiler::new(RuntimeType::Dash);
        assert!(matches!(compiler.runtime, RuntimeType::Dash));
        assert!(matches!(compiler.compression, CompressionLevel::Balanced));
        assert!(matches!(compiler.strip_level, StripLevel::All));
    }

    #[test]
    fn test_binary_compiler_with_compression() {
        let compiler =
            BinaryCompiler::new(RuntimeType::Dash).with_compression(CompressionLevel::Best);
        assert!(matches!(compiler.compression, CompressionLevel::Best));
    }

    #[test]
    fn test_binary_compiler_with_strip_level() {
        let compiler = BinaryCompiler::new(RuntimeType::Dash).with_strip_level(StripLevel::None);
        assert!(matches!(compiler.strip_level, StripLevel::None));
    }

    #[test]
    fn test_binary_compiler_builder_chain() {
        let compiler = BinaryCompiler::new(RuntimeType::Busybox)
            .with_compression(CompressionLevel::Fast)
            .with_strip_level(StripLevel::Debug);

        assert!(matches!(compiler.runtime, RuntimeType::Busybox));
        assert!(matches!(compiler.compression, CompressionLevel::Fast));
        assert!(matches!(compiler.strip_level, StripLevel::Debug));
    }

    /// #1423: the bytes that it returned never ran the script
    #[test]
    fn test_1423_a_binary_is_refused_for_every_runtime() {
        for runtime in [
            RuntimeType::Dash,
            RuntimeType::Busybox,
            RuntimeType::Minimal,
        ] {
            let error = BinaryCompiler::new(runtime)
                .compile("echo hello")
                .unwrap_err();
            let expected = format!("a binary with the runtime {runtime:?} cannot be built yet");
            assert!(error.to_string().contains(&expected), "{error}");
        }
    }

    // ===== compress_gzip Tests =====

    #[test]
    fn test_compress_gzip_empty() {
        let result = compress_gzip(&[]);
        // Gzip header is at least 10 bytes
        assert!(result.len() >= 10);
    }

    #[test]
    fn test_compress_gzip_small_data() {
        let data = b"hello world";
        let compressed = compress_gzip(data);
        // Compressed data should exist
        assert!(!compressed.is_empty());
    }

    #[test]
    fn test_compress_gzip_large_data() {
        let data = vec![b'A'; 10000];
        let compressed = compress_gzip(&data);
        // Highly repetitive data should compress well
        assert!(compressed.len() < data.len());
    }

    #[test]
    fn test_compress_gzip_decompresses_correctly() {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let original = b"test data for compression";
        let compressed = compress_gzip(original);

        let mut decoder = GzDecoder::new(&compressed[..]);
        let mut decompressed = Vec::new();
        decoder.read_to_end(&mut decompressed).unwrap();

        assert_eq!(decompressed, original);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod self_extracting_tests;
