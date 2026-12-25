# Makefile Purification with Rash

Rash provides **Makefile purification** - finding non-deterministic patterns in GNU Makefiles and fixing the lists of files among them.

## Why Purify Makefiles?

### The Problem

Makefiles often contain non-deterministic constructs that lead to unreproducible builds:

```makefile
# ❌ Non-deterministic - file order depends on filesystem
SOURCES := $(wildcard src/*.c)
HEADERS := $(wildcard include/*.h)

# ❌ Non-deterministic - find output order varies
ALL_FILES := $(shell find . -name '*.c')

# ❌ Parallel build races - multiple targets write same file
build/config.h: generate-config
	./gen-config > build/config.h

build/defaults.h: generate-defaults
	./gen-defaults > build/config.h  # ❌ Race condition!
```

**Result**: Different build outputs on different machines, flaky parallel builds, hard-to-reproduce bugs.

### The Solution

`bashrs make purify` sorts these lists, and its report names targets that write to the same file:

```makefile
# ✅ Deterministic - sorted file order
SOURCES := $(sort $(wildcard src/*.c))
HEADERS := $(sort $(wildcard include/*.h))

# ✅ Deterministic - sorted find output
ALL_FILES := $(sort $(shell find . -name '*.c'))
```

## Features

`bashrs make purify` puts `$(wildcard …)` and `$(shell find …)` into `$(sort …)`. For other problems it leaves the Makefile as it is, and `--report` names what a person has to decide.

For this Makefile

```makefile
SOURCES := $(wildcard src/*.c)
ALL_FILES := $(shell find . -name "*.c")
BUILD_ID := $(shell date +%s)

app: $(SOURCES)
	gcc -o app $(SOURCES)
```

`bashrs make purify --report Makefile -o Makefile.purified` prints:

```text
Makefile Purification Report
============================
Transformations Applied: 5
Issues Fixed: 2
Manual Fixes Needed: 3

1: ✅ Wrapped $(wildcard in variable 'SOURCES' with $(sort ...)
2: ✅ Wrapped $(shell find in variable 'ALL_FILES' with $(sort ...)
3: ⚠️  Manual fix needed for variable 'BUILD_ID': NO_TIMESTAMPS
4: ⚠️  Non-deterministic timestamp in 'BUILD_ID': $(shell date +%s) - consider using SOURCE_DATE_EPOCH
5: 💡 Suggestion: Use SOURCE_DATE_EPOCH for reproducible timestamps in 'BUILD_ID'
```

`bashrs make lint` checks a Makefile with the rules MAKE001 to MAKE020 and some shell rules, and changes nothing. `bashrs explain MAKE001` describes a rule.

## Quick Start

### Analyze a Makefile

```bash
# Check for issues
$ bashrs make lint Makefile

# Write the purified Makefile to another file
$ bashrs make purify Makefile -o Makefile.purified

# Change the Makefile itself; the old one is kept as Makefile.bak
$ bashrs make purify Makefile --fix
```

### Example: Before and After

**Before** (`Makefile`):
```makefile
# Compiler settings
CC := gcc
CFLAGS := -O2 -Wall

# ❌ Non-deterministic wildcards
SOURCES := $(wildcard src/*.c)
HEADERS := $(wildcard include/*.h)
OBJECTS := $(SOURCES:.c=.o)

# Build rule
all: build/myapp

build/myapp: $(OBJECTS)
	$(CC) $(CFLAGS) -o $@ $(OBJECTS)
```

**After** (`bashrs make purify Makefile`; comments and blank lines changed here by hand):
```makefile
# Compiler settings
CC := gcc
CFLAGS := -O2 -Wall

# ✅ Deterministic - sorted wildcards
SOURCES := $(sort $(wildcard src/*.c))
HEADERS := $(sort $(wildcard include/*.h))
OBJECTS := $(SOURCES:.c=.o)

# Build rule
all: build/myapp

build/myapp: $(OBJECTS)
	$(CC) $(CFLAGS) -o $@ $(OBJECTS)
```

**Verification**:
```bash
# Build twice - should be identical
$ make clean && make
$ md5sum build/myapp > checksum1.txt

$ make clean && make
$ md5sum build/myapp > checksum2.txt

$ diff checksum1.txt checksum2.txt
# ✅ No differences - build is reproducible!
```

## Use Cases

### 1. Reproducible Builds

Ensure the same source code always produces the same binary:

