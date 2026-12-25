# Installer Framework

`bashrs installer` runs an installer that is described in `installer.toml`: a list of steps, with
conditions that have to hold before and after each one. The first step that fails ends the run.

| Feature | Description |
|---------|-------------|
| **Conditions** | A step runs only if its preconditions hold, and fails unless its postconditions hold |
| **Validation** | `validate` and `run --dry-run` check the file without running a step |
| **Dependency graph** | `graph` draws which step needs which |
| **Audit** | `audit` looks for security and quality problems in `installer.toml`, and for `curl … \| sh` and `eval` in the script of each step and in the scripts next to it that a step names. It lists the files that a step starts as `bash FILE`, `. FILE` or `./FILE` and that it cannot read. Use `bashrs lint` for all other checks of a script |
| **From bash** | `from-bash` makes a project with one step, which runs an unchanged copy of a bash script |

**Not done yet:** downloading artifacts, checking signatures, locking versions, resuming, rolling
back, running steps in parallel, and testing on other platforms. Up to 8.0.0, some commands said
that they did these things. They now refuse, or print a warning.

## Quick Start

```bash
# Initialize a new installer project
bashrs installer init my-app-installer

# Validate the specification
bashrs installer validate my-app-installer

# Check it as `run` would, without running a step
bashrs installer run my-app-installer --dry-run

# Execute the installer
bashrs installer run my-app-installer
```

## Project Structure

When you run `bashrs installer init`, the following structure is created:

```text
my-app-installer/
├── installer.toml          # Declarative specification
├── tests/
│   ├── mod.rs              # Test module
│   └── falsification.rs    # Placeholders: they pass until you write them
└── templates/              # Template files
```

## installer.toml Format

The `installer.toml` file defines your installer declaratively:

```toml
[installer]
name = "my-app"
version = "1.0.0"
description = "My application installer"

[[step]]
id = "install-deps"
name = "Install Dependencies"
action = "script"

[step.script]
interpreter = "sh"
content = '''
apt-get update
apt-get install -y curl git
'''

[[step]]
id = "download-app"
name = "Download Application"
action = "script"
depends_on = ["install-deps"]

[step.script]
content = '''
curl -L https://example.com/app.tar.gz -o app.tar.gz
'''
```

## Commands Reference

| Command | Description |
|---------|-------------|
| `init <name>` | Initialize new installer project |
| `validate <path>` | Validate installer.toml |
| `run <path>` | Execute installer |
| `test <path>` | The same as `validate` |
| `graph <path>` | Generate dependency graph |
| `audit <path>` | Look for security and quality problems |
| `from-bash <file>` | Make a project with one step, which runs a copy of a bash script |
| `keyring` | Manage signing keys, which no command uses yet |

## Next Steps

- [Getting Started](./getting-started.md) - Create your first installer
- [Step Types](./step-types.md) - Available action types
- [Checkpointing](./checkpointing.md) - What a run records
- [Testing](./testing.md) - Check an installer, and try it in a container
