#!/usr/bin/env bash
# shellcheck shell=bash
# End-to-end smoke test of the built atomic-router binary (v0.5, D259):
# boots the REAL binary from a temp HOME/config on port-0 listeners, probes every
# operational plane (three listeners, data plane, MCP, admin REST, embedded admin UI,
# local wasm plugin host, records/analytics, update surface offline, graceful stop)
# and proves zero provider traffic:
#   - structural: no keys, [plugins] default = [], [update] enabled = false,
#     catalog_check_interval_s = 0, the only plugin hosts 127.0.0.1 and points at the
#     loopback stub from scripts/e2e_smoke_stub.py;
#   - mechanical: exact stub hit counters (P18/P21/P23-P31/P39) and, with
#     --require-loopback-only (CI Linux inside `sudo unshare -n`), only `lo` exists.
#
# Exit 0 when every probe passes; 1 on the first FAIL (diagnostics are printed and the
# summary is written); 2 on a usage/setup error. Leaves no processes or temp dirs
# behind unless --keep-temp. `--profile boot` runs P0-P17 + P38 + P39 only (no stub, no
# plugin install) for the macOS release tarballs.
#
# Negative cases worth trying by hand:
#   --plugin-wasm /bin/ls          -> P18 install fails (exit 1)
#   --binary /bin/true              -> P0/P1 fail (exit 1)
#   --require-loopback-only on a normal host -> P39 fails (exit 1)
#
# Layout: scripts/e2e-smoke.sh + scripts/e2e_smoke_stub.py (Python 3 stdlib only).
# The stub mirrors crates/atomic-router/tests/support/mod.rs::default_body; the Rust
# integration tests remain the wire-contract authority.
set -euo pipefail
umask 077

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PYTHON="${PYTHON:-python3}"

BINARY="${ATOMIC_ROUTER_SMOKE_BIN:-target/release/atomic-router}"
PLUGIN_WASM="${ATOMIC_ROUTER_TEST_PLUGIN:-target/wasm32-wasip2/release/atomic_router_test_plugin.wasm}"
PROFILE="full"
WITH_REALTIME=0
READY_TIMEOUT="${SMOKE_READY_TIMEOUT_S:-60}"
SHUTDOWN_GRACE=10
REQUIRE_LOOPBACK_ONLY=0
KEEP_TEMP=0
VERBOSE=0
SUMMARY_FILE=""
OUT_DIR="${SMOKE_OUT_DIR:-}"
EXPECT_VERSION=""

usage() {
  cat <<'EOF'
Usage: scripts/e2e-smoke.sh [options]

Boots the built atomic-router binary and verifies every operational system without
making any request to a real provider (loopback stub only).

Options:
  --binary PATH             router binary (default: ${ATOMIC_ROUTER_SMOKE_BIN:-target/release/atomic-router})
  --plugin-wasm PATH        test-plugin wasm (default: ${ATOMIC_ROUTER_TEST_PLUGIN:-target/wasm32-wasip2/release/atomic_router_test_plugin.wasm})
  --profile full|boot       full = all probes P0-P39 (default); boot = P0-P17 + P38 + P39
                            (no stub, no plugin install; for release tarball boot checks)
  --with-realtime           enable P37 (WebSocket realtime through the router + stub)
  --ready-timeout SECONDS   readiness wait (default: 60; env SMOKE_READY_TIMEOUT_S)
  --shutdown-grace SECONDS  SIGTERM grace before SIGKILL (default: 10)
  --require-loopback-only   fail unless the only network interface is `lo` (CI netns)
  --keep-temp               keep the temp work dir and print its path
  --verbose                 print every HTTP request and status
  --summary FILE            append a Markdown summary table to FILE (e.g. $GITHUB_STEP_SUMMARY)
  --out-dir DIR             copy router/stub logs, run.json and summary there (default: $SMOKE_OUT_DIR)
  --expect-version VER      require P0 `--version` to equal VER (leading `v` stripped)
  -h, --help                show this help
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="${2:-}"; shift 2 ;;
    --plugin-wasm) PLUGIN_WASM="${2:-}"; shift 2 ;;
    --profile) PROFILE="${2:-}"; shift 2 ;;
    --with-realtime) WITH_REALTIME=1; shift ;;
    --ready-timeout) READY_TIMEOUT="${2:-}"; shift 2 ;;
    --shutdown-grace) SHUTDOWN_GRACE="${2:-}"; shift 2 ;;
    --require-loopback-only) REQUIRE_LOOPBACK_ONLY=1; shift ;;
    --keep-temp) KEEP_TEMP=1; shift ;;
    --verbose) VERBOSE=1; shift ;;
    --summary) SUMMARY_FILE="${2:-}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:-}"; shift 2 ;;
    --expect-version) EXPECT_VERSION="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "e2e-smoke: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$PROFILE" in
  full|boot) ;;
  *) echo "e2e-smoke: --profile must be full or boot, got: $PROFILE" >&2; exit 2 ;;
esac

for tool in curl jq "$PYTHON"; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "e2e-smoke: required tool not found: $tool" >&2
    exit 2
  fi
done

if [ ! -x "$BINARY" ]; then
  echo "e2e-smoke: binary not found or not executable: $BINARY" >&2
  exit 2
fi
BINARY_ABS="$(cd "$(dirname "$BINARY")" && pwd)/$(basename "$BINARY")"

PLUGIN_ABS=""
PLUGIN_STEM=""
if [ "$PROFILE" = "full" ]; then
  if [ ! -f "$PLUGIN_WASM" ]; then
    echo "e2e-smoke: plugin wasm not found: $PLUGIN_WASM" >&2
    echo "  build it with: cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin" >&2
    exit 2
  fi
  PLUGIN_ABS="$(cd "$(dirname "$PLUGIN_WASM")" && pwd)/$(basename "$PLUGIN_WASM")"
  PLUGIN_STEM="$(basename "$PLUGIN_WASM" .wasm)"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/e2e-smoke.XXXXXX")"
HOME_DIR="$WORK/home"
TMP_DIR="$WORK/tmp"
MANAGED="$WORK/managed"
DB="$MANAGED/router.sqlite3"
CONFIG="$WORK/config.toml"
BODY_FILE="$WORK/body"
HEADERS_FILE="$WORK/headers"
EXTRA_HEADERS_FILE="$WORK/headers.extra"
ROUTER_STDERR="$WORK/router.stderr"
ROUTER_STDOUT="$WORK/router.stdout"
STUB_HITS="$WORK/stub-hits.jsonl"
STUB_READY="$WORK/stub.ready"
STUB_LOG="$WORK/stub.log"
RESULTS_FILE="$WORK/results.tsv"
SUMMARY_MD="$WORK/summary.md"
mkdir -p "$HOME_DIR" "$TMP_DIR" "$MANAGED"
: > "$EXTRA_HEADERS_FILE"
: > "$RESULTS_FILE"

ROUTER_PID=""
STUB_PID=""
STUB_PORT=""
STUB_URL=""
DATA_ADDR=""
MCP_ADDR=""
ADMIN_ADDR=""
DATA_URL=""
MCP_URL=""
ADMIN_URL=""
ADMIN_TOKEN=""
VERSION=""
EGRESS_PROOF="structural"
HTTP_STATUS=""
PASSED=0
FAILED=0
SKIPPED=0

now_s() { "$PYTHON" -c 'import time; print(time.time())'; }
START_TS="$(now_s)"

