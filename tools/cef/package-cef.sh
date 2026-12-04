#!/usr/bin/env bash
# package-cef.sh -- pack a built CEF binary distribution into a release
# archive for romacs-org/cef-builds, in the layout tools/install.sh unpacks.
#
#   tools/cef/package-cef.sh [--name NAME] SRC OUT_DIR
#
# SRC is an upstream CEF binary distribution: Release/, Resources/ and
# LICENSE.txt, which alone are kept. NAME, the archive's one top-level
# directory, defaults to SRC's name. Writes OUT_DIR/NAME.tar.xz and
# OUT_DIR/SHA256SUMS (every .tar.xz there), then checks the archive's
# layout. A tree holding a Widevine CDM is refused: Google's CDM is never
# redistributed.
#
# The archive is the same bytes for the same files: sorted names, owner 0,
# modes normalised, every mtime $SOURCE_DATE_EPOCH (default 0), and
# single-threaded xz.
set -euo pipefail

die() { printf 'package-cef: %s\n' "$*" >&2; exit 1; }
usage() { sed -n 's/^#   tools/tools/p' "${BASH_SOURCE[0]}" >&2; exit 2; }

# Copy SRC's Release/, Resources/ and LICENSE.txt to the new directory
# TREE, links resolved and no setuid bit (chrome-sandbox is made setuid,
# if at all, by whoever installs it as root).
copy_runtime() {
    local src=$1 tree=$2 cdm
    mkdir -- "$tree"
    cp -RL -- "$src/Release" "$src/Resources" "$src/LICENSE.txt" "$tree/"
    cdm=$(find "$tree" \( -iname 'WidevineCdm' -o -iname '*widevinecdm*' \) -print -quit)
    [ -z "$cdm" ] || die "$src holds a Widevine CDM (${cdm#"$tree/"}), which is never redistributed"
    chmod -R u+rwX,go+rX,go-w,-s "$tree"
}

# Write the deterministic archive of DIR/NAME to ARCHIVE.
pack() {
    local dir=$1 name=$2 archive=$3
    LC_ALL=C tar --sort=name --format=gnu --mtime="@${SOURCE_DATE_EPOCH:-0}" \
        --owner=0 --group=0 --numeric-owner -C "$dir" -cf - -- "$name" |
        xz -T1 -6 -c >"$archive"
}

# Fail unless ARCHIVE unpacks to NAME/ alone, holding Release/libcef.so
# and Resources/icudtl.dat, and nothing beside Release/, Resources/ and
# LICENSE.txt: what tools/install.sh's cef_dir_valid accepts.
verify() {
    local archive=$1 name=$2 listing entry
    listing=$(tar -tJf "$archive") || die "$archive does not unpack"
    while IFS= read -r entry; do
        case $entry in
            "$name"|"$name/") ;;
            "$name/Release"|"$name/Release/"*|"$name/Resources"|"$name/Resources/"*|"$name/LICENSE.txt") ;;
            *) die "$archive holds $entry, beside $name/Release/, Resources/ and LICENSE.txt" ;;
        esac
    done <<<"$listing"
    if ! grep -qxF -e "$name/Release/libcef.so" <<<"$listing" ||
            ! grep -qxF -e "$name/Resources/icudtl.dat" <<<"$listing"; then
        die "$archive lacks Release/libcef.so or Resources/icudtl.dat"
    fi
}

name=''
while (($#)); do
    case $1 in
        --name) name=${2:?}; shift ;;
        -h|--help) usage ;;
        -*) printf 'package-cef: unknown argument %s\n' "$1" >&2; usage ;;
        *) break ;;
    esac
    shift
done
(($# == 2)) || usage
src=${1%/}
if [ ! -f "$src/Release/libcef.so" ] || [ ! -f "$src/Resources/icudtl.dat" ]; then
    die "$src is no CEF binary distribution (Release/libcef.so and Resources/icudtl.dat)"
fi
[ -f "$src/LICENSE.txt" ] || die "$src has no LICENSE.txt, which CEF's license asks to ship"
name=${name:-${src##*/}}
case $name in ''|*/*|.|..) die "bad archive name: $name" ;; esac
command -v xz >/dev/null || die "xz is required"

mkdir -p -- "$2"
out=$(CDPATH='' cd -- "$2" && pwd)
work=$(mktemp -d "$out/.package-cef.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
copy_runtime "$src" "$work/$name"
pack "$work" "$name" "$work/$name.tar.xz"
verify "$work/$name.tar.xz" "$name"
mv -f -- "$work/$name.tar.xz" "$out/$name.tar.xz"
(cd "$out" && sha256sum -- *.tar.xz >"$work/SHA256SUMS" && mv -f -- "$work/SHA256SUMS" SHA256SUMS)
echo "$out/$name.tar.xz"
