#!/usr/bin/env bash
# Build one release archive from the three release binaries (`slicebear`,
# `slicebear-ui`, `slicebear-import`) and the repository's documentation, configs
# and examples. Used by .github/workflows/release.yml.
#
#   scripts/package-release.sh <linux-x86_64|macos-aarch64|windows-x86_64>
#
# The output goes to dist/slicebear-v<version>-<platform>.tar.gz (or .zip on
# Windows). The version comes from Cargo.toml; the release workflow checks that
# it matches the tag before this runs, and that each binary starts.
set -euo pipefail

platform="${1:?usage: package-release.sh <linux-x86_64|macos-aarch64|windows-x86_64>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

case "${platform}" in
  linux-x86_64 | macos-aarch64 | windows-x86_64) ;;
  *)
    echo "unknown platform '${platform}'" >&2
    exit 1
    ;;
esac

version="$(sed -n 's/^version = "\(.*\)"/\1/p' "${root}/Cargo.toml" | head -1)"
tag="v${version}"
stage_name="slicebear-${tag}-${platform}"
stage_root="${root}/target/release-package"
stage="${stage_root}/${stage_name}"
mkdir -p "${root}/dist" "${stage_root}"
rm -rf "${stage}"
mkdir -p "${stage}/tests"

if [ "${platform}" = "windows-x86_64" ]; then
  cp "${root}/target/release/slicebear.exe" "${stage}/slicebear.exe"
  cp "${root}/target/release/slicebear-ui.exe" "${stage}/slicebear-ui.exe"
  cp "${root}/target/release/slicebear-import.exe" "${stage}/slicebear-import.exe"
else
  cp "${root}/target/release/slicebear" "${stage}/slicebear"
  cp "${root}/target/release/slicebear-ui" "${stage}/slicebear-ui"
  cp "${root}/target/release/slicebear-import" "${stage}/slicebear-import"
  chmod +x "${stage}/slicebear"
  chmod +x "${stage}/slicebear-ui"
  chmod +x "${stage}/slicebear-import"
fi

cp "${root}/README.md" "${root}/LICENSE" "${root}/CHANGELOG.md" "${stage}/"
cp -r "${root}/configs" "${root}/examples" "${root}/docs" "${stage}/"
cp "${root}/tests/100mm_test_cube.stl" "${stage}/tests/"

if [ "${platform}" = "windows-x86_64" ]; then
  command -v 7z >/dev/null 2>&1 || {
    echo "7z is required to build the Windows zip" >&2
    exit 1
  }
  archive="${root}/dist/${stage_name}.zip"
  rm -f "${archive}"
  # Run from the staging root so 7z receives the folder name rather than a
  # POSIX path; Git Bash converts the archive argument to a Windows path.
  (
    cd "${stage_root}"
    if command -v cygpath >/dev/null 2>&1; then
      7z a -tzip "$(cygpath -w "${archive}")" "${stage_name}" >/dev/null
    else
      7z a -tzip "${archive}" "${stage_name}" >/dev/null
    fi
  )
  rm -rf "${stage}"
  echo "${archive}"
else
  archive="${root}/dist/${stage_name}.tar.gz"
  rm -f "${archive}"
  # COPYFILE_DISABLE keeps macOS from adding ._ resource forks to the archive.
  COPYFILE_DISABLE=1 tar -C "${stage_root}" -czf "${archive}" "${stage_name}"
  rm -rf "${stage}"
  echo "${archive}"
fi
