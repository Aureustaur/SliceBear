#!/usr/bin/env bash
# Control automatic installation of new SliceBear release builds.
#
#   scripts/auto-install.sh enable    install the watcher and git hook
#   scripts/auto-install.sh pause     skip automatic installs for unfinished work
#   scripts/auto-install.sh resume    install the newest build and turn auto back on
#   scripts/auto-install.sh status    show the current state
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${XDG_STATE_HOME:-${HOME}/.local/state}/slicebear"
pause_file="${state}/auto-install.paused"
log_file="${state}/auto-install.log"
lock_file="${state}/auto-install.lock"
unit_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/systemd/user"
service_name="slicebear-local-install.service"
path_name="slicebear-local-install.path"
action="${1:-status}"

mkdir -p "${state}"

install_hook() {
    local hook_dir hook
    hook_dir="$(git -C "${root}" rev-parse --git-path hooks)"
    case "${hook_dir}" in
        /*) ;;
        *) hook_dir="${root}/${hook_dir}" ;;
    esac
    hook="${hook_dir}/post-commit"
    if [ ! -d "${hook_dir}" ]; then
        echo "No git hooks directory; commit install skipped."
        return
    fi
    if [ -e "${hook}" ] && grep -q "SliceBear local install" "${hook}"; then
        chmod +x "${hook}"
        return
    fi
    if [ -e "${hook}" ]; then
        cp "${hook}" "${hook}.pre-slicebear"
        printf '\n' >>"${hook}"
    else
        printf '#!/usr/bin/env bash\n' >"${hook}"
    fi
    cat >>"${hook}" <<'HOOK'
# SliceBear local install: update the launcher after a commit.
repo="$(git rev-parse --show-toplevel 2>/dev/null)" || exit 0
if [ -x "${repo}/scripts/install-local.sh" ] && [ -x "${repo}/scripts/auto-install.sh" ]; then
    "${repo}/scripts/install-local.sh" --auto >/dev/null 2>&1 || true
fi
HOOK
    chmod +x "${hook}"
}

enable() {
    mkdir -p "${unit_dir}"
    cat >"${unit_dir}/${service_name}" <<EOF
[Unit]
Description=Install the newest SliceBear app, command line and importer build

[Service]
Type=oneshot
ExecStart="${root}/scripts/auto-install-built.sh"
StandardOutput=append:${log_file}
StandardError=append:${log_file}
EOF
    cat >"${unit_dir}/${path_name}" <<EOF
[Unit]
Description=Watch SliceBear release builds (app, command line and importer)
Wants=${service_name}

[Path]
PathChanged=${root}/target/release/slicebear-ui
PathModified=${root}/target/release/slicebear-ui
PathChanged=${root}/target/release/slicebear
PathModified=${root}/target/release/slicebear
PathChanged=${root}/target/release/slicebear-import
PathModified=${root}/target/release/slicebear-import
Unit=${service_name}

[Install]
WantedBy=default.target
EOF
    install_hook
    systemctl --user daemon-reload
    systemctl --user enable --now "${path_name}"
    # Catch a build that finished before the watcher was enabled.
    systemctl --user start "${service_name}" || true
    if [ -e "${pause_file}" ]; then
        echo "Automatic local install is enabled, but currently paused."
    else
        echo "Automatic local install is on."
    fi
}

pause() {
    date -Is >"${pause_file}"
    echo "Automatic local installs are paused."
    echo "Run scripts/auto-install.sh resume when the work is ready."
}

resume() {
    rm -f "${pause_file}"
    echo "Automatic local installs are on. Building the newest source now."
    "${root}/scripts/install-local.sh"
}

status() {
    if [ -e "${pause_file}" ]; then
        echo "Automatic install: paused"
    else
        echo "Automatic install: on"
    fi
    if systemctl --user is-enabled "${path_name}" >/dev/null 2>&1; then
        printf 'Watcher: %s\n' "$(systemctl --user is-active "${path_name}" 2>/dev/null || true)"
    else
        echo "Watcher: not installed (run scripts/auto-install.sh enable)"
    fi
    echo "Log: ${log_file}"
    if [ -f "${log_file}" ]; then
        tail -n 4 "${log_file}"
    fi
}

case "${action}" in
    enable)
        enable
        ;;
    pause)
        pause
        ;;
    resume)
        resume
        ;;
    status)
        status
        ;;
    *)
        echo "usage: scripts/auto-install.sh {enable|pause|resume|status}" >&2
        exit 2
        ;;
esac
