# The Rash Book

[Introduction](./introduction.md)

## Getting Started

- [Installation](./getting-started/installation.md)
- [Quick Start](./getting-started/quick-start.md)
- [Your First Purification](./getting-started/first-purification.md)
- [Interactive REPL](./getting-started/repl.md)

## Interactive REPL

- [Tutorial: Your First REPL Session](./repl/tutorial.md)
- [REPL User Guide](./repl/user-guide.md)

## Core Concepts

- [What is Purification?](./concepts/purification.md)
- [Try Purify in a Browser](./concepts/showcase.md)
- [Determinism](./concepts/determinism.md)
- [Idempotency](./concepts/idempotency.md)
- [POSIX Compliance](./concepts/posix.md)

## Shell Script Linting

- [Shell Type Detection](./linting/shell-detection.md)
- [ShellCheck SC1xxx Rules (Source Code Issues)](./linting/shellcheck-sc1.md)
- [Security Rules (SEC001-SEC008)](./linting/security.md)
- [Determinism Rules (DET001-DET003)](./linting/determinism.md)
- [Idempotency Rules (IDEM001-IDEM003)](./linting/idempotency.md)
- [False Positive Testing](./linting/false-positives.md)
- [Writing Custom Rules](./linting/custom-rules.md)

## Rust-to-Shell Transpiler

- [Transpiler Overview](./transpiler/overview.md)
- [Corpus Testing](./transpiler/corpus.md)

## Shell Configuration Management

- [Overview](./config/overview.md)
- [Analyzing Config Files](./config/analyzing.md)
- [Purifying .bashrc and .zshrc](./config/purifying.md)
- [CONFIG-001: PATH Deduplication](./config/rules/config-001.md)
- [CONFIG-002: Quote Variables](./config/rules/config-002.md)
- [CONFIG-003: Consolidate Aliases](./config/rules/config-003.md)

## Makefile Linting

- [Makefile Overview](./makefile/overview.md)
- [Makefile Security](./makefile/security.md)
- [Makefile Best Practices](./makefile/best-practices.md)
- [Makefile Testing](./makefile/testing.md)

## TDD-First Installer Framework

- [Installer Overview](./installer/overview.md)
- [Getting Started](./installer/getting-started.md)
- [Step Types](./installer/step-types.md)
- [Checkpointing](./installer/checkpointing.md)
- [Container Testing](./installer/testing.md)

## Examples

- [Bootstrap Installer](./examples/bootstrap-installer.md)
- [Deployment Script](./examples/deployment-script.md)
- [Configuration Management](./examples/config-management.md)
- [CI/CD Pipeline](./examples/cicd-pipeline.md)
- [Complete Quality Workflow: Real .zshrc](./example_zshrc_workflow.md)

## Advanced Topics

- [AST-Level Transformation](./advanced/ast-transformation.md)
- [Corpus Testing](./advanced/corpus-testing.md)
- [Probar Testing (playbook/mutate/simulate)](./advanced/probar-testing.md)
- [Property Testing](./advanced/property-testing.md)
- [Mutation Testing](./advanced/mutation-testing.md)
- [Performance Optimization](./advanced/performance.md)
- [Shell Safety Classifier](./advanced/shell-safety-classifier.md)
- [ShellSafetyBench Training Pipeline](./advanced/shellsafetybench.md)
- [PMAT Integration](./advanced/pmat-integration.md)
- [Dogfooding (Self-Validation)](./advanced/dogfooding.md)

## Quality Gates (ML-Powered)

- [Quality Gates Overview](./quality/overview.md)
- [SBFL Fault Localization](./quality/sbfl.md)
- [ML Error Classification](./quality/ml-classification.md)
- [Control Flow Analysis](./quality/cfg.md)
- [Rich ASCII Reporting](./quality/rich-reporting.md)

## Reference

- [CLI Commands](./reference/cli.md)
- [DSL Built-in Functions](./reference/dsl-builtins.md)
- [REPL Commands](./reference/repl-commands.md)
- [Configuration](./reference/configuration.md)
- [.bashrsignore File](./reference/ignore-file.md)
- [Allowlist for Contract Builds](./reference/allowlist.md)
- [Exit Codes](./reference/exit-codes.md)
- [Linter Rules Reference](./reference/rules.md)

## Contributing

- [Development Setup](./contributing/setup.md)
- [EXTREME TDD](./contributing/extreme-tdd.md)
- [Toyota Way Principles](./contributing/toyota-way.md)
- [Release Process](./contributing/release.md)
- [Quality Gates: PR and Release](./contributing/gates.md)
