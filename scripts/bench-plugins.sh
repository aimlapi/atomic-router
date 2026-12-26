#!/usr/bin/env bash
# N=1000 plugin scale benchmark (D267, D269): boot-to-ready ms, RSS, warm p50/p95/p99
# invoke latency, cold-mount p99, cache churn; optional --with-pooling.
# Usage: scripts/bench-plugins.sh [N=1000] [HOT=100] [--with-pooling]
set -euo pipefail

N=1000
HOT=100
POOLING=0
for arg in "$@"; do
  case "$arg" in
    --with-pooling) POOLING=1 ;;
    *[!0-9]*|"") echo "unknown argument: $arg" >&2; exit 2 ;;
    *)
      if [ "$N" = "1000" ] && [ "${N_SET:-0}" = "0" ]; then N="$arg"; N_SET=1; else HOT="$arg"; fi
      ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

WASM="$ROOT/target/wasm32-wasip2/release/atomic_router_test_plugin.wasm"
if [ ! -f "$WASM" ] && [ -z "${ATOMIC_ROUTER_TEST_PLUGIN:-}" ]; then
  cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
fi

echo "bench: N=$N HOT=$HOT pooling=$POOLING"
BENCH_PLUGINS="$N" BENCH_HOT="$HOT" ATOMIC_ROUTER_BENCH_POOLING="$POOLING" \
  cargo test --release -p atomic-router --test scale_plugins -- --ignored --nocapture --test-threads=1
