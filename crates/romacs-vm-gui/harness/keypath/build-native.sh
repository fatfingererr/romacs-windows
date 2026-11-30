#!/usr/bin/env bash
set -euo pipefail
root=$(realpath -- "$(dirname -- "$0")")
build=${1:?supply an out-of-tree build directory}
mkdir -p -- "$build"
build=$(realpath -- "$build")
export TMPDIR="$build"
read -ra cflags <<< "$(pkg-config --cflags wayland-client xkbcommon)"
read -ra libs <<< "$(pkg-config --libs wayland-client xkbcommon)"
standard=$(pkg-config --variable=pkgdatadir wayland-protocols)
stubs=()
for protocol in "$root"/protocols/*.xml \
    "$standard/stable/presentation-time/presentation-time.xml" \
    "$standard/stable/xdg-shell/xdg-shell.xml"; do
  name=${protocol##*/}; name=${name%.xml}
  wayland-scanner client-header "$protocol" "$build/$name.h"
  wayland-scanner private-code "$protocol" "$build/$name.c"
  stubs+=("$build/$name.c")
done
for name in flip keys; do
  "${CC:-cc}" -std=c11 -O2 -Wall -Wextra -Werror -I "$build" "${cflags[@]}" \
    "$root/native/wayland.c" "$root/native/$name.c" "${stubs[@]}" "${libs[@]}" -o "$build/$name"
done