pid_alive() { # pid
  local stat
  stat="$(ps -o stat= -p "$1" 2>/dev/null | tr -d ' ' || true)"
  [ -n "$stat" ] && [ "${stat#Z}" = "$stat" ]
}

file_mode() {
  if [ "$(uname -s)" = "Darwin" ]; then
    stat -f '%Lp' "$1"
  else
    stat -c '%a' "$1"
  fi
}

body_snippet() {
  if [ -f "$BODY_FILE" ]; then
    head -c 2048 "$BODY_FILE" 2>/dev/null | tr '\n\r\t' '   '
  fi
}

dump_diagnostics() {
  echo "--- diagnostics ---"
  if [ -n "$HTTP_STATUS" ]; then
    echo "last response status: $HTTP_STATUS"
    echo "last response body (first 2048 bytes):"
    body_snippet
    echo
  fi
  echo "--- router stderr (last 50 lines) ---"
  if [ -f "$ROUTER_STDERR" ]; then tail -n 50 "$ROUTER_STDERR"; else echo "(absent)"; fi
  echo "--- run.json ---"
  if [ -f "$MANAGED/run.json" ]; then cat "$MANAGED/run.json"; echo; else echo "(absent)"; fi
  echo "--- stub hits ---"
  if [ -f "$STUB_HITS" ]; then
    jq -s -c 'group_by(.surface) | map({(.[0].surface): length}) | add // {}' "$STUB_HITS" 2>/dev/null || cat "$STUB_HITS"
  else
    echo "(no stub hits file)"
  fi
  echo "--- end diagnostics ---"
}

write_summary() { # [final-line]
  local final="${1:-}"
  {
    printf '### e2e smoke (%s profile, egress-proof=%s)\n\n' "$PROFILE" "$EGRESS_PROOF"
    printf '| Probe | Result | Detail |\n|---|---|---|\n'
    while IFS=$'\t' read -r id res detail; do
      detail="$(printf '%s' "$detail" | tr '\n\r\t' '   ' | sed 's/|/\\|/g' | cut -c1-400)"
      printf '| %s | %s | %s |\n' "$id" "$res" "$detail"
    done < "$RESULTS_FILE"
    if [ -n "$final" ]; then printf '\n%s\n' "$final"; fi
    printf '\n'
  } > "$SUMMARY_MD"
  if [ -n "$SUMMARY_FILE" ]; then cat "$SUMMARY_MD" >> "$SUMMARY_FILE"; fi
}

record_pass() { # id detail
  PASSED=$((PASSED + 1))
  printf '%s\tPASS\t%s\n' "$1" "$2" >> "$RESULTS_FILE"
  printf 'PASS %s %s\n' "$1" "$2"
}

record_skip() { # id detail
  SKIPPED=$((SKIPPED + 1))
  printf '%s\tSKIP\t%s\n' "$1" "$2" >> "$RESULTS_FILE"
  printf 'SKIP %s %s\n' "$1" "$2"
}

fail_now() { # id detail
  FAILED=$((FAILED + 1))
  printf '%s\tFAIL\t%s\n' "$1" "$2" >> "$RESULTS_FILE"
  printf 'FAIL %s: %s\n' "$1" "$2"
  dump_diagnostics
  write_summary "**smoke: $PASSED passed, 1 failed, egress-proof=$EGRESS_PROOF**"
  exit 1
}

cleanup() {
  local rc=$?
  trap - EXIT INT TERM
  if [ -n "$ROUTER_PID" ]; then
    if pid_alive "$ROUTER_PID"; then
      kill -TERM "$ROUTER_PID" 2>/dev/null || true
      local i=0
      while [ $i -lt 20 ] && pid_alive "$ROUTER_PID"; do sleep 0.1; i=$((i + 1)); done
      if pid_alive "$ROUTER_PID"; then kill -KILL "$ROUTER_PID" 2>/dev/null || true; fi
    fi
    wait "$ROUTER_PID" 2>/dev/null || true
  fi
  if [ -n "$STUB_PID" ]; then
    if pid_alive "$STUB_PID"; then
      kill -TERM "$STUB_PID" 2>/dev/null || true
    fi
    wait "$STUB_PID" 2>/dev/null || true
  fi
  if [ -n "$OUT_DIR" ]; then
    mkdir -p "$OUT_DIR" 2>/dev/null || true
    for f in router.stderr router.stdout stub-hits.jsonl stub.log summary.md config.toml; do
      if [ -f "$WORK/$f" ]; then cp -f "$WORK/$f" "$OUT_DIR/$f" 2>/dev/null || true; fi
    done
    if [ -f "$MANAGED/run.json" ]; then cp -f "$MANAGED/run.json" "$OUT_DIR/run.json" 2>/dev/null || true; fi
  fi
  if [ "$KEEP_TEMP" = "1" ]; then
    echo "kept temp dir: $WORK"
  else
    rm -rf "$WORK"
  fi
  exit "$rc"
}
trap cleanup EXIT INT TERM

# --- HTTP helpers ---------------------------------------------------------------
req_begin() {
  AUTH_TOKEN=""
  JSON_BODY=""
  DATA_FILE=""
  CONTENT_TYPE=""
  : > "$EXTRA_HEADERS_FILE"
}

http_do() { # METHOD URL
  local method="$1" url="$2" header
  : > "$BODY_FILE"
  : > "$HEADERS_FILE"
  set -- -sS --max-time 25 -o "$BODY_FILE" -D "$HEADERS_FILE" -w '%{http_code}' -X "$method"
  if [ -n "${AUTH_TOKEN:-}" ]; then set -- "$@" -H "Authorization: Bearer $AUTH_TOKEN"; fi
  if [ -n "${JSON_BODY:-}" ]; then
    set -- "$@" -H 'Content-Type: application/json' --data-binary "$JSON_BODY"
  elif [ -n "${DATA_FILE:-}" ]; then
    set -- "$@" -H "Content-Type: ${CONTENT_TYPE:-application/octet-stream}" --data-binary "@$DATA_FILE"
  fi
  while IFS= read -r header; do
    if [ -n "$header" ]; then set -- "$@" -H "$header"; fi
  done < "$EXTRA_HEADERS_FILE"
  HTTP_STATUS="$(curl "$@" "$url" 2>"$WORK/curl.err")" || HTTP_STATUS="000"
  if [ "$VERBOSE" = "1" ]; then
    printf '  > %s %s -> %s\n' "$method" "$url" "$HTTP_STATUS"
  fi
}

admin_req() { # METHOD PATH [JSON_BODY]
  req_begin
  AUTH_TOKEN="$ADMIN_TOKEN"
  JSON_BODY="${3:-}"
  http_do "$1" "$ADMIN_URL/api/v1/admin$2"
}

admin_req_anon() { # METHOD PATH [JSON_BODY]
  req_begin
  JSON_BODY="${3:-}"
  http_do "$1" "$ADMIN_URL/api/v1/admin$2"
}

data_req() { # METHOD PATH [JSON_BODY]
  req_begin
  JSON_BODY="${3:-}"
  http_do "$1" "$DATA_URL$2"
}

mcp_call() { # METHOD PARAMS_JSON NAME_HEADER [EXTRA_HEADER]
  local method="$1" params="$2" name="${3:-}" extra="${4:-}"
  req_begin
  {
    printf 'Accept: application/json, text/event-stream\n'
    printf 'MCP-Protocol-Version: 2026-07-28\n'
    printf 'Mcp-Method: %s\n' "$method"
    if [ -n "$name" ]; then printf 'Mcp-Name: %s\n' "$name"; fi
    if [ -n "$extra" ]; then printf '%s\n' "$extra"; fi
  } > "$EXTRA_HEADERS_FILE"
  JSON_BODY="$(jq -n --arg method "$method" --argjson params "$params" \
    '{jsonrpc: "2.0", id: 1, method: $method, params: ($params + {_meta: {"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}}})}')"
  http_do POST "$MCP_URL/mcp"
}

