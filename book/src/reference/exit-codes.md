# Exit Codes

Every command exits with 0, 1 or 2.

| Exit code | Meaning |
|---|---|
| 0 | It worked, and nothing was found |
| 1 | The command ran, and the answer is no: a warning, a script that `purify` refuses, a file that is not formatted |
| 2 | An error was found, a file cannot be read or written, or an option is wrong |

## By command

| Command | 0 | 1 | 2 |
|---|---|---|---|
| `bashrs lint` | Nothing found | Warnings, but no errors | Errors, or a file cannot be read |
| `bashrs purify` | Written | The script has a syntax error, or uses something POSIX `sh` cannot do | A file cannot be read or written |
| `bashrs format` | Written | The script has a syntax error | A file cannot be read or written |
| `bashrs format --check` | Formatted | Not formatted, or a syntax error | A file cannot be read |
| `bashrs build` | Written. Some unsupported code, such as a closure, is not noticed | The Rust code uses something that `build` knows it does not support | A file cannot be read, or is not Rust |
| `bashrs audit` | No errors, warnings are allowed | | Errors, or a file cannot be read |
| `bashrs test` | All tests pass, or there are none | | A test fails |
| `bashrs config lint` | Nothing found | Something found | A file cannot be read |
| `bashrs make lint` | Nothing found | Warnings | Errors, or a file cannot be read |

`bashrs dockerfile lint` exits with 0 whatever it finds. Use `bashrs lint Dockerfile` to fail a build.

`bashrs safety-check` prints a risk and exits with 0, or with 1 when it cannot read the file.

## Choose what fails `lint`

By default a warning is enough. `--fail-on` moves the limit:

```bash
bashrs lint --fail-on error deploy.sh   # warnings are printed, but exit with 0
bashrs lint --fail-on info deploy.sh    # any finding fails
```

## In a script

```bash
bashrs lint deploy.sh
case $? in
  0) echo "clean" ;;
  1) echo "warnings" ;;
  *) echo "errors, or bashrs could not run"; exit 1 ;;
esac
```

`purify` writes nothing when it refuses a script, so a command that depends on the result can follow with `&&`:

```bash
bashrs purify deploy.sh -o deploy-posix.sh && sh deploy-posix.sh
```

## In CI

Any exit code other than 0 fails the step, so no extra code is needed:

```yaml
- name: Lint shell scripts
  run: bashrs lint --fail-on error scripts/*.sh
```

## See also

- [CLI Commands](./cli.md)
- [Configuration](./configuration.md)
