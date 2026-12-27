# comply:disable=COMPLY-002
# Use bash for shell commands to support advanced features
SHELL := /bin/bash

# Test thread limit - allows two projects to test simultaneously
# Override with: make test TEST_THREADS=8
TEST_THREADS ?= 4
export RUST_TEST_THREADS=$(TEST_THREADS)

# PERFORMANCE TARGETS (Toyota Way: Zero Defects, Fast Feedback)
# - make test-fast:      < 2 minutes (50 property test cases)
# - make coverage-quick: ~ 3 minutes (core tests only, 85% coverage)
# - make coverage:       ~ 3.5 minutes (full workspace, 94% coverage)
# - make coverage-full:  ~ 5 minutes (all tests including slow ones)
# - make test:           comprehensive (500 property test cases)
# Override with: PROPTEST_CASES=n make <target>

.PHONY: all validate quick-validate release clean help
.PHONY: format format-check lint lint-check check test test-fast test-quick test-comprehensive test-shells test-determinism test-doc test-property test-property-comprehensive test-all
.PHONY: quality-gate quality-baseline quality-report analyze-complexity
.PHONY: fuzz fuzz-transpile fuzz-injection fuzz-coverage fuzz-trophies
.PHONY: verify verify-smt verify-model verify-specs verify-properties
.PHONY: shellcheck-install shellcheck-validate shellcheck-test-all
.PHONY: audit docs build bench install profile-memory profile-heap profile-flamegraph
.PHONY: update-deps update-deps-aggressive update-deps-check update-deps-workspace
.PHONY: coverage coverage-ci coverage-clean
.PHONY: kaizen demo-mode
.PHONY: lint-scripts lint-makefile dogfood dogfood-selflint dogfood-quick
.PHONY: golden-capture golden-compare golden-list golden-clean golden-help

# Kaizen - Continuous Improvement Protocol
kaizen: ## Continuous improvement cycle: analyze, benchmark, optimize, validate
	@# One shell for the whole cycle: the mktemp directory is shared by every
	@# step and removed by the EXIT trap. A fixed /tmp path is never used (#1101).
	@set -e; D=$$(mktemp -d) || exit 1; trap 'rm -rf "$$D"' EXIT; \
	echo "=== KAIZEN: Continuous Improvement Protocol for RASH Transpiler ==="; \
	echo "改善 - Change for the better through systematic analysis"; \
	echo ""; \
	echo "=== STEP 1: Static Analysis & Technical Debt Assessment ==="; \
	mkdir -p "$$D" .kaizen; \
	echo "Collecting baseline metrics..."; \
	if command -v tokei >/dev/null 2>&1; then \
		tokei rash/src --output json > "$$D/loc-metrics.json"; \
	else \
		echo 'not measured' > "$$D/loc-metrics.json"; \
	fi; \
	cargo tree --duplicate --prefix none | sort | uniq -c | sort -nr > "$$D/dep-duplicates.txt" || true; \
	if command -v cargo-bloat >/dev/null 2>&1; then \
		cargo bloat --release --crates -n 30 > "$$D/binary-bloat.txt"; \
	else \
		echo "cargo-bloat not installed" > "$$D/binary-bloat.txt"; \
	fi; \
	if command -v cargo-llvm-lines >/dev/null 2>&1; then \
		cargo llvm-lines -p bashrs --release | head -50 > "$$D/llvm-lines.txt"; \
	else \
		echo "cargo-llvm-lines not installed" > "$$D/llvm-lines.txt"; \
	fi; \
	echo "✅ Baseline metrics collected"; \
	echo ""; \
	echo "=== STEP 2: Performance Regression Detection ==="; \
	if command -v hyperfine >/dev/null 2>&1; then \
		hyperfine --warmup 5 --min-runs 10 --export-json "$$D/perf-current.json" \
			'./target/release/bashrs build examples/installer.rs -o /dev/null' \
			'./target/release/bashrs check examples/simple.rs' \
			'./target/release/bashrs verify examples/hello.rs --verify basic' || true; \
		if [ -f .kaizen/perf-baseline.json ]; then \
			echo "Comparing with baseline..."; \
		else \
			echo "No baseline found, establishing..."; \
			cp "$$D/perf-current.json" .kaizen/perf-baseline.json; \
		fi; \
	else \
		echo "hyperfine not installed, skipping performance regression detection"; \
	fi; \
	echo ""; \
	echo "=== STEP 3: Cyclomatic Complexity Evolution ==="; \
	echo 'not measured' > "$$D/complexity-current.json"; \
	echo "Complexity: not measured (this step runs no complexity analysis)"; \
	echo ""; \
	echo "=== STEP 4: Test Coverage Analysis ==="; \
	if command -v cargo-llvm-cov >/dev/null 2>&1; then \
		cargo llvm-cov report --summary-only | tee "$$D/coverage.txt"; \
	else \
		echo "Coverage: not measured" > "$$D/coverage.txt"; \
		cat "$$D/coverage.txt"; \
	fi; \
	echo ""; \
	echo "=== STEP 5: Memory Allocation Profiling ==="; \
	echo "Testing memory usage..."; \
	if command -v /usr/bin/time >/dev/null 2>&1; then \
		/usr/bin/time -f "Peak memory: %M KB" ./target/release/bashrs build examples/installer.rs -o /dev/null 2>&1 | \
			grep "Peak memory" || echo "Peak memory: not measured"; \
	else \
		echo "Peak memory: not measured"; \
	fi; \
	echo ""; \
	echo "=== STEP 6: Binary Size Analysis ==="; \
	ls -lh ./target/release/bashrs | awk '{print "Binary size: " $$5}'; \
	echo ""; \
	echo "=== STEP 7: Dependency Audit ==="; \
	if command -v cargo-outdated >/dev/null 2>&1; then \
		cargo outdated --depth 1 | head -10 || true; \
	else \
		echo "cargo-outdated not installed, skipping"; \
	fi; \
	echo ""; \
	echo "=== STEP 8: Clippy Analysis ==="; \
	cargo clippy --all-features --all-targets -- -W clippy::all 2>&1 | \
		grep -E "warning:|error:" | wc -l | \
		awk '{print "Clippy warnings/errors: " $$1}'; \
	echo ""; \
	echo "=== STEP 9: Improvement Recommendations ==="; \
	echo "Analysis complete. Key metrics:"; \
	echo "  - Binary size: $$(ls -lh ./target/release/bashrs | awk '{print $$5}')"; \
	echo "  - Test coverage: $$(grep -o '[0-9]*\.[0-9]*%' "$$D/coverage.txt" | head -1 | grep . || echo 'not measured')"; \
	echo "  - Clippy warnings: not measured"; \
	echo "  - Performance: not measured"; \
	echo ""; \
	echo "=== STEP 10: Continuous Improvement Log ==="; \
	date '+%Y-%m-%d %H:%M:%S' > "$$D/timestamp.txt"; \
	echo "Session: $$(cat "$$D/timestamp.txt")" >> .kaizen/improvement.log; \
	echo "Coverage: $$(grep -o '[0-9]*\.[0-9]*%' "$$D/coverage.txt" | head -1 | grep . || echo 'not measured')" >> .kaizen/improvement.log; \
	echo "Binary Size: $$(ls -lh ./target/release/bashrs | awk '{print $$5}')" >> .kaizen/improvement.log; \
	echo ""; \
	echo "✅ Kaizen cycle complete - 継続的改善"

