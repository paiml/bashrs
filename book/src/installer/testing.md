# Testing an Installer

`bashrs installer test` checks `installer.toml`: whether it can be parsed, and whether its
steps and artifacts fit together. It does not run a step.

```bash
bashrs installer test my-installer
```

It exits with 1 if something is wrong.

## On other platforms

bashrs cannot start containers for a test. To test an installer on another platform, run it in a container of that platform:

```bash
docker run --rm -v "$PWD:/work" -w /tmp debian:12 \
  /work/bashrs installer run /work/my-installer
```

This needs the [prebuilt binary](../getting-started/installation.md) of bashrs as `bashrs` in the
current folder. The installer writes its checkpoint to `my-installer/.checkpoint`.

## Next Steps

- [CLI Reference](../reference/cli.md) - All command options
