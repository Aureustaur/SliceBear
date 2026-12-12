#!/usr/bin/env bash
# Check that Cargo.toml, CHANGELOG.md and a release tag name agree.
#
# GitHub Actions sets GITHUB_REF_TYPE and GITHUB_REF_NAME. On a tag run the
# tag must be v<version>. On every run the changelog must hold a non-empty
# section for the workspace version, or the release would be published without
# notes.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${root}"

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
if [ -z "${version}" ]; then
  echo "Cargo.toml has no workspace version" >&2
  exit 1
fi

if [ "${GITHUB_REF_TYPE:-}" = "tag" ] && [ "v${version}" != "${GITHUB_REF_NAME}" ]; then
  echo "Cargo.toml version is v${version}, but the tag is ${GITHUB_REF_NAME}" >&2
  exit 1
fi

# The same heading rule as scripts/release_notes.py: the version, then a space
# or the end of the line.
heading="^## v${version}([[:space:]]|\$)"
if ! grep -Eq "${heading}" CHANGELOG.md; then
  echo "CHANGELOG.md has no '## v${version}' section; the release would have no notes" >&2
  exit 1
fi

section="$(awk -v heading="${heading}" '
  $0 ~ heading { inside = 1; next }
  inside && /^## / { exit }
  inside { print }
' CHANGELOG.md)"

if ! printf '%s\n' "${section}" | grep -Eq '^[[:space:]]*(### |[-*+] )'; then
  echo "CHANGELOG.md has a '## v${version}' section with no entries; the release would have no notes" >&2
  exit 1
fi

echo "Release metadata agrees: v${version}"