mcp_parse() {
  local first
  first="$(head -c 1 "$BODY_FILE" 2>/dev/null || true)"
  if [ "$first" = "{" ]; then
    cp "$BODY_FILE" "$WORK/mcp.json"
  else
    sed -n 's/^data: //p' "$BODY_FILE" | head -n 1 | jq . > "$WORK/mcp.json"
  fi
}

header_val() {
  grep -i "^$1:" "$HEADERS_FILE" 2>/dev/null | tail -n 1 | sed 's/^[^:]*:[[:space:]]*//' | tr -d '\r'
}

check_status() { # id desc expected
  if [ "$HTTP_STATUS" != "$3" ]; then
    fail_now "$1" "$2: expected HTTP $3 got $HTTP_STATUS body=$(body_snippet)"
  fi
}

check_jq() { # id desc filter [file]
  local file="${4:-$BODY_FILE}"
  if ! jq -e "$3" "$file" >/dev/null 2>"$WORK/jq.err"; then
    fail_now "$1" "$2: jq filter failed: $3 ($(tr '\n' ' ' < "$WORK/jq.err" | cut -c1-300)) body=$(body_snippet)"
  fi
}

check_header_eq() { # id desc name expected
  local actual
  actual="$(header_val "$3")"
  if [ "$actual" != "$4" ]; then
    fail_now "$1" "$2: header $3 expected [$4] got [$actual]"
  fi
}

check_header_contains() { # id desc name substring
  local actual
  actual="$(header_val "$3")"
  case "$actual" in
    *"$4"*) ;;
    *) fail_now "$1" "$2: header $3 expected to contain [$4] got [$actual]" ;;
  esac
}

check_contains() { # id desc needle [file]
  if ! grep -qF -- "$3" "${4:-$BODY_FILE}" 2>/dev/null; then
    fail_now "$1" "$2: body does not contain [$3] body=$(body_snippet)"
  fi
}

stub_count() { # surface
  if [ ! -f "$STUB_HITS" ]; then echo 0; return; fi
  jq -s --arg s "$1" '[.[] | select(.surface == $s)] | length' "$STUB_HITS"
}

stub_hits_signature() {
  if [ ! -f "$STUB_HITS" ]; then echo none; return; fi
  jq -s -c 'group_by(.surface) | map({(.[0].surface): length}) | add // {}' "$STUB_HITS"
}

check_stub_hits() { # id desc surface expected
  local count
  count="$(stub_count "$3")"
  if [ "$count" != "$4" ]; then
    fail_now "$1" "$2: stub $3 hits expected $4 got $count (all: $(stub_hits_signature))"
  fi
}

wait_ready() {
  local deadline=$(( $(date +%s) + READY_TIMEOUT ))
  local rc
  while :; do
    if ! pid_alive "$ROUTER_PID"; then
      rc=0
      wait "$ROUTER_PID" || rc=$?
      ROUTER_PID=""
      fail_now P1 "router exited before readiness (status $rc): $(tail -n 5 "$ROUTER_STDERR" | tr '\n' ' ')"
    fi
    if [ -f "$MANAGED/run.json" ] && jq -e --argjson pid "$ROUTER_PID" --arg version "$VERSION" \
      '.pid == $pid and (.data | test(":[1-9][0-9]*$")) and (.mcp | test(":[1-9][0-9]*$")) and (.admin | test(":[1-9][0-9]*$")) and .version == $version' \
      "$MANAGED/run.json" >/dev/null 2>&1; then
      DATA_ADDR="$(jq -r '.data' "$MANAGED/run.json")"
      MCP_ADDR="$(jq -r '.mcp' "$MANAGED/run.json")"
      ADMIN_ADDR="$(jq -r '.admin' "$MANAGED/run.json")"
      if grep -qF "listening data=$DATA_ADDR mcp=$MCP_ADDR admin=$ADMIN_ADDR" "$ROUTER_STDERR" 2>/dev/null; then
        return 0
      fi
    fi
    if [ "$(date +%s)" -ge "$deadline" ]; then
      fail_now P1 "timed out after ${READY_TIMEOUT}s waiting for run.json + readiness line; stderr: $(tail -n 10 "$ROUTER_STDERR" | tr '\n' ' ')"
    fi
    sleep 0.2
  done
}

# --- P0: binary --version --------------------------------------------------------
VERSION_OUT=""
if ! VERSION_OUT="$("$BINARY_ABS" --version 2>"$WORK/version.err")"; then
  fail_now P0 "binary --version failed: $(tr '\n' ' ' < "$WORK/version.err")"
fi
if ! printf '%s\n' "$VERSION_OUT" | grep -Eq '^atomic-router [0-9]+\.[0-9]+\.[0-9]+'; then
  fail_now P0 "unexpected --version output: [$VERSION_OUT]"
fi
VERSION="${VERSION_OUT#atomic-router }"
if [ -n "$EXPECT_VERSION" ]; then
  EXPECTED="${EXPECT_VERSION#v}"
  if [ "$VERSION" != "$EXPECTED" ]; then
    fail_now P0 "--version $VERSION does not match expected $EXPECTED"
  fi
fi
record_pass P0 "binary --version ($VERSION_OUT)"

# --- temp config (mirrors tests/harness.rs::base_config + zero-egress settings) ---
cat > "$CONFIG" <<EOF
[listen]
data = "127.0.0.1:0"
mcp = "127.0.0.1:0"
admin = "127.0.0.1:0"

[database]
path = "$DB"

[paths]
managed_dir = "$MANAGED"

[plugins]
default = []

[registries]
default = []

[limits]
catalog_check_interval_s = 0

[update]
enabled = false
EOF
chmod 600 "$CONFIG"

# --- loopback stub (full profile) ------------------------------------------------
if [ "$PROFILE" = "full" ]; then
  if [ "$WITH_REALTIME" = "1" ]; then
    "$PYTHON" "$SCRIPT_DIR/e2e_smoke_stub.py" --hits-file "$STUB_HITS" --ready-file "$STUB_READY" --realtime >> "$STUB_LOG" 2>&1 &
  else
    "$PYTHON" "$SCRIPT_DIR/e2e_smoke_stub.py" --hits-file "$STUB_HITS" --ready-file "$STUB_READY" >> "$STUB_LOG" 2>&1 &
  fi
  STUB_PID=$!
  i=0
  while [ ! -f "$STUB_READY" ] && [ $i -lt 100 ]; do
    if ! pid_alive "$STUB_PID"; then
      fail_now STUB "loopback stub exited during startup: $(tail -n 5 "$STUB_LOG" | tr '\n' ' ')"
    fi
    sleep 0.1
    i=$((i + 1))
  done
  if [ ! -f "$STUB_READY" ]; then
    fail_now STUB "loopback stub did not become ready: $(tail -n 5 "$STUB_LOG" | tr '\n' ' ')"
  fi
  STUB_PORT="$(tr -d '\r\n' < "$STUB_READY")"
  STUB_URL="http://127.0.0.1:$STUB_PORT"
fi

