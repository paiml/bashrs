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

The first step that fails ends the run, and `bashrs installer run` exits with 1. bashrs cannot
resume an installer or roll it back yet. The next run starts with the first step again, so write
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

`[step.checkpoint]` with its `rollback` and `state_files` has no effect yet, and
`bashrs installer resume` is refused.

## Next Steps

- [Testing](./testing.md) - Check an installer, and try it in a container
