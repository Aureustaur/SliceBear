#!/usr/bin/env bash
# Copy a finished release build to the local launcher destination.
# Called by the systemd path unit; it does not build and cannot loop on itself.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${XDG_STATE_HOME:-${HOME}/.local/state}/slicebear"
pause_file="${state}/auto-install.paused"
log_file="${state}/auto-install.log"
lock_file="${state}/auto-install.lock"
source_binary="${root}/target/release/slicebear-ui"
destination="${SLICEBEAR_INSTALL_DIR:-${HOME}/.local/bin}/slicebear-ui"

mkdir -p "${state}"
exec >>"${log_file}" 2>&1

if [ -e "${pause_file}" ]; then
    echo "[$(date -Is)] release build changed; install paused"
    exit 0
fi
if [ ! -x "${source_binary}" ]; then
    echo "[$(date -Is)] release build missing; nothing to install"
    exit 0
fi

# Wait until the linker has stopped writing the binary.
previous=""
for _ in 1 2 3; do
    current="$(stat -c '%s:%Y' "${source_binary}")"
    if [ "${current}" = "${previous}" ]; then
        break
    fi
    previous="${current}"
    sleep 1
done

exec 8>"${lock_file}"
flock -w 120 8

if cmp -s "${source_binary}" "${destination}"; then
    echo "[$(date -Is)] release build copied; local install already current"
    exit 0
fi
if [ -e "${destination}" ] && [ "${destination}" -nt "${source_binary}" ]; then
    echo "[$(date -Is)] local install is newer than the release build; skip"
    exit 0
fi

mkdir -p "$(dirname "${destination}")"
temporary="${destination}.new.$$"
trap 'rm -f "${temporary}"' EXIT
install -m755 "${source_binary}" "${temporary}"
mv -f "${temporary}" "${destination}"
echo "[$(date -Is)] installed ${destination} from release build"