# --- P1: boot --------------------------------------------------------------------
env -i PATH="$PATH" HOME="$HOME_DIR" TMPDIR="$TMP_DIR" \
  "$BINARY_ABS" --config "$CONFIG" > "$ROUTER_STDOUT" 2> "$ROUTER_STDERR" &
ROUTER_PID=$!
wait_ready
if [ "$(file_mode "$MANAGED/run.json")" != "600" ]; then
  fail_now P1 "run.json mode expected 600 got $(file_mode "$MANAGED/run.json")"
fi
DATA_URL="http://$DATA_ADDR"
MCP_URL="http://$MCP_ADDR"
ADMIN_URL="http://$ADMIN_ADDR"
record_pass P1 "boot (data=$DATA_ADDR mcp=$MCP_ADDR admin=$ADMIN_ADDR, run.json 600)"

# --- P2: secrets files -----------------------------------------------------------
ADMIN_TOKEN="$(tr -d '\r\n' < "$MANAGED/admin.token")"
if ! printf '%s' "$ADMIN_TOKEN" | grep -Eq '^[0-9a-f]{64}$'; then
  fail_now P2 "admin.token is not 64 hex chars"
fi
if [ "$(file_mode "$MANAGED/admin.token")" != "600" ]; then
  fail_now P2 "admin.token mode expected 600 got $(file_mode "$MANAGED/admin.token")"
fi
if [ "$(file_mode "$CONFIG")" != "600" ]; then
  fail_now P2 "config.toml mode expected 600 got $(file_mode "$CONFIG")"
fi
record_pass P2 "secrets files (admin.token 64 hex 600, config 600)"

# --- P3: data liveness -----------------------------------------------------------
data_req GET /healthz
check_status P3 "data /healthz" 200
check_jq P3 "data /healthz" '.status == "ok"'
record_pass P3 "data /healthz (200 ok)"

# --- P4: data readiness ----------------------------------------------------------
data_req GET /readyz
check_status P4 "data /readyz" 200
check_jq P4 "data /readyz" '.status == "ready"'
record_pass P4 "data /readyz (200 ready)"

# --- P5: admin liveness/readiness ------------------------------------------------
req_begin
http_do GET "$ADMIN_URL/healthz"
check_status P5 "admin /healthz" 200
check_jq P5 "admin /healthz" '.status == "ok"'
req_begin
http_do GET "$ADMIN_URL/readyz"
check_status P5 "admin /readyz" 200
check_jq P5 "admin /readyz" '.status == "ready"'
record_pass P5 "admin /healthz + /readyz (200 ok/ready)"

# --- P6: admin metrics (fresh) ---------------------------------------------------
req_begin
http_do GET "$ADMIN_URL/metrics"
check_status P6 "admin /metrics" 200
check_header_contains P6 "admin /metrics" content-type 'text/plain; version=0.0.4'
for needle in atomic_router_uptime_seconds atomic_router_requests_total 'atomic_router_plugins 0' 'atomic_router_entries 0' atomic_router_budget_usd; do
  check_contains P6 "admin /metrics" "$needle"
done
record_pass P6 "admin /metrics (200, metric families, 0 plugins/entries)"

# --- P7: admin UI SPA ------------------------------------------------------------
req_begin
http_do GET "$ADMIN_URL/"
check_status P7 "admin UI /" 200
check_header_eq P7 "admin UI /" content-type 'text/html; charset=utf-8'
check_header_eq P7 "admin UI /" cache-control 'no-cache'
check_contains P7 "admin UI /" '<div id="root">'
cp "$BODY_FILE" "$WORK/index.html"
req_begin
http_do GET "$ADMIN_URL/favicon.svg"
check_status P7 "admin UI /favicon.svg" 200
check_header_eq P7 "admin UI /favicon.svg" content-type 'image/svg+xml'
req_begin
http_do GET "$ADMIN_URL/settings"
check_status P7 "admin UI /settings" 200
check_header_eq P7 "admin UI /settings" content-type 'text/html; charset=utf-8'
if ! cmp -s "$BODY_FILE" "$WORK/index.html"; then
  fail_now P7 "admin UI /settings does not serve index.html"
fi
record_pass P7 "admin UI / + favicon.svg + /settings deep route"

# --- P8: admin UI assets ---------------------------------------------------------
grep -oE '/assets/[A-Za-z0-9._/-]+' "$WORK/index.html" | sort -u > "$WORK/assets.txt" || true
if ! grep -q '\.js$' "$WORK/assets.txt" || ! grep -q '\.css$' "$WORK/assets.txt"; then
  fail_now P8 "index.html does not reference both a .js and a .css asset"
fi
ASSET_COUNT=0
while IFS= read -r asset; do
  [ -n "$asset" ] || continue
  req_begin
  http_do GET "$ADMIN_URL$asset"
  check_status P8 "asset $asset" 200
  case "$asset" in
    *.js) check_header_eq P8 "asset $asset" content-type 'text/javascript; charset=utf-8' ;;
    *.css) check_header_eq P8 "asset $asset" content-type 'text/css; charset=utf-8' ;;
  esac
  check_header_contains P8 "asset $asset" cache-control 'max-age=31536000'
  check_header_contains P8 "asset $asset" cache-control 'immutable'
  check_header_eq P8 "asset $asset" x-content-type-options 'nosniff'
  ASSET_COUNT=$((ASSET_COUNT + 1))
done < "$WORK/assets.txt"
record_pass P8 "admin UI assets ($ASSET_COUNT hashed assets, immutable cache, nosniff)"

# --- P9: admin auth --------------------------------------------------------------
admin_req_anon GET /plugins
check_status P9 "admin no bearer" 401
check_jq P9 "admin no bearer" '.error.code == "unauthorized"'
admin_req GET /plugins
check_status P9 "admin bearer" 200
record_pass P9 "admin auth (401 unauthorized without bearer, 200 with bearer)"

# --- P10: admin envelopes --------------------------------------------------------
admin_req GET /nope
check_status P10 "admin unknown path" 404
check_jq P10 "admin unknown path" '.error.code == "not_found"'
admin_req DELETE /plugins
check_status P10 "admin wrong method" 405
check_jq P10 "admin wrong method" '.error.code == "method_not_allowed"'
req_begin
http_do GET "$ADMIN_URL/api/nope"
check_status P10 "admin /api/nope" 404
check_jq P10 "admin /api/nope" '.error.code == "not_found"'
check_header_contains P10 "admin /api/nope" content-type application/json
record_pass P10 "admin envelopes (404 not_found, 405 method_not_allowed, /api JSON 404)"

# --- P11: empty catalog ----------------------------------------------------------
data_req GET /v1/models
check_status P11 "data models empty" 200
check_jq P11 "data models empty" '.object == "list" and .data == []'
req_begin
{
  printf 'x-api-key: any\n'
} > "$EXTRA_HEADERS_FILE"
http_do GET "$DATA_URL/v1/models"
check_status P11 "data models anthropic empty" 200
check_jq P11 "data models anthropic empty" '.data == [] and .has_more == false and .first_id == null and .last_id == null'
data_req POST /v1/chat/completions '{"model":"nope","messages":[{"role":"user","content":"hi"}]}'
check_status P11 "unknown model" 404
check_jq P11 "unknown model" '.error.code == "unknown_model"'
if [ -z "$(header_val x-request-id)" ]; then
  fail_now P11 "unknown model response has no X-Request-Id header"
fi
record_pass P11 "empty catalog (OpenAI/Anthropic models, unknown_model 404 + X-Request-Id)"

