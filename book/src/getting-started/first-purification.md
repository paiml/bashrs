# Your First Purification

This tutorial takes a small bash script, finds its problems with `bashrs lint`, and turns it into a POSIX `sh` script that is safe to run twice.

You need `bashrs` installed (`bashrs --version` should work) and, for step 4, `shellcheck`.

## The Script

Save this as `deploy.sh`:

```bash
#!/bin/bash
# deploy.sh - copy the application into a new release

SESSION_ID=$RANDOM
RELEASE=$1

echo "Session: $SESSION_ID"
mkdir releases/$RELEASE
cp -r app/* releases/$RELEASE/
rm current
ln -s releases/$RELEASE current
echo "Deployed $RELEASE"
```

Give it something to deploy, and run it twice:

```bash
mkdir -p app releases
touch app/index.html
bash deploy.sh v1
bash deploy.sh v1
```

```text
Session: 12637
rm: cannot remove 'current': No such file or directory
Deployed v1
Session: 14713
mkdir: cannot create directory ‘releases/v1’: File exists
Deployed v1
```

The session number changes on every run, and each run prints an error.

## Step 1: Lint the Script

```bash
bashrs lint deploy.sh
```

Among the findings, these three are what `purify` will fix:

```text
4:12-19 [error] DET001: Non-deterministic $RANDOM usage - requires manual fix (UNSAFE)
8:1-6 [warning] IDEM001: Non-idempotent mkdir - add -p flag (SAFE-WITH-ASSUMPTIONS)
10:1-3 [warning] IDEM002: Non-idempotent rm - add -f flag (SAFE-WITH-ASSUMPTIONS)
```

Lint also reports the unquoted `$RELEASE`, and warns about paths built from an argument. `purify` adds the quotes. It does not check paths, so that part stays your job.

## Step 2: Purify It

```bash
bashrs purify deploy.sh -o deploy_purified.sh
```

```text
deploy.sh:4: warning: `$RANDOM` is now 0, so that every run gives the same result
deploy.sh:8: warning: `$RELEASE` is now quoted, so it is always one word
deploy.sh:8: warning: `mkdir` is now `mkdir -p`, which succeeds even if the folder exists. If the script needs the error, write `mkdir ... || exit 1`
deploy.sh:9: warning: `$RELEASE` is now quoted, so it is always one word
deploy.sh:10: warning: `rm` is now `rm -f`, which succeeds even if the file is missing. If the script needs the error, write `rm ... || exit 1`
deploy.sh:11: warning: `$RELEASE` is now quoted, so it is always one word
```

Each warning is a place where the new script can differ from the old one. Here all six are fine: the session number is only printed, a release name is one word, and nothing in the script looks at the result of `mkdir` or `rm`.

## Step 3: Read the Result

`deploy_purified.sh` is your script, with only the necessary edits:

```sh
#!/bin/sh
# deploy.sh - copy the application into a new release

SESSION_ID=0
RELEASE="$1"

echo "Session: $SESSION_ID"
mkdir -p releases/"$RELEASE"
cp -r app/* releases/"$RELEASE"/
rm -f current
ln -s releases/"$RELEASE" current
printf '%s\n' "Deployed $RELEASE"
```

The last `echo` became `printf`, because `echo` in `sh` can read a backslash in `$RELEASE` as an escape such as `\n`.

If you need a real session number, pass it in as an argument instead of using `$RANDOM`.

`bashrs purify deploy.sh --diff` shows the same edits as a diff.

## Step 4: Check It

```bash
shellcheck -s sh deploy_purified.sh
```

No output means that `shellcheck` found nothing. Now start again and run the purified script twice:

```bash
rm -rf releases/v1 current
sh deploy_purified.sh v1
sh deploy_purified.sh v1
```

```text
Session: 0
Deployed v1
Session: 0
Deployed v1
```

Both runs print the same thing, and neither prints an error.

## If `purify` Stops

Some bash features have no POSIX `sh` equivalent. `purify` then writes nothing and tells you where the problem is:

```text
Unsupported feature: No POSIX sh equivalent: line 1: the array `servers`
```

Rewrite that line by hand, or keep the script in bash.

## What's Next?

- [What is Purification?](../concepts/purification.md) lists what is changed, translated, refused and left alone, and the known limits.
- [Interactive REPL](./repl.md) lets you try single lines.
