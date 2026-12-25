#!/bin/sh
# atomic-router installer (D152).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
#
# Environment:
#   ATOMIC_ROUTER_VERSION       release tag to install (default: latest)
#   ATOMIC_ROUTER_INSTALL_DIR   install directory (default: $HOME/.local/bin)
#   ATOMIC_ROUTER_GITHUB_TOKEN  GitHub token for private forks (sent only to github.com)
#   ATOMIC_ROUTER_START_TIMEOUT seconds to wait for run.json after service install (default: 30)
#   ATOMIC_ROUTER_NO_SERVICE=1  skip service install
# HOME must be set: config, run.json and the login service live under $HOME.
set -eu

REPO="aimlapi/atomic-router"
BIN_NAME="atomic-router"

info() {
  printf '%s\n' "$*"
}

die() {
  printf 'install.sh: error: %s\n' "$*" >&2
  exit 1
}

tmp_dir=""
cleanup() {
  if [ -n "$tmp_dir" ] && [ -d "$tmp_dir" ]; then
    rm -rf "$tmp_dir"
  fi
}
trap cleanup EXIT HUP INT TERM

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case "$os" in
    Linux)
      case "$arch" in
        x86_64 | amd64) printf '%s\n' "x86_64-unknown-linux-gnu" ;;
        *) return 1 ;;
      esac
      ;;
    Darwin)
      case "$arch" in
        x86_64) printf '%s\n' "x86_64-apple-darwin" ;;
        arm64 | aarch64) printf '%s\n' "aarch64-apple-darwin" ;;
        *) return 1 ;;
      esac
      ;;
    *) return 1 ;;
  esac
}

unsupported_platform() {
  os=$(uname -s)
  arch=$(uname -m)
  case "$os" in
    MINGW* | MSYS* | CYGWIN* | Windows_NT)
      die "Windows is not supported natively; use WSL (Linux x86_64)"
      ;;
  esac
  die "unsupported platform: ${os} ${arch}; supported: Linux x86_64, macOS x86_64, macOS arm64"
}

sha256_hex() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print tolower($1) }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print tolower($1) }'
  else
    die "neither sha256sum nor shasum is available; cannot verify the download"
  fi
}

curl_fetch() {
  progress="$1"
  shift
  if [ -n "$progress" ]; then
    curl -fsSL "$progress" "$@"
  else
    curl -fsSL "$@"
  fi
}

download() {
  dl_url="$1"
  dl_dest="$2"
  dl_label="$3"
  info "Downloading ${dl_label} ..."
  dl_progress=""
  if [ -t 2 ]; then
    dl_progress="--progress-bar"
  fi
  if [ -n "${ATOMIC_ROUTER_GITHUB_TOKEN:-}" ]; then
    curl_fetch "$dl_progress" -H "Authorization: Bearer ${ATOMIC_ROUTER_GITHUB_TOKEN}" -o "$dl_dest" "$dl_url" ||
      die "download failed: ${dl_url}"
  else
    curl_fetch "$dl_progress" -o "$dl_dest" "$dl_url" || die "download failed: ${dl_url}"
  fi
}

verify_checksum() {
  sums="$1"
  file="$2"
  name="$3"
  expected=$(awk -v f="$name" '{
    n = $2
    sub(/^\*/, "", n)
    if (n == f) { print tolower($1); exit }
  }' "$sums")
  [ -n "$expected" ] || die "no checksum for ${name} in SHA256SUMS"
  actual=$(sha256_hex "$file")
  if [ "$actual" != "$expected" ]; then
    die "checksum mismatch for ${name}: expected ${expected}, got ${actual}"
  fi
}

target=$(detect_target) || unsupported_platform
asset="${BIN_NAME}-${target}.tar.gz"

if [ -n "${ATOMIC_ROUTER_VERSION:-}" ]; then
  base_url="https://github.com/${REPO}/releases/download/${ATOMIC_ROUTER_VERSION}"
else
  base_url="https://github.com/${REPO}/releases/latest/download"
fi

if [ -z "${HOME:-}" ]; then
  die "HOME is not set; atomic-router stores config, run.json and the login service under \$HOME (set HOME before running install.sh)"
fi
if [ -n "${ATOMIC_ROUTER_INSTALL_DIR:-}" ]; then
  install_dir="$ATOMIC_ROUTER_INSTALL_DIR"
else
  install_dir="${HOME}/.local/bin"
fi
start_timeout="${ATOMIC_ROUTER_START_TIMEOUT:-30}"
case "$start_timeout" in
  '' | *[!0-9]*)
    die "ATOMIC_ROUTER_START_TIMEOUT must be a positive integer (seconds), got '${start_timeout}'"
    ;;
esac
if [ "$start_timeout" -le 0 ]; then
  die "ATOMIC_ROUTER_START_TIMEOUT must be a positive integer (seconds), got '${start_timeout}'"
fi

tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/atomic-router-install.XXXXXX") ||
  die "cannot create a temporary directory"
