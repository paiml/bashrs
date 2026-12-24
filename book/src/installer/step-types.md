# Step Types

The installer framework supports various step types for different operations.

## Script Action

The most flexible action type. Runs arbitrary shell scripts:

```toml
[[step]]
id = "run-script"
name = "Run Custom Script"
action = "script"

[step.script]
interpreter = "sh"  # Options: sh, bash, dash
content = '''
echo "Running installation..."
mkdir -p ~/.local/bin
'''
```

### Script Options

| Option | Description | Default |
|--------|-------------|---------|
| `interpreter` | Shell interpreter | `sh` |
| `content` | Script content | required |

The step fails if the last command of the script fails. Start the script with `set -e` to stop at the first command that fails. A step gets no input, so a script that asks a question reads an empty answer. It ends when all programs that it started have closed their output, so redirect the output of a program that stays in the background.

## Package Installation (apt)

Install packages via apt package manager:

```toml
[[step]]
id = "install-deps"
name = "Install Dependencies"
action = "apt-install"
packages = ["curl", "git", "build-essential"]
```

## File Write

Write content to a file:

```toml
[[step]]
id = "create-config"
name = "Create Configuration File"
action = "file-write"
path = "/etc/my-app/config.toml"
content = '''
[settings]
log_level = "info"
'''
```

A relative path starts in the folder of `installer.toml`, where the scripts run too. bashrs refuses `~` and `$` in a path, because it does not expand them.

## User/Group Management

Add users to groups:

```toml
[[step]]
id = "add-docker-group"
name = "Add User to Docker Group"
action = "user-add-to-group"
user = "alice"
group = "docker"
```

## Step Dependencies

The steps run one after the other, in the order of the file. `depends_on` names the steps that have to come before this one. bashrs refuses the file if one of them does not:

```toml
[[step]]
id = "step-a"
name = "First Step"
action = "script"
[step.script]
content = "echo 'Step A'"

[[step]]
id = "step-b"
name = "Second Step"
action = "script"
depends_on = ["step-a"]
[step.script]
content = "echo 'Step B'"

[[step]]
id = "step-c"
name = "Third Step"
action = "script"
depends_on = ["step-a", "step-b"]
[step.script]
content = "echo 'Step C'"
```

## Preconditions and Postconditions

A step does not run if a precondition does not hold, and it fails if a postcondition does not hold afterwards:

```toml
[[step]]
id = "install"
name = "Install Application"
action = "script"

# Preconditions (must be true before step runs)
[step.preconditions]
file_exists = "/usr/bin/curl"
command_succeeds = "which curl"

# Postconditions (must be true after step completes)
[step.postconditions]
file_exists = "/usr/local/bin/my-app"
command_succeeds = "my-app --version"

[step.script]
content = '''
curl -fsSL https://example.com/my-app -o /usr/local/bin/my-app
chmod +x /usr/local/bin/my-app
'''
```

Preconditions are `file_exists` and `command_succeeds`. Postconditions are these two, `service_active` and `packages_absent`. A relative path starts in the folder of `installer.toml`, and `~` is not expanded. bashrs refuses other conditions, such as `file_mode`: use `command_succeeds` for them. `packages_absent` needs `dpkg`.

## Parts without effect

bashrs reads some parts of `installer.toml` and does not use them yet, such as `[[artifact]]`, `[installer.requirements]`, `[step.timing]`, `[step.checkpoint]`, `[step.on_failure]` and `privileges`. `run`, `validate` and `test` print a warning that names those in your file. `[step.verification]` is refused: put its command into `command_succeeds` of `[step.postconditions]`. To retry a command or to limit its time, do that in the script of the step.

## Next Steps

- [Checkpointing](./checkpointing.md) - What a run records
- [Testing](./testing.md) - Check an installer, and try it in a container
