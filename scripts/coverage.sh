#!/usr/bin/env bash
# Measure coverage for the host workspace.
#
# The integration tests spawn the real `atomic-router` binary and stop it with SIGTERM
# (graceful exit flushes the LLVM profile); the eleven excluded crates
# (`atomic-router-provider-sdk` plus the ten wasm guest crates) stay out of the host
# workspace run, matching the AGENTS.md verification command. Ready/boot waits get a
# generous default
# (ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS=300000) because coverage-instrumented router
# startup can exceed the 180 s test default on a slow runner.
# Provider unit tests run separately (see the AGENTS.md sequence);
# pass extra flags after `--` or as arguments, e.g.:
#
#   scripts/coverage.sh --summary-only
#   scripts/coverage.sh --branch          # needs RUSTC_BOOTSTRAP=1
#   scripts/coverage.sh --json --output-path target/coverage/workspace.json
set -euo pipefail

cd "$(dirname "$0")/.."

EXCLUDES=(
  --exclude atomic-router-provider-sdk
  --exclude atomic-router-test-plugin
  --exclude atomic-router-test-dep-plugin
  --exclude atomic-router-provider-aimlapi
  --exclude atomic-router-provider-openrouter
  --exclude atomic-router-provider-fal
  --exclude atomic-router-provider-monid
  --exclude atomic-router-provider-hirebase
  --exclude atomic-router-provider-atomic-mail
  --exclude atomic-router-provider-jev
  --exclude atomic-router-provider-jobs
)

export ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS="${ATOMIC_ROUTER_TEST_READY_TIMEOUT_MS:-300000}"

exec cargo llvm-cov --workspace "${EXCLUDES[@]}" "$@"
