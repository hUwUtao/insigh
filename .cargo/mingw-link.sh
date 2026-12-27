#!/usr/bin/env bash
set -euo pipefail
args=()
for arg in "$@"; do
  if [[ "$arg" == "-lstdc++" ]]; then
    args+=("-Wl,-Bstatic" "-lstdc++" "-Wl,-Bdynamic")
  else
    args+=("$arg")
  fi
done
exec x86_64-w64-mingw32-gcc "${args[@]}"
