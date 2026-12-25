use crate::models::{Error, Result};

#[derive(Debug, Clone)]
pub enum ContainerFormat {
    #[allow(clippy::upper_case_acronyms)]
    OCI,
    Docker,
}

/// Describes a container image that holds only a program
pub struct DistrolessBuilder {
    scratch: bool,
    #[allow(dead_code)]
    static_binary: Vec<u8>,
    format: ContainerFormat,
}

impl DistrolessBuilder {
    pub fn new(binary: Vec<u8>) -> Self {
        Self {
            scratch: true,
            static_binary: binary,
            format: ContainerFormat::OCI,
        }
    }

    pub fn with_format(mut self, format: ContainerFormat) -> Self {
        self.format = format;
        self
    }

    /// The text of a Dockerfile that copies a static program named `rash` into an empty image.
    ///
    /// # Errors
    /// An OCI image cannot be built yet. Up to 8.0.0 this returned an archive that no container
    /// engine could load (#1423).
    pub fn build(&self) -> Result<Vec<u8>> {
        match self.format {
            ContainerFormat::OCI => Err(Error::Unsupported(
                "an OCI image cannot be built yet".to_string(),
            )),
            ContainerFormat::Docker => self.build_docker(),
        }
    }

    fn build_docker(&self) -> Result<Vec<u8>> {
        // Create Dockerfile
        let dockerfile = if self.scratch {
            r#"FROM scratch
COPY rash /rash
USER 65534:65534
ENTRYPOINT ["/rash"]
"#
            .to_string()
        } else {
            r#"FROM alpine:3.19
RUN apk add --no-cache dash
COPY rash /usr/local/bin/rash
USER nobody
ENTRYPOINT ["/usr/local/bin/rash"]
"#
            .to_string()
        };

        Ok(dockerfile.into_bytes())
    }
}

/// Generate a minimal Dockerfile for building static binaries
pub fn generate_build_dockerfile() -> String {
    r#"# Build stage for static RASH binary
FROM rust:1.75-alpine AS builder

# Install build dependencies
RUN apk add --no-cache musl-dev

# Copy source
WORKDIR /build
COPY . .

# Build static binary
RUN cargo build --release --target x86_64-unknown-linux-musl

# Runtime stage
FROM scratch
COPY --from=builder /build/target/x86_64-unknown-linux-musl/release/rash /rash
USER 65534:65534
ENTRYPOINT ["/rash"]
"#
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dockerfile_generation() {
        let builder = DistrolessBuilder::new(vec![1, 2, 3]);
        let dockerfile = builder.build_docker().unwrap();
        let content = String::from_utf8(dockerfile).unwrap();

        assert!(content.contains("FROM scratch"));
        assert!(content.contains("USER 65534:65534"));
        assert!(content.contains("ENTRYPOINT"));
    }

    /// #1423: the archive had a layer that was no tar file, and a checksum of zeros
    #[test]
    fn test_1423_an_oci_image_is_refused() {
        let error = DistrolessBuilder::new(vec![1, 2, 3]).build().unwrap_err();
        assert!(error
            .to_string()
            .contains("an OCI image cannot be built yet"));
        let docker = DistrolessBuilder::new(vec![]).with_format(ContainerFormat::Docker);
        assert!(docker.build().unwrap().starts_with(b"FROM scratch\n"));
    }

    #[test]
    fn test_build_dockerfile() {
        let dockerfile = generate_build_dockerfile();
        assert!(dockerfile.contains("rust:1.75-alpine"));
        assert!(dockerfile.contains("x86_64-unknown-linux-musl"));
    }
}