```bash
# Purify Makefile
$ bashrs make purify --fix Makefile

# Build on machine A
$ make clean && make
$ md5sum build/app
abc123...

# Build on machine B (same source)
$ make clean && make
$ md5sum build/app
abc123...  # ✅ Identical
```

### 2. Parallel Build Safety

Find targets that write to the same file:

```makefile
build/config.h: generate-config
	./gen-config > build/config.h

build/defaults.h: generate-defaults
	./gen-defaults > build/config.h
```

`bashrs make purify --report` prints, among others:

```text
1: ⚠️  Race condition detected: targets ["build/config.h", "build/defaults.h"] write to same file 'build/config.h'
```

The Makefile stays as it is, because only you know the right file.

### 3. CI/CD Reliability

Eliminate flaky builds in continuous integration:

```yaml
# .github/workflows/build.yml
- name: Lint Makefile
  run: bashrs make lint Makefile

- name: Build (parallel)
  run: make -j$(nproc)
```

### 4. Cross-Platform Consistency

`$(wildcard …)` and `find` can return files in another order on another machine. Sorted lists are the same:

```bash
# purify Makefile to use sorted wildcards
$ bashrs make purify --fix Makefile
```

## How It Works

Rash Makefile purification follows these steps:

1. **Parse** Makefile to AST
2. **Analyze** for non-deterministic patterns
3. **Transform** AST to fix issues
4. **Generate** purified Makefile

### What is refused

The parser knows a part of the language of make. After the first step, `make purify` writes the Makefile once without a change and compares it with the original, line by line. If a line is missing or different, it stops, names the line, and writes no file:

```text
Makefile:2: `make purify` cannot carry this line over: `export V`. Nothing was written
```

Among others, these forms are refused in 8.1.0:

- `export V`, `unexport V` and `vpath` (`export V := x` is carried over)
- `undefine V`, `V ::= x`, `define … endef`, and `$(eval $(call …))` or `$(error …)` on a line of its own
- rules with two colons (`clean::`), and targets with a colon in the name (`a\:b`)
- `ifeq "a" "b"`, `else ifeq (…)`, a comment after `else`, and conditions inside a condition
- in a recipe: a comment line without a tab, a condition, a comment that ends in a backslash, or more than one blank line between two commands
- a recipe on the line of its rule (`all: ; echo a`) with more than one blank between words
- a command that ends in a backslash and a blank, with another line after it

Comments and blank lines outside of recipes are not compared, and files that the Makefile includes are not read.

A recipe line that a backslash splits becomes one line. If the split is in a quoted text, the shell can get other blanks after that, and a warning names the line. The same is true for a here-document with `.ONESHELL`, and for a `SHELL` such as python. With `--skip-consolidation` the first command of a recipe stays split.

`--max-line-length` splits a line only at a single blank between two words. A quoted text, a comment, `$(…)`, and each recipe of a Makefile with `.ONESHELL` or with a `SHELL` other than `sh`, `bash`, `dash`, `ksh`, `zsh` and the like stay as they are, also if they are longer.

```text
┌─────────────┐
│   Makefile  │
│  (original) │
└──────┬──────┘
       │
       ▼
┌─────────────┐
│  Parse AST  │  ← Lexer + Parser
└──────┬──────┘
       │
       ▼
┌─────────────┐
│   Analyze   │  ← Semantic analysis
│   Issues    │    - Wildcards, shell commands
│             │    - Parallel safety, timestamps
└──────┬──────┘
       │
       ▼
┌─────────────┐
│  Transform  │  ← Purification engine
│     AST     │    - Wrap with $(sort ...)
│             │    - Name race conditions
└──────┬──────┘
       │
       ▼
┌─────────────┐
│  Generate   │  ← Code generation
│  Purified   │
│  Makefile   │
└─────────────┘
```

## Quality Assurance

- Unit tests for each transformation
- 500 random Makefiles, built from the forms that the parser knows: none loses a line, and each line that is taken away is found
- the same with lines split at random lengths

## Next Steps

- [Makefile Security](./security.md) - Detect injection vulnerabilities
- [Makefile Best Practices](./best-practices.md) - Recommended patterns

## Resources

- GNU Make Manual: https://www.gnu.org/software/make/manual/
- Reproducible Builds: https://reproducible-builds.org/
- SOURCE_DATE_EPOCH: https://reproducible-builds.org/specs/source-date-epoch/

---

**Tip**: this pre-commit hook purifies the Makefile, and stops the commit if it is refused:

```bash
#!/bin/sh
# .git/hooks/pre-commit
bashrs make purify --fix Makefile && git add Makefile
```
