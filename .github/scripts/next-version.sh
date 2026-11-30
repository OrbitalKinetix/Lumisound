#!/usr/bin/env bash
# Prints the next release version for a tag series, or nothing when there's
# nothing to release. Shared by every repo's auto-release.yml (2026-11-30).
#
#   next-version.sh PREFIX SHA [SOURCE_VERSION] [MODE]
#   PREFIX          tag prefix, e.g. ios/v, tvos/v, watch/v, rpc/v, v
#   SHA             the commit that built successfully
#   SOURCE_VERSION  version written in the source (project.yml, Cargo.toml,
#                   build.gradle); may be empty
#   MODE            bump   (default): the source version if it's newer than the
#                          latest tag (someone bumped it), else the latest tag
#                          with its last number +1
#                   source: only the source version, and only if it's newer
#                          (Android: versionCode must change with it)
#
# Nothing is printed when SHA already carries a tag of this series.
set -euo pipefail
prefix="$1"; sha="$2"; src="${3:-}"; mode="${4:-bump}"
tags=$(git ls-remote --tags origin "refs/tags/${prefix}*" || true)
if printf '%s\n' "$tags" | grep -q "^${sha}"; then
  echo "commit ${sha} is already released in ${prefix}*" >&2
  exit 0
fi
latest=$(printf '%s\n' "$tags" | grep -v '\^{}' | sed -n "s#.*refs/tags/${prefix}##p" | grep -E '^[0-9]+(\.[0-9]+)*$' | sort -V | tail -1 || true)
newer() { [ -n "$1" ] && { [ -z "$2" ] || { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]; }; }; }
if newer "$src" "$latest"; then
  echo "$src"
elif [ "$mode" = "source" ]; then
  echo "source version ${src:-?} is not newer than ${latest:-nothing}; nothing to release" >&2
elif [ -n "$latest" ]; then
  last="${latest##*.}"
  case "$latest" in *.*) echo "${latest%.*}.$((last + 1))" ;; *) echo "$((last + 1))" ;; esac
else
  echo "no ${prefix}* tag and no source version; not guessing" >&2
fi
