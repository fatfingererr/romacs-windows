#!/usr/bin/env bash
# package-cef.sh -- pack a built CEF runtime into a release archive for
# romacs-org/cef-builds, in the layout tools/install.sh unpacks.
#
#   tools/cef/package-cef.sh [--name NAME] SRC OUT_DIR
#
# SRC is a CEF binary distribution (Release/ and Resources/, with
# LICENSE.txt), whose Release/, Resources/ and LICENSE.txt alone are kept,
# or a flat runtime (libcef.so beside icudtl.dat), kept whole. NAME, the
# archive's one top-level directory, defaults to SRC's name. Writes
# OUT_DIR/NAME.tar.xz and OUT_DIR/SHA256SUMS (every .tar.xz there), then
# checks the archive's layout.
#
# The archive is the same bytes for the same files: sorted names, owner 0,
# modes normalised, every mtime $SOURCE_DATE_EPOCH (default 0), and
# single-threaded xz.
set -euo pipefail

die() { printf 'package-cef: %s\n' "$*" >&2; exit 1; }
usage() { sed -n 's/^#   tools/tools/p' "${BASH_SOURCE[0]}" >&2; exit 2; }

# The layout of DIR: split, flat, or nothing when it holds no runtime.
# The same test as tools/install.sh's cef_dir_valid.
layout() {
    if [ -f "$1/libcef.so" ] && [ -f "$1/icudtl.dat" ]; then
        echo flat
    elif [ -f "$1/Release/libcef.so" ] && [ -f "$1/Resources/icudtl.dat" ]; then
        echo split
    fi
}

# Copy the runtime of SRC, of layout KIND, to the new directory TREE,
# links resolved and no setuid bit (chrome-sandbox is made setuid, if at
# all, by whoever installs it as root).
copy_runtime() {
    local src=$1 kind=$2 tree=$3
    mkdir -- "$tree"
    if [ "$kind" = flat ]; then
        cp -RL -- "$src/." "$tree/"
    else
        [ -f "$src/LICENSE.txt" ] || die "$src has no LICENSE.txt, which CEF's license asks to ship"
        cp -RL -- "$src/Release" "$src/Resources" "$src/LICENSE.txt" "$tree/"
    fi
    chmod -R u+rwX,go+rX,go-w,-s "$tree"
}

# Write the deterministic archive of DIR/NAME to ARCHIVE.
pack() {
    local dir=$1 name=$2 archive=$3
    LC_ALL=C tar --sort=name --format=gnu --mtime="@${SOURCE_DATE_EPOCH:-0}" \
        --owner=0 --group=0 --numeric-owner -C "$dir" -cf - -- "$name" |
        xz -T1 -6 -c >"$archive"
}

# Fail unless ARCHIVE unpacks to NAME/ alone, holding the runtime of
# layout KIND, and a split one holds nothing beside Release/, Resources/
# and LICENSE.txt.
verify() {
    local archive=$1 name=$2 kind=$3 listing entry rel
    listing=$(tar -tJf "$archive") || die "$archive does not unpack"
    while IFS= read -r entry; do
        case $entry in
            "$name"|"$name/") continue ;;
            "$name/"*) rel=${entry#"$name/"} ;;
            *) die "$archive holds $entry, outside $name/" ;;
        esac
        [ "$kind" = flat ] && continue
        case $rel in
            Release|Release/*|Resources|Resources/*|LICENSE.txt) ;;
            *) die "$archive holds $entry, beside Release/, Resources/ and LICENSE.txt" ;;
        esac
    done <<<"$listing"
    local library=$name/libcef.so data=$name/icudtl.dat
    if [ "$kind" = split ]; then
        library=$name/Release/libcef.so data=$name/Resources/icudtl.dat
    fi
    if ! grep -qxF -e "$library" <<<"$listing" || ! grep -qxF -e "$data" <<<"$listing"; then
        die "$archive lacks $library or $data"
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
out=$2
kind=$(layout "$src")
[ -n "$kind" ] || die "$src holds no CEF runtime (libcef.so and icudtl.dat, flat or in Release/ and Resources/)"
name=${name:-${src##*/}}
case $name in ''|*/*|.|..) die "bad archive name: $name" ;; esac
command -v xz >/dev/null || die "xz is required"

mkdir -p -- "$out"
work=$(mktemp -d "$out/.package-cef.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
copy_runtime "$src" "$kind" "$work/$name"
pack "$work" "$name" "$work/$name.tar.xz"
verify "$work/$name.tar.xz" "$name" "$kind"
mv -f -- "$work/$name.tar.xz" "$out/$name.tar.xz"
(cd "$out" && sha256sum -- *.tar.xz >"$work/SHA256SUMS" && mv -f -- "$work/SHA256SUMS" SHA256SUMS)
echo "$out/$name.tar.xz ($kind)"