tarball="${tmp_dir}/${asset}"
sums="${tmp_dir}/SHA256SUMS"

download "${base_url}/${asset}" "$tarball" "$asset"
download "${base_url}/SHA256SUMS" "$sums" "SHA256SUMS"
info "Verifying checksum ..."
verify_checksum "$sums" "$tarball" "$asset"

extract_dir="${tmp_dir}/extract"
mkdir -p "$extract_dir" || die "cannot create a temporary directory"
tar -xzf "$tarball" -C "$extract_dir" || die "cannot extract ${asset}"
[ -f "${extract_dir}/${BIN_NAME}" ] || die "${asset} does not contain ${BIN_NAME}"

info "Installing ${BIN_NAME} to ${install_dir}/${BIN_NAME} ..."
if ! mkdir -p "$install_dir" 2>/dev/null; then
  die "cannot create install directory ${install_dir}; set ATOMIC_ROUTER_INSTALL_DIR to a writable directory"
fi

staged="${install_dir}/.${BIN_NAME}.install.$$"
if ! install -m 0755 "${extract_dir}/${BIN_NAME}" "$staged" 2>/dev/null; then
  rm -f "$staged" 2>/dev/null || true
  die "cannot write to install directory ${install_dir}; set ATOMIC_ROUTER_INSTALL_DIR to a writable directory"
fi
if ! mv -f "$staged" "${install_dir}/${BIN_NAME}" 2>/dev/null; then
  rm -f "$staged" 2>/dev/null || true
  die "cannot install into ${install_dir}; set ATOMIC_ROUTER_INSTALL_DIR to a writable directory"
fi

if ! installed_version=$("${install_dir}/${BIN_NAME}" --version 2>&1); then
  die "${install_dir}/${BIN_NAME} --version failed: ${installed_version}"
fi
[ -n "$installed_version" ] || die "${install_dir}/${BIN_NAME} --version printed nothing"

info "Installed ${installed_version} to ${install_dir}/${BIN_NAME}"

cfg_path="${HOME}/.atomic-router/config.toml"
managed_dir="${HOME}/.atomic-router"
log_dir="${managed_dir}/logs"

