# Installation

## Using cargo

```bash
cargo install bashrs
```

This installs `bashrs`, and three small programs for the development of bashrs itself:
`quality-dashboard`, `quality-gate` and `rash-metrics`.

### Verify Installation

```bash
bashrs --version
```

The output starts with `bashrs` and the version number.

## Prebuilt Binary for Linux

The [latest release](https://github.com/paiml/bashrs/releases/latest) has a program that is
statically linked, so it runs on any distribution. For `x86_64`:

```bash
wget https://github.com/paiml/bashrs/releases/download/v8.1.0/bashrs-v8.1.0-x86_64-unknown-linux-musl.tar.gz
tar -xzf bashrs-v8.1.0-x86_64-unknown-linux-musl.tar.gz
sudo cp bashrs-v8.1.0-x86_64-unknown-linux-musl/bashrs /usr/local/bin/
```

For `aarch64`, write that name in place of `x86_64`. On Windows, both ways work inside WSL. On
macOS, use `cargo install bashrs`. There is no package for Homebrew, Debian, Ubuntu or Arch.

## From Source

If you want the latest development version:

```bash
git clone https://github.com/paiml/bashrs.git
cd bashrs
cargo build --release -p bashrs
sudo cp target/release/bashrs /usr/local/bin/
```

## Requirements

- Rust 1.91+ (if building from source)
- Linux, macOS, or WSL on Windows

## Optional Dependencies

For full functionality, consider installing:

- **shellcheck**: For POSIX compliance verification
  ```bash
  # macOS
  brew install shellcheck

  # Ubuntu/Debian
  sudo apt-get install shellcheck

  # Arch
  sudo pacman -S shellcheck
  ```

## Next Steps

Now that you have Rash installed, let's explore the [Quick Start](./quick-start.md) guide!