# --- P12: data errors ------------------------------------------------------------
data_req GET /nope
check_status P12 "data unknown path" 404
check_jq P12 "data unknown path" '.error.code == "not_found"'
data_req GET /v1/chat/completions
check_status P12 "data wrong method" 405
check_jq P12 "data wrong method" '.error.code == "method_not_allowed"'
data_req POST /v1/chat/completions 'not json'
check_status P12 "data bad json" 400
check_jq P12 "data bad json" '.error.code == "invalid_request"'
record_pass P12 "data errors (404 not_found, 405 method_not_allowed, 400 invalid_request)"

# --- P13: admin ops (fresh) ------------------------------------------------------
for path in /plugins /models /tools /aliases /records /settings /analytics /connect /update; do
  admin_req GET "$path"
  check_status P13 "admin GET $path" 200
done
admin_req GET /plugins
check_jq P13 "fresh plugins" '.items == []'
admin_req GET /connect
check_jq P13 "fresh connect urls" \
  ".data_url == \"http://$DATA_ADDR\" and .mcp_url == \"http://$MCP_ADDR/mcp\" and .admin_url == \"http://$ADMIN_ADDR/api/v1/admin\" and .ui_url == \"http://$ADMIN_ADDR/\""
check_jq P13 "fresh connect flags" '.mcp_requires_token == false and .counts == {"plugins": 0, "tools": 0} and (has("update") | not)'
admin_req GET /update
check_jq P13 "fresh update" '.enabled == false and .status == "idle" and .checked_at == null and .latest == null and .staged == false'
record_pass P13 "admin ops fresh (9 ops 200, connect URLs, update disabled idle)"

# --- P14: update offline ---------------------------------------------------------
admin_req POST /update/check '{}'
check_status P14 "update/check" 200
check_jq P14 "update/check" '.enabled == false and .status == "idle" and .checked_at == null'
admin_req POST /update/apply '{}'
check_status P14 "update/apply" 409
check_jq P14 "update/apply" '.error.code == "conflict" and .error.details.reason == "update_disabled"'
record_pass P14 "update offline (check idle, apply 409 update_disabled)"

# --- P15: MCP envelope -----------------------------------------------------------
mcp_call tools/list '{}' ''
check_status P15 "mcp tools/list" 200
mcp_parse
check_jq P15 "mcp tools/list" '.result.tools | length == 41 and .[0].name == "search_tool"' "$WORK/mcp.json"
# shellcheck disable=SC2016
check_jq P15 "mcp tools 40 admin_*" '
  ([.result.tools[].name | select(startswith("admin_"))] | length) == 40 and
  (([.result.tools[].name]) as $names |
    ["admin_plugins_list","admin_plugins_get","admin_plugins_install","admin_plugins_remove",
     "admin_plugins_refresh","admin_settings_list","admin_settings_set","admin_aliases_list",
     "admin_aliases_set","admin_aliases_remove","admin_models_list","admin_models_set_price",
     "admin_models_reset_price","admin_tools_list","admin_tools_search","admin_tools_set_price",
     "admin_tools_reset_price","admin_records_list","admin_records_get","admin_connect_info",
     "admin_update_info","admin_update_check","admin_update_apply","admin_update_ignore",
     "admin_analytics_query","admin_plugins_updates","admin_plugins_updates_check",
     "admin_plugins_update","admin_plugins_update_all","admin_registries_list",
     "admin_registries_get","admin_registries_add","admin_registries_remove",
     "admin_registries_sync","admin_registries_plugins","admin_plugin_oauth_start",
     "admin_plugin_oauth_status","admin_plugin_oauth_complete",
     "admin_plugin_oauth_disconnect","admin_plugin_oauth_cancel"] | all(. as $want | $names | index($want) != null))' "$WORK/mcp.json"
record_pass P15 "MCP envelope (tools/list 41 tools, search_tool first, 40 admin_*)"

# --- P16: MCP skills -------------------------------------------------------------
mcp_call resources/list '{}' ''
check_status P16 "mcp resources/list" 200
mcp_parse
check_jq P16 "mcp bundled resources" '
  (.result.resources | length) == 4 and
  ([.result.resources[].uri] | sort) == [
    "skill://router/add-a-plugin/SKILL.md",
    "skill://router/atomic-router-plugins/SKILL.md",
    "skill://router/atomic-router-security/SKILL.md",
    "skill://router/atomic-router/SKILL.md"
  ]' "$WORK/mcp.json"
mcp_call resources/read '{"uri":"skill://router/atomic-router/SKILL.md"}' 'skill://router/atomic-router/SKILL.md'
check_status P16 "mcp resources/read" 200
mcp_parse
check_jq P16 "mcp resources/read" '.result.contents[0].mimeType == "text/markdown" and (.result.contents[0].text | length) > 0' "$WORK/mcp.json"
req_begin
JSON_BODY='{}'
http_do POST "$MCP_URL/nope"
check_status P16 "mcp wrong path" 404
check_jq P16 "mcp wrong path" '.error.code == -32601'
req_begin
http_do GET "$MCP_URL/mcp"
check_status P16 "mcp GET" 405
check_jq P16 "mcp GET" '.error.code == -32601'
record_pass P16 "MCP skills (4 bundled resources, read, 404/405 JSON-RPC)"

# --- P17: MCP host allowlist -----------------------------------------------------
mcp_call tools/list '{}' '' 'Host: evil.example'
check_status P17 "mcp bad Host" 403
record_pass P17 "MCP host allowlist (Host: evil.example -> 403)"

