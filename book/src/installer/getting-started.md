# Getting Started with Installers

This guide walks you through creating your first TDD-first installer.

## Prerequisites

- bashrs installed (`cargo install bashrs`)
- Basic understanding of shell scripting

## Step 1: Initialize Project

Create a new installer project:

```bash
bashrs installer init my-app-installer --description "My application installer"
```

Output:
```text
✓ Initialized installer project: my-app-installer
  Path: /path/to/my-app-installer

  Created:
    - installer.toml (installer specification)
    - tests/mod.rs (test harness)
    - tests/falsification.rs (placeholders for your tests)
    - templates/ (template files)

Next steps:
  1. Edit installer.toml to define steps
  2. Run: bashrs installer validate my-app-installer
  3. Run: bashrs installer run my-app-installer --dry-run
```

## Step 2: Edit installer.toml

Open `installer.toml` and customize it for your application:

```toml
[installer]
name = "my-app"
version = "1.0.0"
description = "Installs My Application"
author = "Your Name <you@example.com>"

# Step 1: Create directories
[[step]]
id = "create-dirs"
name = "Create Installation Directories"
action = "script"

[step.script]
interpreter = "sh"
content = '''
mkdir -p /opt/my-app/bin /etc/my-app
'''

[step.postconditions]
file_exists = "/opt/my-app/bin"

# Step 2: Download binary
[[step]]
id = "download-binary"
name = "Download Application Binary"
action = "script"
depends_on = ["create-dirs"]

[step.script]
content = '''
curl -fsSL https://github.com/example/my-app/releases/latest/download/my-app-linux-amd64 \
  -o /opt/my-app/bin/my-app
chmod +x /opt/my-app/bin/my-app
'''

[step.postconditions]
command_succeeds = "test -x /opt/my-app/bin/my-app"

# Step 3: Create config
[[step]]
id = "create-config"
name = "Create Default Configuration"
action = "script"
depends_on = ["download-binary"]

[step.script]
content = '''
cat > /etc/my-app/config.toml << 'EOF'
[settings]
log_level = "info"
data_dir = "/var/lib/my-app"
EOF
'''

# Step 4: Verify installation
[[step]]
id = "verify"
name = "Verify Installation"
action = "script"
depends_on = ["create-config"]

[step.script]
content = '''
/opt/my-app/bin/my-app --version
'''
```

## Step 3: Validate

Check that your installer is valid:

```bash
bashrs installer validate my-app-installer
```

Output:
```text
✓ Installer is valid
  Steps: 4
  Artifacts: 0
```

## Step 4: Preview with Dry-Run

Check the file as `run` would, without running a step:

```bash
bashrs installer run my-app-installer --dry-run
```

## Step 5: Visualize Dependencies

Generate a dependency graph:

```bash
bashrs installer graph my-app-installer --format mermaid
```

Output:
```mermaid
graph TD
    A[create-dirs] --> B[download-binary]
    B --> C[create-config]
    C --> D[verify]
```

## Step 6: Test Across Platforms

bashrs cannot start containers for a test yet. [Testing an Installer](./testing.md) shows how to
run your installer in a container of another platform.

## Step 7: Execute

Run the installer. This example writes to `/opt` and `/etc`, so it needs root:

```bash
bashrs installer run my-app-installer
```

## If a step fails

The run stops there and exits with 1. bashrs cannot resume an installer yet, so the next run starts with the first step. [Checkpointing](./checkpointing.md) shows what is recorded.

## Next Steps

- Learn about [Step Types](./step-types.md)
- Read about [Checkpointing](./checkpointing.md)
