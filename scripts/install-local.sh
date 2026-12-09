#!/usr/bin/env bash
# Build the desktop app and replace the copy used by the local launcher.
#
#   scripts/install-local.sh          build and install now
#   scripts/install-local.sh --auto   build and install for an automatic trigger
#
# --auto does nothing while automatic installs are paused. The destination
# defaults to ~/.local/bin. Set SLICEBEAR_INSTALL_DIR to use another directory.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${XDG_STATE_HOME:-${HOME}/.local/state}/slicebear"
pause_file="${state}/auto-install.paused"
log_file="${state}/auto-install.log"
lock_file="${state}/auto-install.lock"
destination="${SLICEBEAR_INSTALL_DIR:-${HOME}/.local/bin}/slicebear-ui"
auto=false

if [ "${1:-}" = "--auto" ]; then
    auto=true
fi
mkdir -p "${state}"

if ${auto}; then
    exec >>"${log_file}" 2>&1
    if [ -e "${pause_file}" ]; then
        echo "[$(date -Is)] paused; build install skipped"
        exit 0
    fi
fi

# Serialize automatic and manual installs. A build can also trigger the watcher.
exec 8>"${lock_file}"
flock -w 120 8

echo "[$(date -Is)] building ${root}"
cargo build --release --locked --manifest-path "${root}/Cargo.toml" -p slicebear-ui

if cmp -s "${root}/target/release/slicebear-ui" "${destination}"; then
    echo "[$(date -Is)] local install is already current"
    exit 0
fi

mkdir -p "$(dirname "${destination}")"
temporary="${destination}.new.$$"
trap 'rm -f "${temporary}"' EXIT
install -m755 "${root}/target/release/slicebear-ui" "${temporary}"
mv -f "${temporary}" "${destination}"
echo "[$(date -Is)] installed ${destination}"
