#!/usr/bin/env bash
# Shared install rule: replace a local binary only when it differs from the build.
#
#   install_binary [--skip-newer] SOURCE DESTINATION
#
# --skip-newer keeps a copy that is newer than the build, so the automatic watcher
# cannot replace a manual install with an older build. The copy is replaced
# atomically, so a running SliceBear keeps its open file.

install_binary() {
    local source destination temporary
    local skip_newer=false
    if [ "${1:-}" = "--skip-newer" ]; then
        skip_newer=true
        shift
    fi
    source="$1"
    destination="$2"
    if [ ! -x "${source}" ]; then
        echo "[$(date -Is)] ${source} missing; nothing to install"
        return
    fi
    if cmp -s "${source}" "${destination}"; then
        echo "[$(date -Is)] ${destination} already current"
        return
    fi
    if ${skip_newer} && [ -e "${destination}" ] && [ "${destination}" -nt "${source}" ]; then
        echo "[$(date -Is)] ${destination} is newer than the release build; skip"
        return
    fi
    mkdir -p "$(dirname "${destination}")"
    temporary="${destination}.new.$$"
    trap 'rm -f "${temporary}"' RETURN
    install -m755 "${source}" "${temporary}"
    mv -f "${temporary}" "${destination}"
    echo "[$(date -Is)] installed ${destination}"
}
