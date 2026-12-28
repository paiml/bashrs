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

| Condition | Holds if | Before | After |
|-----------|----------|--------|-------|
| `file_exists = "/a"` | the file is there | yes | yes |
| `command_succeeds = "…"` | `sh -c` ends with 0 | yes | yes |
| `env_matches = { NAME = "regex" }` | the whole value of the variable matches | yes | yes |
| `file_mode = "/a:644"` | the file has this mode | | yes |
| `user_in_group = { user = "a", group = "b" }` | `id -nG` names the group | | yes |
| `service_active = "a"` | `systemctl is-active` says so | | yes |
| `packages_absent = ["a"]` | `dpkg` does not know the packages | | yes |

A relative path starts in the folder of `installer.toml`, and `~` is not expanded. bashrs refuses other conditions.

`[step.verification]` runs commands after the postconditions. Each one has to end with 0, and its output has to contain `expect` if you give it:

```toml
[step.verification]
commands = [{ cmd = "my-app --version", expect = "2.1" }]
```

## Time limit and retries

```toml
[step.timing]
timeout = "5m"
retry = { count = 3, delay = "10s", backoff = "exponential" }
```

After `timeout`, bashrs stops the command of the step and all programs that it started. The limit holds for each command: the script, a condition, a retry. Write `500ms`, `30s`, `5m` or `1h`.

`count = 3` runs a failed step up to three more times. Without `backoff` each wait is as long as `delay`. `linear` waits 10, 20 and 30 seconds, `exponential` 10, 20 and 40.

## After a failure

```toml
[step.on_failure]
action = "continue"
message = "The docs are missing, the program works"
```

`stop` and `abort` end the run, and so does a step without `on_failure`. After `continue` the next step runs, but not one that depends on the failed step. bashrs refuses `notify`: it sends no messages. How to undo a step is in [Checkpointing](./checkpointing.md).

## Variables

```toml
[installer.environment]
APP_USER = { from_env = "SUDO_USER", required = true, validate = "[a-z]+" }

[[step]]
id = "config"
name = "Write the configuration"
action = "script"
environment = { LEVEL = "info", PORT = { default = "8080" } }
```

The variables of `[installer.environment]` reach every step, those of a step only this one. A value comes from the variable `from_env` of the caller, or from the one with the same name, and then from `default`. The whole value has to match `validate`, a regular expression. If a required value is missing, no step runs.

## Artifacts

```toml
[[artifact]]
id = "my-app"
url = "https://example.com/my-app.tar.gz"
sha256 = "…"          # or: sha256_url = "https://example.com/SHA256SUMS"

[[step]]
id = "unpack"
name = "Unpack"
action = "script"
uses_artifacts = { artifacts = ["my-app"] }

[step.script]
content = 'tar xzf "$ARTIFACT_my_app" -C /opt'
```

bashrs downloads the file with `curl` and checks its SHA-256. The step gets the path in `ARTIFACT_` and the id, with `_` for each character that is no letter or digit. If the hash is wrong, the step does not run. bashrs does not check signatures yet.

## Which system

```toml
[installer.requirements]
os = ["ubuntu >= 20.04", "debian >= 11"]
arch = ["x86_64", "aarch64"]
privileges = "root"
```

`run` stops before the first step if none of the systems fits, or if root is needed and you are not root. A step can also say `privileges = "root"`. `validate` does not look at the system.

## One at a time

Steps with the same `constraints = { exclusive_resource = "apt" }` do not run at the same time, also not in two runs of bashrs on one system.

## Parts without effect

A few parts of `installer.toml` have no effect yet: `requirements.network`, `[installer.security]`, `[installer.hermetic]`, `[installer.distributed]`, `[installer.test_matrix]`, `[installer.golden_traces]`, and an artifact that no step uses. `run`, `validate` and `test` print a warning that names those in your file.

## Next Steps

- [Checkpointing](./checkpointing.md) - What a run records
- [Testing](./testing.md) - Check an installer, and try it in a container
