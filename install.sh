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

download() {
  url="$1"
  dest="$2"
  if [ -n "${ATOMIC_ROUTER_GITHUB_TOKEN:-}" ]; then
    curl -fsSL -H "Authorization: Bearer ${ATOMIC_ROUTER_GITHUB_TOKEN}" -o "$dest" "$url" ||
      die "download failed: ${url}"
  else
    curl -fsSL -o "$dest" "$url" || die "download failed: ${url}"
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

if [ -n "${ATOMIC_ROUTER_INSTALL_DIR:-}" ]; then
  install_dir="$ATOMIC_ROUTER_INSTALL_DIR"
elif [ -n "${HOME:-}" ]; then
  install_dir="${HOME}/.local/bin"
else
  die "HOME is not set and ATOMIC_ROUTER_INSTALL_DIR is not set"
fi

tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/atomic-router-install.XXXXXX") ||
  die "cannot create a temporary directory"
tarball="${tmp_dir}/${asset}"
sums="${tmp_dir}/SHA256SUMS"

download "${base_url}/${asset}" "$tarball"
download "${base_url}/SHA256SUMS" "$sums"
verify_checksum "$sums" "$tarball" "$asset"

extract_dir="${tmp_dir}/extract"
mkdir -p "$extract_dir" || die "cannot create a temporary directory"
tar -xzf "$tarball" -C "$extract_dir" || die "cannot extract ${asset}"
[ -f "${extract_dir}/${BIN_NAME}" ] || die "${asset} does not contain ${BIN_NAME}"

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
info ""
info "Next steps:"
info "  Start the router:  atomic-router   (first boot writes ~/.atomic-router/config.toml)"
info "  Admin UI:          http://127.0.0.1:8789/   (token: ~/.atomic-router/admin.token)"
info "  MCP endpoint:      http://127.0.0.1:8788/mcp"
info "  Plugin keys:       https://github.com/aimlapi/atomic-router/blob/main/docs/keys-needed.md"
info "  Router skill:      skill://router/atomic-router/SKILL.md"
case ":${PATH:-}:" in
  *:"${install_dir}":*) ;;
  *) info "  PATH:              add ${install_dir} to your PATH to run atomic-router by name" ;;
esac
