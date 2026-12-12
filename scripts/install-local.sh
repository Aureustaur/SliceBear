#!/usr/bin/env bash
# Build the desktop app, the command line binary and the config importer, then
# replace the local copies.
#
#   scripts/install-local.sh          build and install now
#   scripts/install-local.sh --auto   build and install for an automatic trigger
#
# --auto does nothing while automatic installs are paused. The destination
# defaults to ~/.local/bin for slicebear-ui, slicebear and slicebear-import. Set
# SLICEBEAR_INSTALL_DIR
# to use another directory.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${XDG_STATE_HOME:-${HOME}/.local/state}/slicebear"
pause_file="${state}/auto-install.paused"
log_file="${state}/auto-install.log"
lock_file="${state}/auto-install.lock"
install_dir="${SLICEBEAR_INSTALL_DIR:-${HOME}/.local/bin}"
destination="${install_dir}/slicebear-ui"
cli_destination="${install_dir}/slicebear"
import_destination="${install_dir}/slicebear-import"
source "$(dirname "${BASH_SOURCE[0]}")/install-lib.sh"
auto=false

# Write the launcher entry and the icon the entry names. The launcher is owned by
# this script, so a reinstall keeps the icon and never leaves a second entry
# behind.
install_launcher() {
    local data_dir desktop_dir icon_dir entry icon temporary changed=0
    data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}"
    desktop_dir="${data_dir}/applications"
    icon_dir="${data_dir}/icons/hicolor/256x256/apps"
    entry="${desktop_dir}/slicebear.desktop"
    icon="${icon_dir}/slicebear.png"
    mkdir -p "${desktop_dir}" "${icon_dir}"

    if ! cmp -s "${root}/assets/slicebear-icon.png" "${icon}"; then
        temporary="${icon}.new.$$"
        install -m644 "${root}/assets/slicebear-icon.png" "${temporary}"
        mv -f "${temporary}" "${icon}"
        changed=1
    fi

    temporary="${entry}.new.$$"
    cat >"${temporary}" <<ENTRY
[Desktop Entry]
Type=Application
Name=SliceBear
Comment=Native 3D printer slicer
Exec="${destination}"
TryExec=${destination}
Icon=slicebear
Terminal=false
Categories=Graphics;3DGraphics;
StartupWMClass=slicebear
ENTRY
    if cmp -s "${temporary}" "${entry}"; then
        rm -f "${temporary}"
    else
        mv -f "${temporary}" "${entry}"
        changed=1
    fi

    # Older installs also wrote slicebear-ui.desktop, which had no icon of its own.
    rm -f "${desktop_dir}/slicebear-ui.desktop"

    if [ "${changed}" = 1 ]; then
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -f -t "${data_dir}/icons/hicolor" >/dev/null 2>&1 || true
        fi
        if command -v kbuildsycoca6 >/dev/null 2>&1; then
            kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
        fi
    fi
    echo "[$(date -Is)] launcher ${entry}"
}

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
cargo build --release --locked --manifest-path "${root}/Cargo.toml" \
    -p slicebear-ui -p slicebear-cli -p slicebear-import

mkdir -p "${install_dir}"
install_launcher

install_binary "${root}/target/release/slicebear-ui" "${destination}"
install_binary "${root}/target/release/slicebear" "${cli_destination}"
install_binary "${root}/target/release/slicebear-import" "${import_destination}"