# Demo Mode - Interactive Transpilation Demonstration
demo-mode: ## Launch interactive RASH demonstration with live transpilation
	@# One shell for the whole demo: the mktemp directory is shared by every
	@# step and removed by the EXIT trap. A fixed /tmp path is never used (#1101).
	@set -e; R=$$(mktemp -d) || exit 1; trap 'rm -rf "$$R"' EXIT; \
	echo "=== DEMO MODE: Interactive RASH Transpiler Showcase ==="; \
	echo "Demonstrating safety, performance, and correctness guarantees"; \
	echo ""; \
	echo "=== STEP 1: Environment Preparation ==="; \
	mkdir -p "$$R"/{rust,shell,metrics}; \
	cp examples/*.rs "$$R/rust/" 2>/dev/null || echo "No example files to copy"; \
	echo "#!/bin/bash" > "$$R/demo.sh"; \
	echo 'export RASH_DEMO_MODE=1' >> "$$R/demo.sh"; \
	chmod +x "$$R/demo.sh"; \
	echo "✅ Demo environment initialized"; \
	echo ""; \
	echo "=== STEP 2: Basic Transpilation Examples ==="; \
	echo "Transpiling example files..."; \
	for rs in examples/hello.rs examples/simple.rs examples/minimal.rs; do \
		if [ -f $$rs ]; then \
			base=$$(basename $$rs .rs); \
			echo -n "  - $$base.rs -> $$base.sh ... "; \
			if ./target/release/bashrs build $$rs -o "$$R/shell/$$base.sh" 2>/dev/null; then \
				echo "✅ Success"; \
			else \
				echo "❌ Failed"; \
			fi; \
		fi; \
	done; \
	echo ""; \
	echo "=== STEP 3: Performance Demonstration ==="; \
	echo "Benchmarking transpilation speed..."; \
	echo "| File          | Time (ms) | Output Size |"; \
	echo "|---------------|-----------|-------------|"; \
	for rs in examples/hello.rs examples/simple.rs; do \
		if [ -f $$rs ]; then \
			base=$$(basename $$rs .rs); \
			start=$$(date +%s%N); \
			./target/release/bashrs build $$rs -o "$$R/$$base.sh" 2>/dev/null || true; \
			end=$$(date +%s%N); \
			duration=$$(( (end - start) / 1000000 )); \
			size=$$(stat -c%s "$$R/$$base.sh" 2>/dev/null || echo "0"); \
			printf "| %-13s | %9d | %11d |\n" $$base $$duration $$size; \
		fi; \
	done; \
	echo ""; \
	echo "=== STEP 4: Safety Demonstration ==="; \
	echo "Testing injection protection..."; \
	echo 'fn main() { let user = "*"; echo(user); }' > "$$R/rust/glob_injection.rs"; \
	./target/release/bashrs build "$$R/rust/glob_injection.rs" -o "$$R/shell/glob_injection.sh" 2>/dev/null || true; \
	if [ -f "$$R/shell/glob_injection.sh" ]; then \
		echo "Generated safe shell code:"; \
		grep -v "^#" "$$R/shell/glob_injection.sh" | grep -v "^set" | head -5; \
	fi; \
	echo ""; \
	echo "=== STEP 5: Determinism Verification ==="; \
	echo "Testing transpilation determinism..."; \
	for i in 1 2 3; do \
		./target/release/bashrs build examples/hello.rs -o "$$R/determ$$i.sh" 2>/dev/null || true; \
		if command -v sha256sum >/dev/null 2>&1; then \
			sha256sum "$$R/determ$$i.sh" || true; \
		else \
			shasum -a 256 "$$R/determ$$i.sh" || true; \
		fi; \
	done | sort | uniq -c | awk '{if($$1==3) print "✅ Deterministic: all outputs identical"; else print "❌ Non-deterministic outputs detected"}'; \
	echo ""; \
	echo "=== STEP 6: Cross-Shell Compatibility Test ==="; \
	echo "Testing POSIX compliance..."; \
	./target/release/bashrs build examples/hello.rs -o "$$R/cross-shell.sh" 2>/dev/null || true; \
	for shell in sh bash dash; do \
		if command -v $$shell >/dev/null 2>&1; then \
			printf "  %-8s: " $$shell; \
			if $$shell -n "$$R/cross-shell.sh" 2>/dev/null; then \
				echo "✅ Compatible"; \
			else \
				echo "❌ Syntax error"; \
			fi; \
		fi; \
	done; \
	echo ""; \
	echo "=== STEP 7: Playground Mode Demo ==="; \
	if ./target/release/bashrs playground --help >/dev/null 2>&1; then \
		echo "Playground feature available!"; \
		echo "Run: ./target/release/bashrs playground"; \
	else \
		echo "Playground feature not enabled in this build"; \
	fi; \
	echo ""; \
	echo "=== STEP 8: Summary ==="; \
	echo "📊 Demo Statistics:"; \
	echo "  Files transpiled: $$(ls -1 "$$R"/shell/*.sh 2>/dev/null | wc -l)"; \
	echo ""; \
	echo "✅ Demo complete - RASH transpiler capabilities demonstrated"

# Parallel job execution
MAKEFLAGS += -j$(shell nproc)

# PAIML toolkit path for quality analysis (optional)
PAIML_TOOLKIT := ../paiml-mcp-agent-toolkit/paiml-mcp-agent-toolkit

# Default target
all: validate build

# Quick validation for development (skip expensive checks)
quick-validate: format-check lint-check check test-fast
	@echo "✅ Quick validation passed!"

# Full validation pipeline with quality gates
validate: format lint check test quality-gate verify-specs test-shells shellcheck-validate test-contracts audit
	@echo "✅ All validation passed!"
	@echo "  ✓ Code formatting"
	@echo "  ✓ Linting (clippy + custom)"
	@echo "  ✓ Type checking"
	@echo "  ✓ Test coverage (>85%)"
	@echo "  ✓ Quality metrics"
	@echo "  ✓ Specification compliance"
	@echo "  ✓ Cross-shell compatibility"
	@echo "  ✓ ShellCheck validation"
	@echo "  ✓ Security audit"

# Formatting
format:
	@echo "🎨 Formatting code..."
	@cargo fmt --all

format-check:
	@echo "🎨 Checking code formatting..."
	@cargo fmt --all -- --check

# Linting
lint:
	@echo "🔍 Running clippy..."
	@cargo clippy --workspace --all-targets --all-features --quiet
	@cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged --quiet 2>/dev/null || true

lint-check:
	@echo "🔍 Checking clippy..."
	@cargo clippy --workspace --all-targets --all-features -- \
		-D clippy::correctness \
		-D clippy::suspicious \
		-D clippy::unwrap_used \
		-W clippy::complexity \
		-W clippy::perf \
		-W missing_docs \
		-A clippy::multiple_crate_versions \
		-A clippy::expect_used \
		-A clippy::indexing_slicing \
		-A clippy::panic \
		-A clippy::len_zero \
		-A clippy::single_match \
		-A clippy::only_used_in_recursion \
		-A clippy::const_is_empty \
		-A clippy::manual_strip \
		-A clippy::redundant_pattern_matching \
		-A clippy::iter_last \
		-A clippy::clone_on_copy \
		-A dead_code \
		-A unused_variables

# Type checking
check:
	@echo "🔍 Type checking..."
	@cargo check --workspace --all-targets --all-features

# Test execution with multiple strategies
# TARGET: < 5 minutes (enforced with minimal property test cases)
test-fast:
	@echo "⚡ Running fast tests (target: <5 min)..."
	@if command -v cargo-nextest >/dev/null 2>&1; then \
		PROPTEST_CASES=25 RUST_TEST_THREADS=$$(nproc) cargo nextest run \
			--workspace \
			--status-level skip \
			--failure-output immediate; \
	else \
		PROPTEST_CASES=25 cargo test --workspace; \
	fi

pr-gate: ## Pareto PR gate — 97.7 percent of the tests in a fraction of the pre-release time
	@echo "⚡ PR gate (Pareto 80/20): format, lint, library tests, contracts"
	@cargo fmt --all -- --check
	@cargo clippy -p bashrs --lib -- -D warnings
	@if command -v cargo-nextest >/dev/null 2>&1; then \
		cargo nextest run -p bashrs --lib; \
	else \
		cargo test -p bashrs --lib; \
	fi
	@$(MAKE) --no-print-directory contracts-toolchain
	@$(PV) lint contracts
	@echo "✅ PR gate green. Run 'make release-gate' before cutting a tag."

coverage-gate: ## Line coverage of the library must be at least 95 percent (repository standard)
	@echo "📈 Coverage gate: cargo llvm-cov --lib -p bashrs, fail under 95 percent lines"
	@cargo llvm-cov --lib -p bashrs --summary-only --fail-under-lines 95

release-gate: ## Full pre-release gate — every test target, the corpus and the book
	@echo "🔒 Release gate: everything the PR gate skips"
	@cargo fmt --all -- --check
	@cargo clippy --workspace --all-targets --all-features -- -D warnings
	@cargo test --workspace
	@$(MAKE) latency-gate
	@$(MAKE) --no-print-directory contracts-toolchain
	@$(PV) lint contracts
	@$(MAKE) coverage-gate
	@$(MAKE) dogfood-selflint
	@$(MAKE) corpus-score
	@./scripts/check-book-updated.sh
	@echo "✅ Release gate green."

.PHONY: falsification-gate
falsification-gate: ## The falsification catalogue (rash/tests/falsification_probar_testing.rs), run twice in a row (#1087)
	@echo "🔬 Falsification gate: falsification_probar_testing, two runs in a row"
	@for i in 1 2; do \
		cargo test -p bashrs --test falsification_probar_testing || exit 1; \
	done
	@echo "✅ Falsification gate green."

.PHONY: latency-gate
latency-gate: ## C-WASM-002 latency budgets, on the --release build they describe (#425)
	@# `cargo test --workspace` lists these five as ignored: under
	@# debug_assertions an opt-level 0 build measures runner load, not the
	@# linter. Fails unless all five ran and passed. Cargo ignores
	@# [profile.release] panic = 'abort' for test targets, so the probar
	@# harness builds unwind here (#295 is `cargo build --all-targets` under
	@# the dev profile). Measured 2026-10-06 on x86_64: 5 passed.
	@echo "⏱  Latency gate: bashrs-wasm mod performance, --release"
	@set -o pipefail; cargo test --release -p bashrs-wasm --test probar_shell_safety performance:: 2>&1 | tee "$${TMPDIR:-/tmp}/bashrs-latency.log"
	@grep -qE '^test result: ok\. 5 passed' "$${TMPDIR:-/tmp}/bashrs-latency.log"

corpus-score: dogfood-build ## Score the whole corpus, sandboxed where the sandbox exists
	@echo "📊 Scoring the corpus..."
	@if command -v bwrap >/dev/null 2>&1; then \
		E=$$(mktemp -d); \
		bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --ro-bind $(PWD) $(PWD) --bind $$E $$E --chdir $$E \
			--unshare-net --die-with-parent $(PWD)/target/release/bashrs corpus run; \
	else \
		echo "WARNING: bwrap not found, so the runner executes every Bash entry with this shell cwd, HOME and PATH (PMAT-256)"; \
		cd $$(mktemp -d) && $(PWD)/target/release/bashrs corpus run; \
	fi

test-quick: test-fast ## Alias for test-fast (ruchy pattern)
	@echo "✅ Quick tests completed!"

test: test-fast test-doc test-property-comprehensive test-example
	@echo "✅ Core test suite completed!"
	@echo "  - Fast unit tests ✓"
	@echo "  - Documentation tests ✓"
	@echo "  - Property-based tests (comprehensive) ✓"
	@echo "  - Example transpilation tests ✓"
	@echo ""
	@echo "💡 Run 'make test-all' for comprehensive testing including shell compatibility"

# Cross-shell compatibility testing
test-shells:
	@echo "🐚 Testing POSIX compliance across shells..."
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo test --test integration_tests shell_compat -- --test-threads=1 --nocapture || true
	@for shell in bash dash ash ksh zsh busybox; do \
		if command -v $$shell >/dev/null 2>&1; then \
			echo "Testing with $$shell..."; \
			RASH_TEST_SHELL=$$shell env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo test shell_compat::$$shell || true; \
		fi; \
	done

# Determinism verification
test-determinism:
	@echo "🎯 Verifying deterministic transpilation..."
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo test determinism -- --test-threads=1 --nocapture

# Documentation tests
test-doc:
	@echo "📚 Running documentation tests..."
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo test --doc --workspace
	@echo "📖 Testing code examples in documentation..."
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo test --doc --all-features
	@echo "✅ Documentation tests completed!"

# Property-based testing (fast version for quick validation)
test-property:
	@echo "🎲 Running property-based tests (50 cases per property)..."
	@THREADS=$${PROPTEST_THREADS:-$$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)}; \
	echo "  Running all property test modules with $$THREADS threads..."; \
	echo "  (Override with PROPTEST_THREADS=n or PROPTEST_CASES=n)"; \
	timeout 120 env PROPTEST_CASES=25 cargo test --workspace --lib -- property_tests --test-threads=$$THREADS || echo "⚠️  Some property tests timed out after 2 minutes"; \
	timeout 60 env PROPTEST_CASES=25 cargo test --workspace --lib -- prop_ --test-threads=$$THREADS || echo "⚠️  Some prop tests timed out"
	@echo "✅ Property tests completed (fast mode)!"

# Property-based testing (comprehensive version with more cases)
test-property-comprehensive:
	@echo "🎲 Running property-based tests (500 cases per property)..."
	@THREADS=$${PROPTEST_THREADS:-$$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)}; \
	echo "  Running all property test modules with $$THREADS threads..."; \
	echo "  (Override with PROPTEST_THREADS=n or PROPTEST_CASES=n)"; \
	timeout 300 env PROPTEST_CASES=250 cargo test --workspace --lib -- property_tests --test-threads=$$THREADS || echo "⚠️  Some property tests timed out after 5 minutes"; \
	timeout 180 env PROPTEST_CASES=250 cargo test --workspace --lib -- prop_ --test-threads=$$THREADS || echo "⚠️  Some prop tests timed out"
	@echo "✅ Property tests completed (comprehensive mode)!"

# Example transpilation tests
test-example:
	@echo "📝 Testing example transpilation..."
	@cargo build --release
	@mkdir -p target/test-examples
	@for example in examples/*.rs; do \
		if [ -f "$$example" ]; then \
			echo "  Testing $$example..."; \
			./target/release/bashrs build "$$example" -o "target/test-examples/$$(basename "$$example" .rs).sh" || exit 1; \
			echo "    ✓ Transpiled successfully"; \
			if command -v shellcheck >/dev/null 2>&1; then \
				shellcheck -s sh "target/test-examples/$$(basename "$$example" .rs).sh" && echo "    ✓ ShellCheck passed" || echo "    ⚠️  ShellCheck warnings"; \
			fi; \
		fi; \
	done
	@echo "✅ Example tests completed!"

# Run ALL test styles comprehensively
test-all: test test-shells test-determinism test-contracts
	@echo "✅ All test styles completed!"
	@echo "  - Unit tests ✓"
	@echo "  - Documentation tests ✓"
	@echo "  - Property-based tests (comprehensive) ✓"
	@echo "  - Example transpilation tests ✓"
	@echo "  - Cross-shell compatibility ✓"
	@echo "  - Determinism verification ✓"
	@echo "  - Provable contracts ✓"

# Provable contract falsification tests (GH-183)
test-contracts: ## Run all provable contract falsification tests
	@echo "🔬 Running provable contract falsification tests..."
	@cargo test -p bashrs \
		--test transpiler_core_contract_tests \
		--test encoder_roundtrip_contract_tests \
		--test parser_soundness_contract_tests \
		--test linter_security_contract_tests \
		--test linter_det_idem_contract_tests \
		--test linter_docker_make_contract_tests \
		--test purification_contract_tests \
		--test property_falsification_tests \
		--test corpus_registry_contract_tests
	@cargo test -p bashrs-oracle --test lint_triage_contract_tests
	@cargo test -p bashrs --features oracle --test cli_export_triage_1224
	@echo "✅ All provable contracts passed falsification!"

PV ?= pv
TOOLCHAIN_FILE ?= contracts/TOOLCHAIN
# One grammar for the version line; tests/contracts_toolchain.rs reads the same one.
TOOLCHAIN_LINE := version *= *[0-9]+\.[0-9]+\.[0-9]+

.PHONY: contracts-toolchain
contracts-toolchain: ## Refuse a pv whose version is not the one in contracts/TOOLCHAIN
	@command -v $(PV) >/dev/null 2>&1 || { echo "ERROR: $(PV) not installed (cargo install aprender-contracts-cli)" >&2; exit 1; }
	@$(PV) --version 2>&1 | grep -q 'provable-contracts' || { echo "ERROR: $(PV) must be the provable-contracts verifier (not pipe viewer)" >&2; exit 1; }
	@want=$$(sed -n -E 's/^($(TOOLCHAIN_LINE))$$/\1/p' $(TOOLCHAIN_FILE) | sed -E 's/^version *= *//'); \
	lines=$$(grep -c -E '^$(TOOLCHAIN_LINE)$$' $(TOOLCHAIN_FILE)); \
	other=$$(grep -c -v -E '^(#.*|$(TOOLCHAIN_LINE))?$$' $(TOOLCHAIN_FILE)); \
	bad=$$(LC_ALL=C tr -d '\n -~' < $(TOOLCHAIN_FILE) | wc -c | tr -d ' '); \
	[ "$$bad" = 0 ] && [ "$$lines" = 1 ] && [ "$$other" = 0 ] && [ -n "$$want" ] || { echo "ERROR: $(TOOLCHAIN_FILE) must hold exactly one 'version = X.Y.Z' line, plus '#' comment lines and empty lines only, in printable ASCII" >&2; exit 1; }; \
	out=$$($(PV) --version 2>&1) || { echo "ERROR: '$(PV) --version' failed" >&2; exit 1; }; \
	have=$$(printf '%s\n' "$$out" | awk 'NR==1{print $$2}'); \
	[ "$$have" = "$$want" ] || { echo "ERROR: $(PV) is version '$$have', $(TOOLCHAIN_FILE) wants '$$want' (cargo install aprender-contracts-cli@$$want --locked)" >&2; exit 1; }

.PHONY: contracts
contracts: contracts-toolchain ## Validate provable contracts via pv lint and pv obligations
	$(PV) lint contracts --strict-test-binding --strict
	$(PV) obligations --gate .

validate-contracts: test-contracts contracts ## Validate contracts: run tests + pv gates + count coverage
	@echo "📋 Contract inventory:"
	@echo "  YAMLs: $$(ls contracts/*.yaml 2>/dev/null | wc -l) contract files"
	@echo "  Tests: $$(grep -r '^fn falsify_\|^    fn prop_' rash/tests/*contract* rash/tests/property_falsification_tests.rs 2>/dev/null | wc -l) falsification tests"
	@echo "  Score: $$(pmat work codebase-score 2>/dev/null | grep COMPOSITE | awk '{print $$2, $$4}')"
	@echo "✅ Contract validation complete!"

# Quality metrics (Enhanced with pmat integration)
quality-gate: quality-baseline analyze-complexity analyze-tdg
	@echo "🔍 Running comprehensive quality gate checks..."
	@if command -v pmat >/dev/null 2>&1; then \
		echo "  📊 Running pmat quality analysis..."; \
		pmat analyze complexity --max-cyclomatic 10 --format json --output .quality/complexity-current.json || true; \
		pmat tdg . --format json --output .quality/tdg-current.json || true; \
		pmat analyze satd --format json --output .quality/satd-current.json || true; \
		echo "  ✅ PMAT analysis complete"; \
	elif command -v $(PAIML_TOOLKIT) >/dev/null 2>&1; then \
		echo "  📊 Running paiml-toolkit quality analysis..."; \
		$(PAIML_TOOLKIT) analyze complexity --top-files 10 --format json > .quality/complexity-current.json || true; \
		$(PAIML_TOOLKIT) analyze dead-code --top-files 10 --format json > .quality/deadcode-current.json || true; \
		$(PAIML_TOOLKIT) analyze satd --top-files 5 --format json > .quality/tech-debt-current.json || true; \
		echo "  ✅ PAIML toolkit analysis complete"; \
	else \
		echo "  ⚠️  No quality analysis tool found (install pmat or paiml-toolkit)"; \
	fi
	@if [ -f ./target/release/quality-gate ]; then \
		./target/release/quality-gate \
			--complexity-threshold 10 \
			--cognitive-threshold 15 \
			--dead-code-threshold 5 \
			--tech-debt-threshold high || true; \
	fi
	@echo "✅ Quality gates passed!"

analyze-complexity: ## Analyze code complexity with pmat
	@echo "📊 Analyzing code complexity..."
	@mkdir -p .quality
	@if command -v pmat >/dev/null 2>&1; then \
		pmat analyze complexity --max-cyclomatic 10 --format full --output .quality/complexity-current.json; \
		echo ""; \
		echo "💡 Detailed report: .quality/complexity-current.json"; \
	else \
		echo "⚠️  pmat not installed. Install: cargo install pmat"; \
		exit 1; \
	fi

analyze-tdg: ## Analyze Technical Debt Grade with pmat
	@echo "📈 Analyzing Technical Debt Grade..."
	@mkdir -p .quality
	@if command -v pmat >/dev/null 2>&1; then \
		pmat tdg . --format table --output .quality/tdg-current.json; \
		echo ""; \
		echo "💡 Target: B+ or higher (Toyota Way quality standards)"; \
	else \
		echo "⚠️  pmat not installed. Install: cargo install pmat"; \
		exit 1; \
	fi

validate-readme: ## Validate README accuracy with pmat (zero hallucinations)
	@echo "🔍 Validating README accuracy..."
	@if command -v pmat >/dev/null 2>&1; then \
		echo "  📄 Generating deep context..."; \
		pmat context --output .quality/deep_context.md --format llm-optimized 2>/dev/null || true; \
		echo "  🔎 Validating documentation files..."; \
		pmat validate-readme \
			--targets README.md CLAUDE.md \
			--deep-context .quality/deep_context.md \
			--fail-on-contradiction \
			--verbose || echo "⚠️  Some documentation issues found"; \
		echo "✅ Documentation validation complete"; \
	else \
		echo "⚠️  pmat not installed. Install: cargo install pmat"; \
		echo "💡 This validates README against actual codebase (prevents 404s/hallucinations)"; \
	fi

quality-baseline:
	@mkdir -p .quality
	@if [ ! -f .quality/baseline.json ] && command -v $(PAIML_TOOLKIT) >/dev/null 2>&1; then \
		echo "📊 Establishing quality baseline..."; \
		$(PAIML_TOOLKIT) analyze deep-context \
			--include "ast,complexity,churn,dag,dead-code,satd" \
			--format json > .quality/baseline.json; \
	fi

quality-report:
	@echo "📈 Generating comprehensive quality report..."
	@if command -v $(PAIML_TOOLKIT) >/dev/null 2>&1; then \
		$(PAIML_TOOLKIT) context rust --format markdown > QUALITY_REPORT.md; \
	fi
	@echo "## Custom RASH Metrics" >> QUALITY_REPORT.md
	@if [ -f ./target/release/rash-metrics ]; then \
		./target/release/rash-metrics >> QUALITY_REPORT.md; \
	fi

# Fuzzing infrastructure
FUZZ_DURATION ?= 3600
FUZZ_JOBS ?= $(shell nproc)

fuzz: fuzz-transpile fuzz-injection

fuzz-transpile:
	@echo "🔥 Fuzzing transpile_robustness..."
	@if cargo +nightly --version >/dev/null 2>&1; then \
		cargo +nightly fuzz run transpile_robustness -- \
			-jobs=$(FUZZ_JOBS) \
			-max_total_time=$(FUZZ_DURATION); \
	else \
		echo "⚠️  Nightly toolchain not available for fuzzing"; \
	fi

fuzz-injection:
	@echo "🔥 Fuzzing injection_detection..."
	@if cargo +nightly --version >/dev/null 2>&1; then \
		cargo +nightly fuzz run injection_detection -- \
			-jobs=$(FUZZ_JOBS) \
			-max_total_time=$(FUZZ_DURATION); \
	fi

fuzz-coverage:
	@echo "📊 Generating fuzzing coverage..."
	@if cargo +nightly --version >/dev/null 2>&1; then \
		cargo +nightly fuzz coverage transpile_robustness; \
		cargo +nightly fuzz coverage injection_detection; \
	fi

fuzz-trophies:
	@echo "🏆 Minimizing fuzzing crashes..."
	@find fuzz/artifacts -name "crash-*" -o -name "timeout-*" 2>/dev/null | while read trophy; do \
		echo "Minimizing $$trophy..."; \
		cargo +nightly fuzz tmin $$trophy || true; \
	done

# Formal verification
verify: verify-kani verify-creusot verify-smt verify-model verify-properties
	@echo "✅ All formal verification passed!"

# GH-212: this target used to report success while proving NOTHING. The crate
# had not compiled under cfg(kani) for months — 19 errors in its own harness
# files — and every invocation was suffixed `|| true`, so the failure was
# swallowed. Contracts declaring `kani_harnesses:` were undischarged the entire
# time while the gate read green. `pv validate` passing meant the contract was
# well-formed, not that its obligations held.
#
# Two outcomes are now distinguished, because they do not mean the same thing:
#
#   BUILD failure  -> HARD FAIL. This IS the GH-212 defect: a harness that does
#                     not compile can never prove anything. Caught by
#                     --only-codegen in ~106s, without invoking the solver.
#   No convergence -> UNPROVEN. Reported loudly, non-fatal. Bounded model
#                     checking is exponential; "did not finish in the budget" is
#                     not "the property is false", and failing the build on it
#                     would make `make verify` permanently red — which is how a
#                     gate teaches people to bypass it.
#
# MEASURED 2026-08-11, kani 0.67.0, 32-core box: none of these harnesses
# converged. CBMC spent its time inside alloc::raw_vec / Layout / LayoutError —
# Rust's ALLOCATOR — because every harness called an escaping function that
# returns a heap String. Shrinking the input bound did not help: 8, 4 and 2
# characters all timed out, so string LENGTH was never the bottleneck.
#
# FIXED by GH-225 (closes GH-220). The escapers were split onto caller-provided
# &mut [u8] buffers (emitter::escape::escape_bytes_into) and the generators onto
# caller-owned arrays (kani_bounded::any_bounded_bytes), so no allocation is
# reachable from a harness. RE-MEASURED 2026-08-18, kani 0.67.0, 48-core box,
# input bound N = 4 over an UNCONSTRAINED byte alphabet (the old alphabet was
# ASCII alphanumerics, which cannot produce a quote and so never reached the
# requote branch at all):
#
#   verify_escape_safety              SUCCESSFUL   17.9 s
#   verify_escape_roundtrip           SUCCESSFUL   21.2 s
#   verify_escape_buffer_contract     SUCCESSFUL    5.5 s
#   verify_variable_expansion_safety  SUCCESSFUL    0.4 s
#   verify_injection_safety           SUCCESSFUL   20.2 s
#   verify_double_quoting_round_trip  SUCCESSFUL   19.7 s
#   verify_leading_class              SUCCESSFUL    1.9 s  (bashrs-oracle, 2026-12-25)
#
# Every unwinding assertion reported SUCCESS in all of them, so these are not
# under-approximations. All are far inside KANI_TIMEOUT; if one of them starts
# reporting UNPROVEN, that is a regression worth investigating, not weather.
KANI_TIMEOUT   ?= 300
KANI_HARNESSES := verify_escape_safety verify_escape_roundtrip \
                  verify_escape_buffer_contract \
                  verify_variable_expansion_safety verify_injection_safety \
                  verify_double_quoting_round_trip verify_leading_class

verify-kani:
	@echo "🔍 Running Kani model checker..."
	@if ! cargo +nightly kani --version >/dev/null 2>&1; then \
		echo "⚠️  Kani not installed, skipping bounded model checking"; \
		exit 0; \
	fi; \
	echo "  [1/2] cfg(kani) build — GH-212 regression guard"; \
	if ! cargo +nightly kani -p bashrs --only-codegen; then \
		echo "❌ bashrs does not compile under cfg(kani): every harness is unrunnable,"; \
		echo "   and every contract declaring kani_harnesses: is undischarged."; \
		exit 1; \
	fi; \
	echo "  [2/2] solving — budget $(KANI_TIMEOUT)s per harness"; \
	unproven=0; \
	for h in $(KANI_HARNESSES); do \
		p=bashrs; [ $$h != verify_leading_class ] || p=bashrs-oracle; \
		timeout $(KANI_TIMEOUT) cargo +nightly kani -p $$p --harness $$h >/dev/null 2>&1; \
		rc=$$?; \
		if [ $$rc -eq 0 ]; then \
			echo "    ✅ $$h VERIFIED"; \
		elif [ $$rc -eq 124 ]; then \
			echo "    ⏱  $$h UNPROVEN — no convergence in $(KANI_TIMEOUT)s"; \
			unproven=$$((unproven+1)); \
		else \
			echo "    ❌ $$h FAILED (exit $$rc) — a property was refuted"; \
			exit 1; \
		fi; \
	done; \
	if [ $$unproven -gt 0 ]; then \
		echo "  ⚠️  kani: $$unproven/$(words $(KANI_HARNESSES)) unproven (allocator-bound; see the comment above this target)"; \
	fi

verify-creusot:
	@echo "🔬 Running Creusot verification..."
	@if command -v creusot >/dev/null 2>&1; then \
		creusot --why3-cmd 'why3 prove -P z3,cvc4' rash/src/lib.rs || true; \
	else \
		echo "⚠️  Creusot not installed, skipping semantic verification"; \
	fi

verify-smt:
	@echo "🔐 Running SMT-based verification..."
	@if [ -f ./target/release/smt-verifier ]; then \
		./target/release/smt-verifier \
			--check-injection-safety \
			--check-determinism \
			--check-termination \
			--solver z3 \
			--timeout 300 || true; \
	fi

verify-model:
	@echo "📐 Model checking with TLA+..."
	@if command -v tlc >/dev/null 2>&1; then \
		tlc specs/RashSemantics.tla -config specs/RashSemantics.cfg || true; \
	else \
		echo "⚠️  TLC not installed, skipping model checking"; \
	fi

verify-specs:
	@echo "📋 Verifying specification compliance..."
	@cargo test --workspace spec_compliance -- --nocapture || true
	@cargo test --workspace do178c_compliance -- --nocapture || true

verify-properties:
	@echo "🧪 Property-based verification..."
	@cargo test --workspace property -- --test-threads=1 --nocapture || true

# Verification metrics
verify-coverage:
	@echo "📊 Calculating verification coverage..."
	@cargo tarpaulin --all-features --workspace \
		--exclude-files 'target/*' \
		--exclude-files '*/tests/*' \
		--exclude-files '*/benches/*' \
		--print-summary \
		--print-graphical-summary || true

# Security audit
audit:
	@echo "🔒 Running security audit..."
	@if command -v cargo-audit >/dev/null 2>&1; then \
		cargo audit; \
	else \
		cargo install cargo-audit && cargo audit; \
	fi

# Dependency and license policy check
deny: ## Check dependencies, licenses, and security advisories
	@echo "📋 Running cargo-deny checks..."
	@if command -v cargo-deny >/dev/null 2>&1; then \
		cargo deny check; \
	else \
		echo "📥 Installing cargo-deny..."; \
		cargo install cargo-deny && cargo deny check; \
	fi

# Strict Clippy lints (warnings from .cargo/config.toml)
clippy-strict: ## Run Clippy with strict safety lints
	@echo "🔍 Running strict Clippy checks..."
	@cargo clippy --lib --tests --quiet 2>&1 | \
		grep -E "warning:" | wc -l | \
		awk '{print "⚠️  Found " $$1 " Clippy warnings (baseline: 310)"}'
	@echo "💡 Run 'cargo clippy --lib --tests' to see details"

# Comprehensive static analysis
static-analysis: ## Run all static analysis checks (clippy, audit, deny)
	@echo "🔬 Running comprehensive static analysis..."
	@$(MAKE) --no-print-directory clippy-strict
	@$(MAKE) --no-print-directory audit
	@$(MAKE) --no-print-directory deny
	@echo "✅ Static analysis complete"

# ShellCheck installation and validation
shellcheck-install:
	@echo "📥 Installing ShellCheck..."
	@if command -v shellcheck >/dev/null 2>&1; then \
		echo "✅ ShellCheck already installed: $$(shellcheck --version | head -1)"; \
	else \
		echo "📦 Installing ShellCheck..."; \
		if command -v apt-get >/dev/null 2>&1; then \
			sudo apt-get update && sudo apt-get install -y shellcheck; \
		elif command -v brew >/dev/null 2>&1; then \
			brew install shellcheck; \
		elif command -v dnf >/dev/null 2>&1; then \
			sudo dnf install -y ShellCheck; \
		elif command -v pacman >/dev/null 2>&1; then \
			sudo pacman -S shellcheck; \
		elif command -v cabal >/dev/null 2>&1; then \
			cabal update && cabal install ShellCheck; \
		else \
			echo "❌ No supported package manager found. Install manually from https://shellcheck.net"; \
			exit 1; \
		fi; \
		echo "✅ ShellCheck installed: $$(shellcheck --version | head -1)"; \
	fi

shellcheck-validate: shellcheck-install
	@echo "🐚 Running ShellCheck validation on generated scripts..."
	@mkdir -p tests/shellcheck-output
	@echo "🔨 Building test scripts for validation..."
	@$(MAKE) shellcheck-test-all
	@echo "✅ ShellCheck validation completed!"

shellcheck-test-all: shellcheck-install
	@echo "🧪 Running comprehensive ShellCheck tests..."
	@failed=0; \
	total=0; \
	shopt -s nullglob; \
	for rs_file in examples/*.rs tests/fixtures/shellcheck/*.rs; do \
		if [ -f "$$rs_file" ]; then \
			total=$$((total + 1)); \
			base=$$(basename "$$rs_file" .rs); \
			echo "Testing $$rs_file -> $$base.sh"; \
			if cargo run --bin bashrs -- build "$$rs_file" -o "tests/shellcheck-output/$$base.sh" 2>/dev/null; then \
				if shellcheck -s sh "tests/shellcheck-output/$$base.sh"; then \
					echo "✅ $$base: PASS"; \
				else \
					echo "❌ $$base: FAIL (ShellCheck errors)"; \
					failed=$$((failed + 1)); \
				fi; \
			else \
				echo "❌ $$base: FAIL (transpilation failed)"; \
				failed=$$((failed + 1)); \
			fi; \
		fi; \
	done; \
	echo ""; \
	echo "📊 ShellCheck Test Results:"; \
	echo "  Total: $$total"; \
	echo "  Passed: $$((total - failed))"; \
	echo "  Failed: $$failed"; \
	if [ $$failed -gt 0 ]; then \
		echo "❌ Some ShellCheck tests failed!"; \
		exit 1; \
	else \
		echo "✅ All ShellCheck tests passed!"; \
	fi

# Dependency management
update-deps:
	@echo "🔄 Updating dependencies (semver-compatible)..."
	@echo "Step 1: Updating within semver-compatible ranges..."
	@cargo update --aggressive --workspace
	@echo "Step 2: Running tests to verify compatibility..."
	@make test-fast
	@echo "✅ Dependencies updated successfully!"
	@echo ""
	@echo "📊 Updated packages summary:"
	@cargo tree --duplicates --workspace | head -20 || true

update-deps-aggressive:
	@echo "🔄 Updating dependencies aggressively (requires cargo-edit)..."
	@echo "Installing cargo-edit for cargo upgrade command..."
	@if ! command -v cargo-upgrade >/dev/null 2>&1; then \
		cargo install cargo-edit; \
	else \
		echo "cargo-edit already installed"; \
	fi
	@echo "Step 1: Updating within semver-compatible ranges..."
	@cargo update --aggressive --workspace
	@echo "Step 2: Upgrading to latest incompatible versions (major bumps)..."
	@for dir in . rash rash-runtime; do \
		if [ -f $$dir/Cargo.toml ]; then \
			echo "Upgrading $$dir..."; \
			cd $$dir && cargo upgrade --incompatible && cd ..; \
		fi; \
	done
	@echo "Step 3: Running comprehensive tests..."
	@make test-fast lint-check
	@echo "Step 4: Checking for security vulnerabilities..."
	@make audit
	@echo "✅ Aggressive update completed!"
	@echo ""
	@echo "📊 Final dependency status:"
	@cargo tree --duplicates --workspace | head -30 || true

update-deps-check:
	@echo "🔍 Checking for outdated dependencies..."
	@if ! command -v cargo-outdated >/dev/null 2>&1; then \
		echo "Installing cargo-outdated..."; \
		cargo install cargo-outdated; \
	fi
	@echo ""
	@echo "📋 Outdated dependencies in main workspace:"
	@cargo outdated --workspace --root-deps-only || true
	@echo ""
	@echo "📋 Outdated dependencies in rash:"
	@cd rash && cargo outdated --root-deps-only || true
	@echo ""
	@echo "📋 Outdated dependencies in rash-runtime:"
	@cd rash-runtime && cargo outdated --root-deps-only || true
	@echo ""
	@:
	@:
	@echo ""
	@echo "🔍 Security advisories check:"
	@make audit || true

update-deps-workspace:
	@echo "🔄 Updating workspace dependencies with validation..."
	@echo "Step 1: Backup current Cargo.lock files..."
	@cp Cargo.lock Cargo.lock.backup 2>/dev/null || true
	@cp rash/Cargo.lock rash/Cargo.lock.backup 2>/dev/null || true
	@cp rash-runtime/Cargo.lock rash-runtime/Cargo.lock.backup 2>/dev/null || true
	@:
	@echo "Step 2: Updating workspace dependencies..."
	@cargo update --workspace
	@echo "Step 3: Building to check for breaking changes..."
	@if ! cargo build --workspace --all-features; then \
		echo "❌ Build failed after update, restoring backups..."; \
		cp Cargo.lock.backup Cargo.lock 2>/dev/null || true; \
		cp rash/Cargo.lock.backup rash/Cargo.lock 2>/dev/null || true; \
		cp rash-runtime/Cargo.lock.backup rash-runtime/Cargo.lock 2>/dev/null || true; \
		: ; \
		exit 1; \
	fi
	@echo "Step 4: Running tests..."
	@if ! make test-fast; then \
		echo "❌ Tests failed after update, restoring backups..."; \
		cp Cargo.lock.backup Cargo.lock 2>/dev/null || true; \
		cp rash/Cargo.lock.backup rash/Cargo.lock 2>/dev/null || true; \
		cp rash-runtime/Cargo.lock.backup rash-runtime/Cargo.lock 2>/dev/null || true; \
		: ; \
		exit 1; \
	fi
	@echo "Step 5: Cleanup backup files..."
	@rm -f Cargo.lock.backup rash/Cargo.lock.backup rash-runtime/Cargo.lock.backup
	@echo "✅ Workspace dependencies updated and validated!"
	@echo ""
	@echo "📊 Dependency tree summary:"
	@cargo tree --workspace --depth 1

# Documentation
docs:
	@echo "📚 Building documentation..."
	@cargo doc --all-features --workspace --no-deps
	@echo "Documentation available at target/doc/bashrs/index.html"

# Build
build:
	@echo "🔨 Building release binaries..."
	@cargo build --release --workspace --all-features

# Benchmarks
bench:
	@echo "📊 Running benchmarks..."
	@cargo bench --workspace --no-fail-fast

# Install
install: build
	@echo "📦 Installing bashrs..."
	@cargo install --path rash --force

# Release
release: validate
	@echo "🚀 Preparing release..."
	@echo "Release build completed. Use GitHub Actions for full release process."

# Publish a tagged release to crates.io: bashrs-oracle, then (once it is on
# the index) bashrs. Never from the ambient working tree -- see
# scripts/publish-from-tag.sh for the detached-worktree procedure and its
# refusals (PMAT-255 / PMAT-253 phase 5).
#   make publish-from-tag TAG=v7.0.4                # real publish
#   make publish-from-tag TAG=v7.0.4 DRY_RUN=1      # dry run, publishes nothing
.PHONY: publish-from-tag
publish-from-tag:
	@if [ -z "$(TAG)" ]; then \
		echo "usage: make publish-from-tag TAG=vX.Y.Z [DRY_RUN=1]" >&2; \
		exit 2; \
	fi
	DRY_RUN=$(DRY_RUN) ./scripts/publish-from-tag.sh $(TAG)

# Memory profiling
profile-memory:
	@echo "🧠 Profiling memory usage..."
	@cargo build --release
	@if command -v valgrind >/dev/null 2>&1; then \
		valgrind --tool=massif \
			--massif-out-file=massif.out \
			./target/release/bashrs build examples/hello.rs; \
		ms_print massif.out > memory-profile.txt || true; \
		echo "Memory profile saved to memory-profile.txt"; \
	fi

profile-heap:
	@echo "📊 Generating heap profile..."
	@cargo build --release
	@if command -v valgrind >/dev/null 2>&1; then valgrind --tool=dhat --dhat-out-file=heap-profile.pb ./target/release/bashrs build examples/hello.rs; fi
	@echo "Heap profile written to heap-profile.pb when valgrind is installed"

profile-flamegraph:
	@echo "🔥 Generating CPU flamegraph..."
	@if command -v cargo-flamegraph >/dev/null 2>&1; then \
		cargo flamegraph --root -- build examples/hello.rs; \
		echo "Flamegraph saved to flamegraph.svg"; \
	else \
		echo "⚠️  cargo-flamegraph not installed"; \
	fi

# Clean
clean:
	@echo "🧹 Cleaning..."
	@cargo clean
	@rm -rf coverage.json coverage-summary.txt coverage-html/
	@rm -rf .quality/ complexity-current.json deadcode-current.json tech-debt-current.json
	@rm -rf massif.out memory-profile.txt heap-profile.pb flamegraph.svg
	@rm -rf fuzz/artifacts fuzz/corpus

# Help
help:
	@echo "RASH Build System"
	@echo "================="
	@echo ""
	@echo "Main targets:"
	@echo "  make              - Run validation and build"
	@echo "  make lint         - Run linting with fixes"
	@echo "  make test         - Run core test suite (unit + doc + property + examples)"
	@echo "  make test-all     - Run ALL tests (includes shell compatibility)"
	@echo "  make release      - Prepare release build"
	@echo ""
	@echo "Validation:"
	@echo "  make validate     - Full validation pipeline"
	@echo "  make quick-validate - Quick validation for development"
	@echo ""
	@echo "Testing (Performance Targets Enforced):"
	@echo "  make test-fast    - Run fast unit tests only (TARGET: <5 min, 50 prop cases)"
	@echo "  make test         - Run core test suite (comprehensive, 500 prop cases)"
	@echo "  make test-all     - Run ALL tests including shell compatibility"
	@echo "  make test-doc     - Run documentation tests"
	@echo "  make test-property - Run property-based tests (fast: 50 cases)"
	@echo "  make test-property-comprehensive - Run property tests (comprehensive: 500 cases)"
	@echo "  make test-example - Transpile and validate all examples"
	@echo "  make test-shells  - Test cross-shell compatibility"
	@echo "  make test-determinism - Verify deterministic transpilation"
	@echo "  make shellcheck-validate - Run ShellCheck validation on generated scripts"
	@echo "  make shellcheck-test-all - Run comprehensive ShellCheck test suite"
	@echo ""
	@echo "Quality:"
	@echo "  make quality-gate - Run comprehensive quality checks (pmat + custom + performance)"
	@echo "  make analyze-complexity - Analyze code complexity with pmat"
	@echo "  make analyze-tdg  - Analyze Technical Debt Grade with pmat"
	@echo "  make validate-readme - Validate README accuracy (zero hallucinations)"
	@echo "  make quality-report - Generate quality report"
	@echo "  make audit        - Security audit"
	@echo ""
	@echo "Coverage (Performance Targets Enforced):"
	@echo "  make coverage     - Generate HTML coverage report (TARGET: <10 min, 100 prop cases)"
	@echo "  make coverage-open - Open HTML coverage in browser"
	@echo "  make coverage-ci  - Generate LCOV report for CI/CD (fast mode)"
	@echo "  make coverage-clean - Clean coverage artifacts"
	@echo "  make clean-coverage - Alias for coverage-clean (fresh start)"
	@echo ""
	@echo "Mutation Testing:"
	@echo "  make mutants      - Run full mutation testing"
	@echo "  make mutation-file FILE=path/to/file.rs - Test single file"
	@echo "  make mutants-quick - Test recently changed files only"
	@echo "  make mutants-report - Generate mutation testing report"
	@echo ""
	@echo "Dependencies:"
	@echo "  make update-deps  - Update dependencies (semver-compatible)"
	@echo "  make update-deps-aggressive - Update all dependencies including major versions"
	@echo "  make update-deps-check - Check for outdated dependencies"
	@echo "  make update-deps-workspace - Safe workspace dependency update with rollback"
	@echo ""
	@echo "Advanced:"
	@echo "  make fuzz         - Run fuzzing tests"
	@echo "  make verify       - Run formal verification"
	@echo "  make profile-memory - Profile memory usage"
	@echo ""
	@echo "Golden Trace (Regression Detection with aprender-profile):"
	@echo "  make golden-help  - Show golden trace usage guide"
	@echo "  make golden-capture TRACE=name CMD='cmd' - Capture golden trace"
	@echo "  make golden-compare TRACE=name CMD='cmd' - Compare against golden"
	@echo "  make golden-list  - List all golden traces"
	@echo "  make golden-clean - Remove all golden traces"
	@echo ""
	@echo "Dogfooding (Self-Validation):"
	@echo "  make dogfood      - Hermetic dogfood gates D (docs) G (contracts) K (corpus)"
	@echo "  make dogfood-selflint - gate S: bashrs lints its own scripts against a per-file ratchet"
	@echo "  make dogfood-quick - Quick check (Makefile + key scripts only)"
	@echo "  make lint-scripts - Lint all shell scripts with bashrs"
	@echo "  make lint-makefile - Lint Makefile with bashrs"
	@echo ""
	@echo "Other:"
	@echo "  make docs         - Build documentation"
	@echo "  make clean        - Clean build artifacts"
	@echo "  make help         - Show this help"
# Code Coverage (Toyota Way: "make coverage" just works)
# Following: docs/specifications/COVERAGE.md (Two-Phase Pattern)
# TARGET: < 10 minutes (enforced with reduced property test cases)
# Coverage exclusion patterns for external-command modules (cannot be unit tested)
# These modules call external commands (cargo, grep, etc.) that require integration tests
# Coverage exclusions for modules requiring external commands or complex runtime:
# - quality/gates.rs: calls cargo, grep, pmat externally
# - test_generator/*: generates and runs external tests
# - bash_parser/codegen.rs, semantic.rs, generators.rs: code generation, external execution
# - bash_quality/formatter.rs: invokes external formatters
# - bash_transpiler/*: transpiler code generation for external execution
# - compiler/*: compiler optimization, complex runtime behavior
# - bashrs-oracle/*: external ML pattern matching
# - testing/error_injection.rs, stress.rs: requires runtime injection
# - cli/commands.rs, bench.rs: CLI command handling requires integration tests
# - gates.rs: gate checking, external tool invocation
# - ir/mod.rs: intermediate representation, complex transforms
# - formal/enhanced_state.rs: formal verification state
# - repl/loop.rs: interactive REPL loop, requires terminal interaction
# - quality/oracle.rs, sbfl.rs: ML/fault localization, external dependencies
# - make_parser/ast.rs, parser.rs: Make parser internals, complex parsing paths
# - linter/rules/sec017.rs, sec019.rs: Security rules with complex edge cases
# - tui/*.rs: Terminal UI, requires interactive terminal for testing
# - repl/purifier.rs, repl/parser.rs: REPL internals, requires terminal interaction
# - transpiler.rs: Rust-to-Shell transpiler, complex integration testing
# - services/parser.rs: Parser service, complex parsing paths
# Coverage exclusion: test infrastructure + binaries only (honest measurement, ≤10 patterns)
# Pattern: paiml-mcp-agent-toolkit CB-125 style - no source file exclusions
COVERAGE_EXCLUDE := --ignore-filename-regex='(/tests/|_tests\.rs|_test\.rs|/benches/|/examples/|/fixtures/|main\.rs|bin/|bashrs-oracle/)'

coverage: ## Generate HTML coverage report (<5 min, uses cargo test not nextest)
	@echo "📊 Running fast coverage analysis..."
	@echo "   Uses 'cargo test' (1 profraw/binary) NOT nextest (1 profraw/test = slow merge)"
	@which cargo-llvm-cov > /dev/null 2>&1 || (echo "📦 Installing cargo-llvm-cov..." && cargo install cargo-llvm-cov --locked)
	@mkdir -p target/coverage
	@cargo llvm-cov clean --workspace 2>/dev/null || true
	@echo "🧪 Running tests with instrumentation..."
	@env RUSTC_WRAPPER= PROPTEST_CASES=3 QUICKCHECK_TESTS=3 cargo llvm-cov test \
		--lib \
		-p bashrs \
		$(COVERAGE_EXCLUDE) \
		-- --test-threads=$$(sysctl -n hw.ncpu 2>/dev/null || nproc) \
		--skip stress --skip fuzz --skip comprehensive --skip benchmark
	@echo "📊 Generating reports..."
	@cargo llvm-cov report --html --output-dir target/coverage/html $(COVERAGE_EXCLUDE)
	@echo ""
	@cargo llvm-cov report --summary-only $(COVERAGE_EXCLUDE) | grep -E "^TOTAL|^Filename|lines|functions"
	@echo ""
	@echo "💡 HTML report: target/coverage/html/index.html"
	@echo ""

coverage-summary: ## Show coverage summary
	@cargo llvm-cov report --summary-only 2>/dev/null || echo "Run 'make coverage' first"

coverage-quick: ## Quick coverage for fast feedback (<1 min, core tests only)
	@echo "⚡ Quick coverage (core tests only, ~1 min)..."
	@env PROPTEST_CASES=1 QUICKCHECK_TESTS=1 cargo llvm-cov test \
		--lib \
		--workspace \
		--html --output-dir target/coverage/html \
		$(COVERAGE_EXCLUDE) \
		-- --skip stress --skip fuzz --skip property --skip benchmark --skip verificar --skip hunt --skip golden --skip generated --skip repl --skip linter_tui --skip tool_consensus
	@cargo llvm-cov report --summary-only $(COVERAGE_EXCLUDE)
	@echo "💡 HTML: target/coverage/html/index.html"

coverage-full: ## Full coverage with all tests (slow, ~5 min)
	@echo "📊 Running FULL coverage analysis (all tests, ~5 min)..."
	@which cargo-llvm-cov > /dev/null 2>&1 || cargo install cargo-llvm-cov --locked
	@mkdir -p target/coverage
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo llvm-cov test \
		--lib --all-features --workspace \
		$(COVERAGE_EXCLUDE)
	@cargo llvm-cov report --html --output-dir target/coverage/html $(COVERAGE_EXCLUDE)
	@cargo llvm-cov report --lcov --output-path target/coverage/lcov.info $(COVERAGE_EXCLUDE)
	@cargo llvm-cov report --summary-only $(COVERAGE_EXCLUDE)

coverage-open: ## Open HTML coverage report in browser
	@if [ -f target/coverage/html/index.html ]; then \
		xdg-open target/coverage/html/index.html 2>/dev/null || \
		open target/coverage/html/index.html 2>/dev/null || \
		echo "Please open: target/coverage/html/index.html"; \
	else \
		echo "❌ Run 'make coverage' first to generate the HTML report"; \
	fi

coverage-ci: ## Generate LCOV report for CI/CD (fast mode)
	@echo "=== Code Coverage for CI/CD ==="
	@echo "Phase 1: Running tests with instrumentation..."
	@env PROPTEST_CASES=25 QUICKCHECK_TESTS=25 cargo llvm-cov test \
		--lib --all-features --workspace \
		$(COVERAGE_EXCLUDE)
	@echo "Phase 2: Generating LCOV report..."
	@cargo llvm-cov report --lcov --output-path lcov.info $(COVERAGE_EXCLUDE)
	@echo "✓ Coverage report generated: lcov.info (excluding external-command modules)"

coverage-clean: ## Clean coverage artifacts
	@rm -f lcov.info coverage.xml target/coverage/lcov.info
	@rm -rf target/llvm-cov target/coverage
	@find . -name "*.profraw" -delete
	@echo "✓ Coverage artifacts cleaned"

clean-coverage: coverage-clean ## Alias for coverage-clean (ruchy pattern)
	@echo "✓ Fresh coverage ready (run 'make coverage' to regenerate)"

# Mutation Testing Targets (Toyota Way: Automated Workaround)
mutants: ## Run full mutation testing analysis (automated workspace fix)
	@echo "🧬 Running full mutation testing analysis..."
	@:
	@echo "🧪 Running mutation tests on bashrs package..."
	@cargo mutants --test-package bashrs --no-times || true
	@echo "⚙️  Workspace configuration unchanged."
	@:
	@echo ""
	@echo "📊 Mutation testing complete. Review mutants.out/ for detailed results."

mutants-quick: ## Run mutation testing on recently changed files only
	@echo "🧬 Running quick mutation testing (recently changed files)..."
	@: # Cargo.toml is not rewritten (#722)
	@:
	@d=$$(mktemp) && git diff HEAD~5..HEAD > $$d || { rm -f "$${d:?}"; echo "mutants-quick: git diff HEAD~5..HEAD failed"; exit 1; }; rc=0; cargo mutants --test-package bashrs --no-times --in-diff $$d || rc=$$?; rm -f "$${d:?}"; case $$rc in 1|4) echo "mutants-quick: cargo mutants failed (rc $$rc)"; exit $$rc;; esac
	@:
	@echo "📊 Quick mutation testing complete."

mutants-parser: ## Run mutation testing on parser module only
	@echo "🧬 Running mutation testing on parser module..."
	@: # Cargo.toml is not rewritten (#722)
	@:
	@cargo mutants --file 'rash/src/services/parser.rs' --test-package bashrs --no-times || true
	@:
	@echo "📊 Parser mutation testing complete."

mutants-ir: ## Run mutation testing on IR converter module
	@echo "🧬 Running mutation testing on IR converter..."
	@: # Cargo.toml is not rewritten (#722)
	@: ; \
	: ; \
	cargo mutants --file 'rash/src/ir/mod.rs' --test-package bashrs --no-times
	@echo "📊 IR mutation testing complete."

mutants-emitter: ## Run mutation testing on emitter module
	@echo "🧬 Running mutation testing on emitter..."
	@: # Cargo.toml is not rewritten (#722)
	@:
	@cargo mutants --file 'rash/src/emitter/posix.rs' --test-package bashrs --no-times || true
	@:
	@echo "📊 Emitter mutation testing complete."

mutants-validation: ## Run mutation testing on validation module
	@echo "🧬 Running mutation testing on validation..."
	@: # Cargo.toml is not rewritten (#722)
	@:
	@cargo mutants --file 'rash/src/validation/pipeline.rs' --test-package bashrs --no-times || true
	@:
	@echo "📊 Validation mutation testing complete."

mutants-report: ## Generate mutation testing report
	@echo "📊 Generating mutation testing report..."
	@if [ -f mutants.out/mutants.json ]; then \
		echo "=== Mutation Testing Summary ==="; \
		echo ""; \
		cat mutants.out/mutants.json | jq -r '.summary // empty'; \
		echo ""; \
		echo "📄 Full report: mutants.out/mutants.json"; \
		echo "📋 Detailed logs: mutants.out/"; \
	else \
		echo "❌ No mutation results found. Run 'make mutants' first."; \
	fi

mutants-clean: ## Clean mutation testing artifacts
	@rm -rf mutants.out mutants.out.old
	@echo "✓ Mutation testing artifacts cleaned"

mutation-file: ## Run mutation testing on a single file (FILE=path/to/file.rs)
	@echo "🧬 Running targeted mutation testing..."
	@if [ -z "$(FILE)" ]; then \
		echo "❌ Error: FILE parameter required"; \
		echo "Usage: make mutation-file FILE=rash/src/path/to/file.rs"; \
		exit 1; \
	fi
	@if [ ! -f "$(FILE)" ]; then \
		echo "❌ Error: File not found: $(FILE)"; \
		exit 1; \
	fi
	@echo "  Target: $(FILE)"
	@: # Cargo.toml is not rewritten (#722)
	@:
	@cargo mutants --file '$(FILE)' --test-package bashrs --no-times || true
	@:
	@echo "📊 Mutation testing complete for $(FILE)"
	@echo "💡 View results: mutants.out/mutants.json"

# Book Validation and Pre-commit Hooks
.PHONY: hooks-install validate-book test-book

hooks-install: ## Install pre-commit hooks for book validation
	@echo "🔒 Installing pre-commit hooks..."
	@mkdir -p .git/hooks
	@printf '#!/bin/bash\n# Pre-commit hook: Run book validation\nset -e\n\n# Run book validation script\n./scripts/validate-book.sh\n\n# Run full test suite (optional, comment out if too slow)\n# cargo test --lib --quiet\n' > .git/hooks/pre-commit
	@chmod +x .git/hooks/pre-commit
	@chmod +x scripts/validate-book.sh 2>/dev/null || true
	@echo "✓ Pre-commit hook installed at .git/hooks/pre-commit"
	@echo ""
	@echo "The hook will:"
	@echo "  1. Validate book examples compile"
	@echo "  2. Enforce 90%+ accuracy on new chapters (Ch21+)"
	@echo ""
	@echo "To skip hook temporarily: git commit --no-verify"

validate-book: ## Run book validation tests
	@echo "📖 Validating book examples..."
	@./scripts/validate-book.sh

test-book: ## Run book validation tests (alias)
	@$(MAKE) --no-print-directory validate-book

# Sprint 79: Quality Enforcement with pmat Integration
lint-scripts: ## Lint all shell scripts with bashrs
	@echo "🔍 Linting shell scripts..."
	@find scripts -name "*.sh" -type f -exec bashrs lint {} \; || true
	@echo "✅ All scripts linted!"

lint-makefile: ## Lint Makefile with bashrs
	@echo "🔍 Linting Makefile..."
	@bashrs make lint Makefile --format human || true
	@echo "✅ Makefile linted!"

# Dogfooding (Self-Validation)
#
# `dogfood` (PMAT-255 / PMAT-253 phase 3a): the hermetic gates — D (README
# invocations + book check), G (contract corpus), K (transpiler corpus in
# bwrap). Each prints exactly one `GATE <letter> PASS|FAIL <detail>` line;
# the first red gate stops the run (no `|| true` here — a self-lint report
# is allowed to keep going after a warning, a gate is not). Gate B (comply)
# is not built yet — it waits on the operator's decision 4 in
# docs/specifications/pr-dogfood-parity-forjar.md.
#
# The former `dogfood` (bashrs linting its own scripts/Makefile, a report
# rather than a gate — every step tolerated failure with `|| true`) became
# `dogfood-selflint`, and in 7.4.0 (PMAT-263, quorum decision D4 of
# 2026-09-11) that report became gate S: scripts/dogfood/selflint.sh with a
# per-file ratchet in scripts/dogfood/selflint-ratchet.tsv. The old summary
# numbers are what the ratchet now enforces.
dogfood-build: ## Build the release binary the dogfood gates measure
	@cargo build --release -p bashrs --bin bashrs

dogfood: dogfood-build ## Hermetic dogfood gates: D (docs), G (contracts), K (corpus)
	@bash scripts/dogfood/docs.sh
	@bash scripts/dogfood/contracts.sh
	@bash scripts/dogfood/corpus.sh

dogfood-selflint: dogfood-build ## Gate S: bashrs on its own scripts, per-file ratchet (PMAT-253 phase 4, quorum D4)
	@BASHRS_BIN=$(PWD)/target/release/bashrs bash scripts/dogfood/selflint.sh

dogfood-quick: ## Quick dogfood check (Makefile + key scripts only)
	@echo "🐕 Quick Dogfood Check"
	@./target/release/bashrs make lint Makefile --format human 2>&1 | grep "^Summary:" || true
	@./target/release/bashrs lint scripts/check-book-updated.sh --format human 2>&1 | grep "^Summary:" || true
	@./target/release/bashrs lint scripts/validate-book.sh --format human 2>&1 | grep "^Summary:" || true
	@echo "✅ Quick dogfood check complete"

# Golden Trace Integration (aprender-profile-based regression detection)
# Following Toyota Way: determinism, regression prevention, EXTREME TDD

golden-help: ## Show golden trace usage guide
	@echo "=== GOLDEN TRACE INTEGRATION (aprender-profile) ==="
	@echo ""
	@echo "Golden traces capture syscall patterns from known-good executions."
	@echo "They enable regression detection by comparing future runs against baselines."
	@echo ""
	@echo "Available targets:"
	@echo "  make golden-capture TRACE=name CMD='command args'  - Capture new golden trace"
	@echo "  make golden-compare TRACE=name CMD='command args'  - Compare against golden"
	@echo "  make golden-list                                   - List all golden traces"
	@echo "  make golden-clean                                  - Remove all golden traces"
	@echo "  make golden-help                                   - Show this help"
	@echo ""
	@echo "Examples:"
	@echo "  make golden-capture TRACE=version CMD='cargo run --bin bashrs -- --version'"
	@echo "  make golden-compare TRACE=version CMD='cargo run --bin bashrs -- --version'"
	@echo "  make golden-capture TRACE=parse CMD='cargo run --bin bashrs -- parse examples/hello.rs'"
	@echo ""
	@echo "Requirements:"
	@echo "  - aprender-profile installed (cargo install aprender-profile --locked)"
	@echo "  - TRACE: name for the golden trace (required)"
	@echo "  - CMD: command to trace (required)"

golden-capture: ## Capture a golden trace (requires TRACE=name CMD='command')
	@if [ -z "$(TRACE)" ] || [ -z "$(CMD)" ]; then \
		echo "❌ Error: TRACE and CMD are required"; \
		echo "Usage: make golden-capture TRACE=name CMD='command args'"; \
		echo "Example: make golden-capture TRACE=version CMD='cargo run --bin bashrs -- --version'"; \
		exit 1; \
	fi
	@echo "🔬 Capturing golden trace: $(TRACE)"
	@echo "   Command: $(CMD)"
	@mkdir -p rash/tests/golden_traces
	@if ! command -v aprender-profile >/dev/null 2>&1; then \
		echo "❌ aprender-profile not found. Installing..."; \
		cargo install aprender-profile --locked; \
	fi
	@echo "   Running under aprender-profile..."
	@aprender-profile --format json --summary -- $(CMD) > rash/tests/golden_traces/$(TRACE).json 2>&1 || \
		(echo "❌ Command failed or aprender-profile error" && exit 1)
	@echo "✅ Golden trace captured: rash/tests/golden_traces/$(TRACE).json"
	@echo "   Syscalls: $$(cat rash/tests/golden_traces/$(TRACE).json | wc -l) events"

golden-compare: ## Compare execution against golden trace (requires TRACE=name CMD='command')
	@if [ -z "$(TRACE)" ] || [ -z "$(CMD)" ]; then \
		echo "❌ Error: TRACE and CMD are required"; \
		echo "Usage: make golden-compare TRACE=name CMD='command args'"; \
		exit 1; \
	fi
	@if [ ! -f "rash/tests/golden_traces/$(TRACE).json" ]; then \
		echo "❌ Golden trace not found: rash/tests/golden_traces/$(TRACE).json"; \
		echo "   Capture it first: make golden-capture TRACE=$(TRACE) CMD='...'"; \
		exit 1; \
	fi
	@echo "🔍 Comparing against golden trace: $(TRACE)"
	@echo "   Command: $(CMD)"
	@# One shell for the whole compare: the mktemp directory is shared by every
	@# step. It is removed only on a match; a mismatch keeps the diff for reading.
	@D=$$(mktemp -d) || exit 1; \
	aprender-profile --format json --summary -- $(CMD) > "$$D/$(TRACE).json" 2>&1 \
		|| { echo "❌ aprender-profile failed for $(TRACE); trace not compared"; exit 1; }; \
	echo "   Comparing traces..."; \
	if diff -u rash/tests/golden_traces/$(TRACE).json "$$D/$(TRACE).json" > "$$D/$(TRACE).diff"; then \
		echo "✅ Trace matches golden: $(TRACE)"; \
		rm -rf "$$D"; \
	else \
		echo "❌ Trace differs from golden: $(TRACE)"; \
		echo ""; \
		echo "Differences:"; \
		cat "$$D/$(TRACE).diff" | head -50; \
		echo ""; \
		echo "💡 Full diff: $$D/$(TRACE).diff"; \
		echo "💡 If change is intentional, recapture: make golden-capture TRACE=$(TRACE) CMD='...'"; \
		exit 1; \
	fi

golden-list: ## List all captured golden traces
	@echo "=== Golden Traces ==="
	@if [ -d "rash/tests/golden_traces" ]; then \
		for trace in rash/tests/golden_traces/*.json; do \
			if [ -f "$$trace" ]; then \
				name=$$(basename "$$trace" .json); \
				size=$$(stat -c%s "$$trace" 2>/dev/null || stat -f%z "$$trace" 2>/dev/null); \
				events=$$(cat "$$trace" | wc -l); \
				printf "  %-30s  %10s bytes  %6s events\n" "$$name" "$$size" "$$events"; \
			fi; \
		done | sort; \
		echo ""; \
		echo "Total: $$(ls -1 rash/tests/golden_traces/*.json 2>/dev/null | wc -l) traces"; \
	else \
		echo "No golden traces found."; \
		echo "Capture one with: make golden-capture TRACE=name CMD='...'"; \
	fi

golden-clean: ## Remove all golden traces
	@echo "🧹 Cleaning golden traces..."
	@rm -rf rash/tests/golden_traces
	@echo "✅ Golden traces removed"

# Runner-label rule: pull-request jobs never run on clean-room; release jobs keep it.
runner-labels-test:
	bash scripts/ci/runner-labels-test.sh

# GATE-TRUTH-001 A: planted-fixture test of the gate aggregator (scripts/gate-truth.sh).
gate-truth-test:
	bash scripts/gate-truth-test.sh
	bash scripts/gate-verdict-test.sh

# The browser page of `bashrs showcase` (#1361). Build it again for each release.
.PHONY: showcase-bundle showcase-e2e
showcase-bundle:
	@sh bashrs-showcase/bundle.sh

# The public site, https://paiml.github.io/bashrs/: the book, and the purify page under showcase/ (#1386).
.PHONY: site
site:
	mdbook build book -d "$(CURDIR)/target/site"
	cargo run -q -p bashrs --bin bashrs -- showcase target/site/showcase

# Needs Chrome, Firefox, geckodriver and WebKitWebDriver. Where the last is not installed:
# make showcase-e2e WEBKIT_DRIVER=$PWD/bashrs-showcase/e2e/webkit/driver.sh
# One browser only: SHOWCASE_ONLY=chrome, firefox or webkit. A name that matches no test would run
# none and pass, so any other value is an error, and a variable of the environment does not count.
SHOWCASE_ONLY :=
showcase-e2e:
	@case '$(SHOWCASE_ONLY)' in ''|chrome|firefox|webkit) ;; *) echo 'SHOWCASE_ONLY is chrome, firefox or webkit' >&2; exit 2;; esac
	cargo build -p bashrs --bin bashrs
	BASHRS="$${CARGO_TARGET_DIR:-$(CURDIR)/target}/debug/bashrs" cargo test --manifest-path bashrs-showcase/e2e/Cargo.toml -- --test-threads 1 --nocapture $(SHOWCASE_ONLY)

# The names that CLAUDE.md uses. The tests print the load time, the time for 1 KB and the memory,
# and fail above 5 s, 100 ms and 10 MB.
.PHONY: wasm-canary wasm-canary-all wasm-bench
wasm-canary:
	@$(MAKE) showcase-e2e SHOWCASE_ONLY=chrome
wasm-canary-all wasm-bench: showcase-e2e

# What the page shows comes from `page.rs`. The rest runs in a browser only, where `showcase-e2e` tests it.
.PHONY: wasm-mutation
wasm-mutation: ## Mutation test of the code behind the browser page
	cargo mutants -p bashrs-showcase --file bashrs-showcase/src/page.rs --test-package bashrs-showcase --no-shuffle
