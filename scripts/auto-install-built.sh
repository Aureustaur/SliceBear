#!/usr/bin/env bash
# Copy a finished release build to the local launcher destination.
# Called by the systemd path unit; it does not build and cannot loop on itself.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${XDG_STATE_HOME:-${HOME}/.local/state}/slicebear"
pause_file="${state}/auto-install.paused"
log_file="${state}/auto-install.log"
lock_file="${state}/auto-install.lock"
install_dir="${SLICEBEAR_INSTALL_DIR:-${HOME}/.local/bin}"

mkdir -p "${state}"
exec >>"${log_file}" 2>&1

if [ -e "${pause_file}" ]; then
    echo "[$(date -Is)] release build changed; install paused"
    exit 0
fi

# Wait until the linker has stopped writing any of the three binaries.
previous=""
for _ in 1 2 3; do
    current="$(stat -c '%s:%Y' "${root}/target/release/slicebear-ui" "${root}/target/release/slicebear" \
        "${root}/target/release/slicebear-import" 2>/dev/null || true)"
    if [ "${current}" = "${previous}" ]; then
        break
    fi
    previous="${current}"
    sleep 1
done

exec 8>"${lock_file}"
flock -w 120 8

source "$(dirname "${BASH_SOURCE[0]}")/install-lib.sh"

install_binary --skip-newer "${root}/target/release/slicebear-ui" "${install_dir}/slicebear-ui"
install_binary --skip-newer "${root}/target/release/slicebear" "${install_dir}/slicebear"
install_binary --skip-newer "${root}/target/release/slicebear-import" "${install_dir}/slicebear-import"