if [ "$PROFILE" = "full" ]; then
  PLUGIN_ID="local:$PLUGIN_STEM"
  PLUGIN_SLUG="local_$PLUGIN_STEM"
  PLUGIN_ID_Q="$(printf '%s' "$PLUGIN_ID" | sed 's/:/%3A/g')"
  MCP_ECHO="local_${PLUGIN_STEM}__echo"
  PLUGIN_SKILL_URI="skill://${PLUGIN_SLUG}/test-skill/SKILL.md"

  # --- P18: plugin install (local) ----------------------------------------------
  INSTALL_BODY="$(jq -n --arg src "$PLUGIN_ABS" --arg up "$STUB_URL" \
    '{source: $src, settings: {upstream_url: $up, api_key: "smoke-local-key", behavior: "ok"}}')"
  admin_req POST /plugins "$INSTALL_BODY"
  check_status P18 "plugin install" 200
  check_jq P18 "plugin install" ".status == \"active\" and .id == \"$PLUGIN_ID\" and .plugin_key == \"$PLUGIN_ID\" and .slug == \"$PLUGIN_SLUG\" and .source == \"local\" and .contract == \"atomic-router:provider@0.4.0\" and .hosts == [\"127.0.0.1\"] and .status_error == null"
  check_stub_hits P18 "plugin install" install 1
  record_pass P18 "plugin install (200, active, stub install_hits=1)"

  # --- P19: plugin describe -----------------------------------------------------
  admin_req GET "/plugins/$PLUGIN_ID_Q"
  check_status P19 "plugin describe" 200
  check_jq P19 "plugin describe" "
    .plugin.id == \"$PLUGIN_ID\" and .plugin.status == \"active\" and
    .descriptor.contract == \"atomic-router:provider@0.4.0\" and
    .descriptor.hosts == [\"127.0.0.1\"] and
    (.descriptor.models | length) == 6 and
    ([.descriptor.models[] | select(.declared_name == \"test-chat\" and .surface == \"chat\" and .capabilities == [\"streaming\",\"tools\"])] | length) == 1 and
    ([.descriptor.models[] | select(.declared_name == \"test-embed\" and .surface == \"embedding\")] | length) == 1 and
    ([.descriptor.models[] | select(.declared_name == \"test-decide\" and .surface == \"decision\")] | length) == 1 and
    ([.descriptor.models[] | select(.declared_name == \"test-tts\" and .surface == \"audio_tts\")] | length) == 1 and
    ([.descriptor.models[] | select(.declared_name == \"test-stt\" and .surface == \"audio_stt\")] | length) == 1 and
    ([.descriptor.models[] | select(.declared_name == \"test-realtime\" and .surface == \"realtime\")] | length) == 1 and
    (.descriptor.entries | length) == 2 and
    ([.descriptor.entries[] | select(.manifest.name == \"echo\" and .kind == \"tool\")] | length) == 1 and
    ([.descriptor.entries[] | select(.manifest.name == \"image\" and .kind == \"media\")] | length) == 1 and
    (.descriptor.skills | length) == 1 and .descriptor.skills[0].name == \"test-skill\" and
    (.settings | length) == 4 and
    ([.settings[] | select(.name == \"upstream_url\" and .kind == \"url\")] | length) == 1 and
    ([.settings[] | select(.name == \"api_key\" and .kind == \"secret\" and .required == true)] | length) == 1 and
    ([.settings[] | select(.name == \"behavior\")] | length) == 1 and
    ([.settings[] | select(.name == \"tool_name\")] | length) == 1"
  record_pass P19 "plugin describe (6 models, 2 entries, test-skill, 4 settings)"

  # --- P20: catalog views -------------------------------------------------------
  admin_req GET /models
  check_status P20 "admin models" 200
  check_jq P20 "admin models" '.items | map(.name) | sort == ["test-chat","test-decide","test-embed","test-realtime","test-stt","test-tts"]'
  admin_req GET /tools
  check_status P20 "admin tools" 200
  check_jq P20 "admin tools" '.items | map(.local_name) | sort == ["echo","image"]'
  admin_req GET '/tools/search?q=echo'
  check_status P20 "admin tools search" 200
  check_jq P20 "admin tools search" ".items[0].name == \"$MCP_ECHO\""
  admin_req GET /settings
  check_status P20 "admin settings" 200
  check_jq P20 "admin settings" "
    (.items | length) == 4 and
    ([.items[] | select(.name == \"api_key\" and .value == \"••••\")] | length) == 1 and
    ([.items[] | select(.name == \"upstream_url\" and .value == \"$STUB_URL\")] | length) == 1 and
    ([.items[] | select(.name == \"behavior\" and .value == \"ok\")] | length) == 1"
  record_pass P20 "catalog views (models 6, tools echo+image, search, settings masked api_key)"

  # --- P21: settings hot path ---------------------------------------------------
  admin_req PUT "/settings/$PLUGIN_ID_Q/behavior" '{"value":"ok"}'
  check_status P21 "setting PUT" 200
  check_jq P21 "setting PUT" '.value == "ok"'
  admin_req POST "/plugins/$PLUGIN_ID_Q/refresh" '{}'
  check_status P21 "plugin refresh" 200
  check_jq P21 "plugin refresh" '.status == "active"'
  check_stub_hits P21 "plugin refresh" install 1
  record_pass P21 "settings hot path (PUT behavior ok, refresh active, install_hits still 1)"

  # --- P22: data models ---------------------------------------------------------
  data_req GET /v1/models
  check_status P22 "data models" 200
  check_jq P22 "data models" '
    .object == "list" and
    (.data | map(.id)) == ["test-chat","test-decide","test-embed","test-realtime","test-stt","test-tts"] and
    (.data | all(.object == "model" and .owned_by == "atomic-router"))'
  req_begin
  printf 'x-api-key: any\n' > "$EXTRA_HEADERS_FILE"
  http_do GET "$DATA_URL/v1/models"
  check_status P22 "data models anthropic" 200
  check_jq P22 "data models anthropic" '
    (.data | map(.id)) == ["test-chat","test-decide","test-embed","test-realtime","test-stt","test-tts"] and
    .has_more == false'
  record_pass P22 "data models (6 ids OpenAI + Anthropic shapes)"

  # --- P23: chat non-stream -----------------------------------------------------
  data_req POST /v1/chat/completions '{"model":"test-chat","messages":[{"role":"user","content":"hi"}],"stream":false}'
  check_status P23 "chat non-stream" 200
  check_jq P23 "chat non-stream" '
    .object == "chat.completion" and .model == "test-chat" and
    .choices[0].message.role == "assistant" and
    .choices[0].message.content == "hello" and
    .choices[0].finish_reason == "stop"'
  check_stub_hits P23 "chat non-stream" chat 1
  record_pass P23 "chat non-stream (200 hello, stop, stub chat hits=1)"

  # --- P24: chat stream ---------------------------------------------------------
  data_req POST /v1/chat/completions '{"model":"test-chat","messages":[{"role":"user","content":"hi"}],"stream":true}'
  check_status P24 "chat stream" 200
  check_header_contains P24 "chat stream" content-type text/event-stream
  check_contains P24 "chat stream" 'data: [DONE]'
  sed -n 's/^data: //p' "$BODY_FILE" | grep -v '^\[DONE\]' > "$WORK/events.jsonl" || true
  if ! jq -s '.' "$WORK/events.jsonl" > "$WORK/events.json" 2>/dev/null; then
    fail_now P24 "chat stream SSE frames are not JSON: $(body_snippet)"
  fi
  check_jq P24 "chat stream content" '[.[].choices[0].delta.content // ""] | join("") == "hello"' "$WORK/events.json"
  check_jq P24 "chat stream finish" '[.[] | select(.choices[0].finish_reason == "stop")] | length >= 1 and all(.object == "chat.completion.chunk" and .model == "test-chat")' "$WORK/events.json"
  check_stub_hits P24 "chat stream" chat 2
  record_pass P24 "chat stream (SSE hello, finish stop, [DONE], stub chat hits=2)"

  # --- P25: Responses -----------------------------------------------------------
  data_req POST /v1/responses '{"model":"test-chat","input":"hi","stream":false}'
  check_status P25 "responses" 200
  check_jq P25 "responses" '.object == "response" and .status == "completed"'
  check_contains P25 "responses" 'hello'
  check_stub_hits P25 "responses" chat 3
  record_pass P25 "responses (200 completed, hello)"

  # --- P26: Anthropic Messages --------------------------------------------------
  data_req POST /v1/messages '{"model":"test-chat","max_tokens":64,"messages":[{"role":"user","content":"hi"}],"stream":false}'
  check_status P26 "messages" 200
  check_jq P26 "messages" '.type == "message" and .content[0].type == "text" and .content[0].text == "hello"'
  check_stub_hits P26 "messages" chat 4
  record_pass P26 "messages (200 type=message, text hello)"

  # --- P27: Embeddings ----------------------------------------------------------
  data_req POST /v1/embeddings '{"model":"test-embed","input":"hi"}'
  check_status P27 "embeddings" 200
  check_jq P27 "embeddings" '.data[0].embedding == [0.1, 0.2]'
  check_stub_hits P27 "embeddings" embedding 1
  record_pass P27 "embeddings (200 [0.1,0.2], stub embedding hits=1)"

  # --- P28: Decisions -----------------------------------------------------------
  data_req POST /v1/decisions '{"model":"test-decide","state":{"balance":10},"questions":[{"id":"q1","prompt":"approve?","options":[{"value":"yes"},{"value":"no"}]}]}'
  check_status P28 "decisions" 200
  check_jq P28 "decisions" '(has("schema") | not) and .answers == [] and .usage.measures.requests == 1'
  check_stub_hits P28 "decisions" decision 1
  record_pass P28 "decisions (200 answers=[], measures.requests=1, no schema)"

  # --- P29: Audio TTS -----------------------------------------------------------
  data_req POST /v1/audio/speech '{"model":"test-tts","input":"hi","voice":"alloy","response_format":"wav"}'
  check_status P29 "audio tts" 200
  check_header_eq P29 "audio tts" content-type 'audio/wav'
  if ! printf 'hello' | cmp -s - "$BODY_FILE"; then
    fail_now P29 "audio tts body is not the decoded audio bytes"
  fi
  check_stub_hits P29 "audio tts" audio_tts 1
  record_pass P29 "audio tts (200 audio/wav hello, stub audio_tts hits=1)"

  # --- P30: Audio STT -----------------------------------------------------------
  printf 'RIFFdata' > "$WORK/synthetic.wav"
  : > "$BODY_FILE"
  : > "$HEADERS_FILE"
  HTTP_STATUS="$(curl -sS --max-time 25 -o "$BODY_FILE" -D "$HEADERS_FILE" -w '%{http_code}' \
    -F 'model=test-stt' -F "file=@$WORK/synthetic.wav;type=audio/wav" \
    "$DATA_URL/v1/audio/transcriptions" 2>"$WORK/curl.err")" || HTTP_STATUS="000"
  if [ "$VERBOSE" = "1" ]; then printf '  > POST %s/v1/audio/transcriptions -> %s\n' "$DATA_URL" "$HTTP_STATUS"; fi
  check_status P30 "audio stt" 200
  check_jq P30 "audio stt" '.text == "hello"'
  check_stub_hits P30 "audio stt" audio_stt 1
  record_pass P30 "audio stt (200 text hello, stub audio_stt hits=1)"

  # --- P31: Images (media entry) ------------------------------------------------
  data_req POST /v1/images/generations '{"model":"image","prompt":"a red bicycle","n":1,"size":"512x512"}'
  check_status P31 "images" 200
  check_jq P31 "images" '.created | type == "number"'
  check_jq P31 "images" '.data == [{"url": "https://example.invalid/red.jpg"}]'
  check_stub_hits P31 "images" media 1
  record_pass P31 "images (200 created int, data url, stub media hits=1)"

  # --- P32: MCP with catalog ----------------------------------------------------
  mcp_call tools/call '{"name":"search_tool","arguments":{"query":"echo"}}' search_tool
  check_status P32 "mcp search_tool" 200
  mcp_parse
  check_jq P32 "mcp search_tool" '.result.isError == false' "$WORK/mcp.json"
  jq -r '.result.content[0].text' "$WORK/mcp.json" > "$WORK/tool_result.json"
  check_jq P32 "mcp search_tool result" ".results[0].name == \"$MCP_ECHO\"" "$WORK/tool_result.json"
  mcp_call tools/call '{"name":"admin_plugins_list","arguments":{}}' admin_plugins_list
  check_status P32 "mcp admin_plugins_list" 200
  mcp_parse
  check_jq P32 "mcp admin_plugins_list" '.result.isError == false' "$WORK/mcp.json"
  jq -r '.result.content[0].text' "$WORK/mcp.json" > "$WORK/tool_result.json"
  check_jq P32 "mcp admin_plugins_list result" ".items[0].id == \"$PLUGIN_ID\"" "$WORK/tool_result.json"
  mcp_call resources/list '{}' ''
  check_status P32 "mcp resources/list with plugin" 200
  mcp_parse
  check_jq P32 "mcp resources 5" "
    (.result.resources | length) == 5 and
    ([.result.resources[].uri] | index(\"$PLUGIN_SKILL_URI\") != null) and
    ([.result.resources[].uri] | index(\"skill://router/atomic-router/SKILL.md\") != null)" "$WORK/mcp.json"
  record_pass P32 "MCP with catalog (search_tool echo, admin_plugins_list, 5 skill resources)"

  # --- P33: Records -------------------------------------------------------------
  REC_DEADLINE=$(( $(date +%s) + 5 ))
  while :; do
    admin_req GET '/records?limit=50'
    check_status P33 "records list" 200
    if jq -e '.counts.requests == 9 and (.items | length) == 9' "$BODY_FILE" >/dev/null 2>&1; then break; fi
    if [ "$(date +%s)" -ge "$REC_DEADLINE" ]; then
      fail_now P33 "records: expected 9 within 5s, got counts=$(jq -c '.counts.requests' "$BODY_FILE" 2>/dev/null) items=$(jq -c '.items | length' "$BODY_FILE" 2>/dev/null)"
    fi
    sleep 0.2
  done
  check_jq P33 "records all ok" '.items | length == 9 and all(.status == "ok")'
  REC_ID="$(jq -r '.items[0].id' "$BODY_FILE")"
  admin_req GET "/records/$REC_ID"
  check_status P33 "record detail" 200
  check_jq P33 "record detail" ".request.id == \"$REC_ID\" and (.attempts | length) >= 1"
  admin_req GET '/records?limit=10&format=csv'
  check_status P33 "records csv" 200
  check_header_contains P33 "records csv" content-type text/csv
  record_pass P33 "records (9 ok, detail with attempts, CSV text/csv)"

  # --- P34: Analytics -----------------------------------------------------------
  AN_DEADLINE=$(( $(date +%s) + 5 ))
  while :; do
    admin_req GET '/analytics?source=requests&range=24h&bucket=none'
    check_status P34 "analytics" 200
    if jq -e '.totals.requests == 9' "$BODY_FILE" >/dev/null 2>&1; then break; fi
    if [ "$(date +%s)" -ge "$AN_DEADLINE" ]; then
      fail_now P34 "analytics totals never reached 9 within 5s: $(body_snippet)"
    fi
    sleep 0.2
  done
  check_jq P34 "analytics base" '.source == "requests" and .totals.requests == 9 and (.rows | length) >= 1'
  admin_req GET '/analytics?source=requests&range=24h&bucket=none&group_by=model'
  check_status P34 "analytics group_by=model" 200
  check_jq P34 "analytics per-model rows" '.rows | length >= 1 and (map(select(.model != null)) | length) >= 1'
  admin_req GET '/analytics?source=requests&range=24h&bucket=none&format=csv'
  check_status P34 "analytics csv" 200
  check_header_contains P34 "analytics csv" content-type text/csv
  record_pass P34 "analytics (requests=9, per-model rows, CSV text/csv)"

  # --- P35: Metrics after traffic ----------------------------------------------
  req_begin
  http_do GET "$ADMIN_URL/metrics"
  check_status P35 "metrics after traffic" 200
  check_contains P35 "metrics after traffic" 'atomic_router_plugins 1'
  check_contains P35 "metrics after traffic" 'atomic_router_entries 2'
  check_contains P35 "metrics after traffic" 'atomic_router_requests_total{kind="chat"}'
  check_contains P35 "metrics after traffic" 'atomic_router_request_errors_total 0'
  record_pass P35 "metrics after traffic (plugins 1, entries 2, requests_total chat, errors 0)"

  # --- P36: connect CLI ---------------------------------------------------------
  CONNECT_RC=0
  env -i PATH="$PATH" HOME="$HOME_DIR" TMPDIR="$TMP_DIR" \
    "$BINARY_ABS" --config "$CONFIG" connect > "$WORK/connect.out" 2> "$WORK/connect.err" || CONNECT_RC=$?
  if [ "$CONNECT_RC" != "0" ]; then
    fail_now P36 "connect exit $CONNECT_RC: $(tr '\n' ' ' < "$WORK/connect.err")"
  fi
  for needle in "Data plane:   http://$DATA_ADDR" "MCP:          http://$MCP_ADDR/mcp" "Admin UI:     http://$ADMIN_ADDR/"; do
    if ! grep -qF -- "$needle" "$WORK/connect.out"; then
      fail_now P36 "connect output missing [$needle]: $(head -c 800 "$WORK/connect.out" | tr '\n' ' ')"
    fi
  done
  record_pass P36 "connect CLI (exit 0, live Data/MCP/Admin UI URLs)"

  # --- P37: Realtime (opt-in) ---------------------------------------------------
  if [ "$WITH_REALTIME" = "1" ]; then
    WS_RC=0
    WS_OUT="$("$PYTHON" "$SCRIPT_DIR/e2e_smoke_stub.py" --ws-client "ws://$DATA_ADDR/v1/realtime?model=test-realtime" 2> "$WORK/ws.err")" || WS_RC=$?
    if [ "$WS_RC" != "0" ]; then
      fail_now P37 "ws probe exit $WS_RC out=$WS_OUT err=$(tr '\n' ' ' < "$WORK/ws.err")"
    fi
    printf '%s\n' "$WS_OUT" > "$WORK/ws.json"
    check_jq P37 "ws probe" '.status == 101 and (.request_id | length) > 0 and .text == "{\"type\":\"session.created\",\"session\":{\"id\":\"sess_1\"}}" and .close_code == 1000' "$WORK/ws.json"
    check_stub_hits P37 "ws probe" realtime 1
    RT_DEADLINE=$(( $(date +%s) + 5 ))
    while :; do
      admin_req GET '/records?kind=realtime&limit=10'
      check_status P37 "realtime record" 200
      if jq -e '.items | length >= 1 and all(.status == "ok")' "$BODY_FILE" >/dev/null 2>&1; then break; fi
      if [ "$(date +%s)" -ge "$RT_DEADLINE" ]; then
        fail_now P37 "realtime record not ok within 5s: $(body_snippet)"
      fi
      sleep 0.2
    done
    record_pass P37 "realtime (101, event relayed, close 1000, record ok)"
  else
    record_skip P37 "realtime (--with-realtime not set)"
  fi
fi

# --- P38: graceful stop ----------------------------------------------------------
HITS_BEFORE_STOP="$(stub_hits_signature)"
kill -TERM "$ROUTER_PID"
STOP_DEADLINE=$(( $(date +%s) + SHUTDOWN_GRACE ))
RC=0
while pid_alive "$ROUTER_PID"; do
  if [ "$(date +%s)" -ge "$STOP_DEADLINE" ]; then
    kill -KILL "$ROUTER_PID" 2>/dev/null || true
    wait "$ROUTER_PID" 2>/dev/null || true
    ROUTER_PID=""
    fail_now P38 "router did not exit within ${SHUTDOWN_GRACE}s of SIGTERM"
  fi
  sleep 0.1
done
wait "$ROUTER_PID" || RC=$?
ROUTER_PID=""
if [ "$RC" != "0" ]; then
  fail_now P38 "router exit status $RC after SIGTERM (expected 0)"
fi
if [ -e "$MANAGED/run.json" ]; then
  fail_now P38 "run.json still exists after shutdown"
fi
if [ ! -f "$MANAGED/admin.token" ]; then
  fail_now P38 "admin.token missing after shutdown"
fi
if [ "$(file_mode "$MANAGED/admin.token")" != "600" ]; then
  fail_now P38 "admin.token mode expected 600 after shutdown got $(file_mode "$MANAGED/admin.token")"
fi
if grep -qF 'panicked at' "$ROUTER_STDERR"; then
  fail_now P38 "router stderr contains a panic: $(grep -F -A2 'panicked at' "$ROUTER_STDERR" | tr '\n' ' ')"
fi
if grep -q ' ERROR ' "$ROUTER_STDERR"; then
  fail_now P38 "router stderr contains ERROR: $(grep ' ERROR ' "$ROUTER_STDERR" | head -n 3 | tr '\n' ' ')"
fi
if [ "$(stub_hits_signature)" != "$HITS_BEFORE_STOP" ]; then
  fail_now P38 "stub hits changed during shutdown: $HITS_BEFORE_STOP -> $(stub_hits_signature)"
fi
record_pass P38 "graceful stop (SIGTERM exit 0, run.json removed, token 600, no panic/ERROR)"

# --- P39: zero-egress assertion --------------------------------------------------
if [ "$REQUIRE_LOOPBACK_ONLY" = "1" ]; then
  IFACES=""
  if command -v ip >/dev/null 2>&1; then
    IFACES="$(ip -o link show | awk -F': ' '{print $2}' | sed 's/@.*//' | sort | tr '\n' ' ' | sed 's/ *$//')"
  elif [ -d /sys/class/net ]; then
    IFACES="$(for f in /sys/class/net/*; do basename "$f"; done | sort | tr '\n' ' ' | sed 's/ *$//')"
  else
    IFACES="$(ifconfig -l 2>/dev/null | tr ' ' '\n' | sort | tr '\n' ' ' | sed 's/ *$//')"
  fi
  if [ "$IFACES" != "lo" ]; then
    fail_now P39 "--require-loopback-only: interfaces are [$IFACES], expected only [lo]"
  fi
  EGRESS_PROOF="netns"
fi
if ! grep -qF 'default = []' "$CONFIG" || ! grep -qF 'enabled = false' "$CONFIG"; then
  fail_now P39 "config is not structurally zero-egress (default=[] / update enabled=false)"
fi
if [ "$PROFILE" = "full" ]; then
  EXPECTED_HITS='{"install":1,"chat":4,"embedding":1,"decision":1,"audio_tts":1,"audio_stt":1,"media":1}'
  if [ "$WITH_REALTIME" = "1" ]; then
    EXPECTED_HITS='{"install":1,"chat":4,"embedding":1,"decision":1,"audio_tts":1,"audio_stt":1,"media":1,"realtime":1}'
  fi
  ACTUAL_HITS="$(stub_hits_signature)"
  if [ "$(printf '%s' "$ACTUAL_HITS" | jq -S -c .)" != "$(printf '%s' "$EXPECTED_HITS" | jq -S -c .)" ]; then
    fail_now P39 "stub hit map mismatch: expected $EXPECTED_HITS got $ACTUAL_HITS"
  fi
  record_pass P39 "zero egress (egress-proof=$EGRESS_PROOF, exact stub hits $ACTUAL_HITS)"
else
  record_pass P39 "zero egress (egress-proof=$EGRESS_PROOF, structural: no plugins/keys/updates)"
fi

# --- final summary ---------------------------------------------------------------
END_TS="$(now_s)"
ELAPSED="$(awk -v a="$START_TS" -v b="$END_TS" 'BEGIN { printf "%.1f", b - a }')"
if [ "$SKIPPED" -gt 0 ]; then
  FINAL="smoke: $PASSED passed, $FAILED failed, $ELAPSED s, egress-proof=$EGRESS_PROOF, $SKIPPED skipped"
else
  FINAL="smoke: $PASSED passed, $FAILED failed, $ELAPSED s, egress-proof=$EGRESS_PROOF"
fi
write_summary "**$FINAL**"
printf '%s\n' "$FINAL"
