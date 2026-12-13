#!/usr/bin/env bash
# Check that Cargo.toml, Cargo.lock, README.md, CHANGELOG.md and a release
# tag name agree.
#
# GitHub Actions sets GITHUB_REF_TYPE and GITHUB_REF_NAME. On a tag run the
# tag must be v<version>. On every run the lock entries, the README badge, the
# README intro line and the changelog must carry the workspace version, or the
# release would go out with no notes or with a stale version on display.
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

# README.md carries the version twice by hand: the badge and the intro
# sentence. A missed edit leaves one of them on the old version.
if ! grep -qF "[![Version: v${version}]" README.md \
  || ! grep -qF "badge/Version-v${version}-" README.md; then
  echo "README.md badge does not show v${version} in both its label and its link" >&2
  exit 1
fi
if ! grep -qF "SliceBear (\`v${version}\`)" README.md; then
  echo "README.md intro line does not say 'SliceBear (\`v${version}\`)'" >&2
  exit 1
fi

# The workspace version flows into Cargo.lock, but a hand edit can leave one
# of the four crate entries behind.
for crate in slicebear-cli slicebear-core slicebear-import slicebear-ui; do
  locked="$(awk -v crate="${crate}" '
    /^name = "/ {
      name = $0
      sub(/^name = "/, "", name)
      sub(/"$/, "", name)
      inside = (name == crate)
      next
    }
    inside && /^version = "/ {
      line = $0
      sub(/^version = "/, "", line)
      sub(/"$/, "", line)
      print line
      exit
    }
  ' Cargo.lock)"
  if [ -z "${locked}" ]; then
    echo "Cargo.lock has no ${crate} entry" >&2
    exit 1
  fi
  if [ "${locked}" != "${version}" ]; then
    echo "Cargo.lock has ${crate} at ${locked}, but Cargo.toml says v${version}" >&2
    exit 1
  fi
done

echo "Release metadata agrees: v${version} (Cargo.toml, Cargo.lock, README.md, CHANGELOG.md)"