# config_value <section> <key>: the string value of `key` in `[section]` of config.toml
# (empty when the file/key is absent).
config_value() {
  want_section="$1"
  want_key="$2"
  [ -f "$cfg_path" ] || return 0
  awk -v want_section="$want_section" -v want_key="$want_key" '
    /^[[:space:]]*\[/ {
      line = $0
      sub(/#.*/, "", line)
      gsub(/[[:space:]]/, "", line)
      section = line
      next
    }
    section == "[" want_section "]" {
      line = $0
      sub(/#.*/, "", line)
      if (line ~ "^[[:space:]]*" want_key "[[:space:]]*=") {
        sub(/^[^=]*=[[:space:]]*/, "", line)
        sub(/[[:space:]]*$/, "", line)
        if (substr(line, 1, 1) == "\"") {
          sub(/^"/, "", line)
          sub(/"$/, "", line)
        }
        print line
        exit
      }
    }' "$cfg_path" 2>/dev/null
}

if [ -f "$cfg_path" ]; then
  configured_managed_dir=$(config_value paths managed_dir)
  tilde_prefix=$(printf '%s/' '~')
  case "$configured_managed_dir" in
    "~") managed_dir="${HOME}" ;;
    "$tilde_prefix"*)
      managed_dir="${HOME}/${configured_managed_dir#"$tilde_prefix"}"
      ;;
    /*) managed_dir="$configured_managed_dir" ;;
  esac
  log_dir="${managed_dir}/logs"
fi
run_json="${managed_dir}/run.json"

# json_field <name>: the string field from run.json (empty when absent).
json_field() {
  [ -f "$run_json" ] || return 0
  sed -n 's/.*"'"$1"'"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$run_json" | head -n 1
}

# display_path <path>: `~/...` when under HOME, else the path unchanged.
display_path() {
  case "$1" in
    "${HOME}"/*) printf '%s/%s' '~' "${1#"${HOME}"/}" ;;
    *) printf '%s' "$1" ;;
  esac
}

# url_for <host:port>: `http://host:port`, wildcard binds mapped to loopback.
url_for() {
  url_addr="$1"
  url_host="${url_addr%:*}"
  url_port="${url_addr##*:}"
  case "$url_host" in
    0.0.0.0) url_host="127.0.0.1" ;;
    "::" | "[::]") url_host="[::1]" ;;
  esac
  printf 'http://%s:%s' "$url_host" "$url_port"
}

fell_back=0
warn_fallback() {
  key="$1"
  bound="$2"
  configured=$(config_value listen "$key")
  [ -n "$configured" ] || return 0
  configured_port="${configured##*:}"
  bound_port="${bound##*:}"
  if [ "$configured_port" != "0" ] && [ "$configured_port" != "$bound_port" ]; then
    fell_back=1
    info "WARNING: configured ${key} port ${configured_port} was unavailable — the router fell back to ${bound_port} (configured ${configured}, bound ${bound})"
  fi
}

service_ok=0
service_running=0
exit_status=0

if [ "${ATOMIC_ROUTER_NO_SERVICE:-}" = "1" ]; then
  info "Skipping service installation (ATOMIC_ROUTER_NO_SERVICE=1)"
  info "  Start the router:  ${install_dir}/${BIN_NAME}"
  info "  Install service:   ${install_dir}/${BIN_NAME} service install"
else
  info "Starting service ..."
  if "${install_dir}/${BIN_NAME}" service install; then
    info "Service installed and started (runs now and on every login)"
    service_ok=1
  else
    exit_status=1
    info "Service installation failed (no launchd/systemd?); the router is not running:"
    info "  Start it manually: ${install_dir}/${BIN_NAME}"
    info "  Retry install:     ${install_dir}/${BIN_NAME} service install"
  fi
  if [ "$service_ok" = "1" ]; then
    # Wait briefly for the running service to write run.json (the actual bound addresses).
    wait_tenths=$(( start_timeout * 10 ))
    waited=0
    while [ "$waited" -lt "$wait_tenths" ]; do
      [ -f "$run_json" ] && break
      sleep 0.1
      waited=$((waited + 1))
    done
    data_addr=$(json_field data)
    mcp_addr=$(json_field mcp)
    admin_addr=$(json_field admin)
    if [ -n "$data_addr" ] && [ -n "$mcp_addr" ] && [ -n "$admin_addr" ]; then
      service_running=1
      info "Service is running — live addresses:"
      info "  Data plane:   $(url_for "$data_addr")"
      info "  MCP endpoint: $(url_for "$mcp_addr")/mcp"
      info "  Admin UI:     $(url_for "$admin_addr")/"
      warn_fallback data "$data_addr"
      warn_fallback mcp "$mcp_addr"
      warn_fallback admin "$admin_addr"
      if [ "$fell_back" = "1" ]; then
        info "WARNING: a configured port was busy; the live URLs above are the bound ones (see ${run_json} and \`atomic-router connect\`)."
      fi
      info "  Admin token:  $(display_path "$managed_dir")/admin.token"
      info "  Client key:   any value, e.g. atomic-router-local — see \`atomic-router connect\`"
    else
      exit_status=1
      info "Service is installed but the router is not answering yet (no ${run_json} after ${start_timeout}s)."
      info "  It may still be starting or crash-looping; check the log:"
      info "  $(display_path "$log_dir")/atomic-router.err.log"
      info "  Live URLs appear in ${run_json} and \`atomic-router connect\` once it answers."
    fi
  fi
  info "Service status:"
  "${install_dir}/${BIN_NAME}" service status || true
  info "  Uninstall service: ${install_dir}/${BIN_NAME} service uninstall"
fi

if [ "$service_running" = "1" ]; then
  info ""
  info "Next steps:"
  info "  Connect a client:  atomic-router connect"
  info "  Admin token:       $(display_path "$managed_dir")/admin.token"
  info "  Config:            $(display_path "$cfg_path")"
  info "  Plugin keys:       https://github.com/aimlapi/atomic-router/blob/main/docs/keys-needed.md"
  info "  Router skill:      skill://router/atomic-router/SKILL.md"
  info "  Stop the service:  atomic-router service stop"
  info "  Uninstall service: ${install_dir}/${BIN_NAME} service uninstall"
elif [ "$service_ok" = "1" ]; then
  info ""
  info "Next steps:"
  info "  Service status:    ${install_dir}/${BIN_NAME} service status"
  info "  Check the log:     $(display_path "$log_dir")/atomic-router.err.log"
  info "  Config:            $(display_path "$cfg_path")"
  info "  Live URLs later:   atomic-router connect"
  info "  Plugin keys:       https://github.com/aimlapi/atomic-router/blob/main/docs/keys-needed.md"
  info "  Router skill:      skill://router/atomic-router/SKILL.md"
else
  info ""
  info "Next steps:"
  info "  Start the router:  ${install_dir}/${BIN_NAME}   (first boot writes $(display_path "$cfg_path"))"
  info "  Admin UI:          http://127.0.0.1:8789/   (token: $(display_path "$managed_dir")/admin.token)"
  info "  MCP endpoint:      http://127.0.0.1:8788/mcp"
  info "  Client key:        any value, e.g. atomic-router-local — see \`atomic-router connect\`"
  info "  Plugin keys:       https://github.com/aimlapi/atomic-router/blob/main/docs/keys-needed.md"
  info "  Router skill:      skill://router/atomic-router/SKILL.md"
fi
case ":${PATH:-}:" in
  *:"${install_dir}":*) ;;
  *) info "  PATH:              add ${install_dir} to your PATH to run atomic-router by name" ;;
esac

if [ "$exit_status" -ne 0 ]; then
  exit "$exit_status"
fi
