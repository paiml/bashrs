# Checkpointing

`bashrs installer run` records each step in `checkpoint.json`: whether it completed, failed or
has not started, and why a step failed.

```bash
bashrs installer run my-installer
cat my-installer/.checkpoint/checkpoint.json
```

`--checkpoint-dir` puts the file in another folder:

```bash
bashrs installer run my-installer --checkpoint-dir /tmp/my-checkpoints
```

## After a failure

The first step that fails ends the run, and `bashrs installer run` exits with 1, unless the step
says `on_failure = { action = "continue" }`. bashrs cannot resume an installer yet. The next run starts with the first step again, so write
each step in such a way that it can run twice:

```toml
[[step]]
id = "install"
name = "Install Application"
action = "script"

[step.script]
content = '''
set -e
mkdir -p /opt/my-app
curl -fsSL https://example.com/app.tar.gz | tar xz -C /opt/my-app
ln -sfn /opt/my-app/bin/app /usr/local/bin/app
'''

[step.postconditions]
command_succeeds = "app --version"
```

A step can also say how to undo it:

```toml
[step.checkpoint]
enabled = true
state_files = ["/etc/my-app.conf"]
rollback = "rm -rf /opt/my-app"
```

If the step fails, after all its retries, bashrs puts the state files back as they were and runs
`rollback`. A file that was not there before is removed. The steps before it stay as they are. With
`on_failure = { action = "stop", preserve_state = true }` nothing is undone, so that you can look.

## Next Steps

- [Testing](./testing.md) - Check an installer, and try it in a container
