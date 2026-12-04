#!/usr/bin/env bash
# fetch-widevine.sh -- fetch Google's Widevine CDM for Linux x64 into the
# user's data directory, where the browser helper finds it
# (crates/romacs-browser/src/widevine.rs). Romacs never ships the CDM:
# this asks Google's component update service for it, as Chromium does.
#
#   tools/cef/fetch-widevine.sh [--dry-run] [--dest DIR] [--prodversion V] [--crx FILE]
#
#   --dry-run       say what would be done; touch nothing, no network
#   --dest DIR      where the CDM goes
#                   (default $XDG_DATA_HOME/romacs/cef/WidevineCdm)
#   --prodversion V the Chromium version the update check names
#                   (default the CEF tools/install.sh pins)
#   --crx FILE      install this CRX3 package instead of downloading one
#
# DIR then holds manifest.json, LICENSE and
# _platform_specific/linux_x64/libwidevinecdm.so, replaced whole. The
# package is checked against the SHA-256 the update service names over
# HTTPS; its CRX signature is not checked. A CEF build with Widevine also
# fetches the CDM into its profile by itself; this makes it there at once.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
update_url=https://update.googleapis.com/service/update2/json
prodversion=158.0.8127.108
case ${XDG_DATA_HOME:-} in
    /*) dest=$XDG_DATA_HOME/romacs/cef/WidevineCdm ;;
    *)  dest=$HOME/.local/share/romacs/cef/WidevineCdm ;;
esac
dry_run='' crx='' work=''

die() { printf 'fetch-widevine: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '/^#   tools/,/^#   --crx/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}" >&2; exit 2; }
helper() { python3 -I "$here/widevine.py" "$@"; }

while (($#)); do
    case $1 in
        --dry-run) dry_run=1 ;;
        --dest) dest=${2:?}; shift ;;
        --prodversion) prodversion=${2:?}; shift ;;
        --crx) crx=${2:?}; shift ;;
        -h|--help) usage ;;
        *) printf 'fetch-widevine: unknown argument %s\n' "$1" >&2; usage ;;
    esac
    shift
done
case $dest in /*) ;; *) die "--dest must be absolute: $dest" ;; esac
[ "$(uname -m)" = x86_64 ] || die "Google publishes this CDM for x86_64 only, not $(uname -m)"

if [ -n "$dry_run" ]; then
    if [ -n "$crx" ]; then
        echo "would unpack $crx into $dest"
    else
        echo "would ask $update_url for the Widevine CDM (Chromium $prodversion, linux x64)"
        echo "would download the CRX3 it names, check its SHA-256, and unpack it into $dest"
    fi
    exit 0
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
version=''
if [ -z "$crx" ]; then
    helper request "$prodversion" >"$work/request.json"
    curl -fsS --proto '=https' --max-time 60 -H 'Content-Type: application/json' \
        -H 'X-Goog-Update-Interactivity: fg' -H "X-Goog-Update-AppId: oimompecagnajdejgnnjijobebaeigek" \
        -H "X-Goog-Update-Updater: chromium-$prodversion" \
        --data-binary @"$work/request.json" -o "$work/answer" "$update_url" ||
        die "the update service did not answer"
    { read -r version; read -r url; read -r digest; } < <(helper parse <"$work/answer") ||
        die "the update service's answer named no package"
    echo "Downloading Widevine CDM $version"
    crx=$work/cdm.crx3
    curl -fsS --proto '=https' --max-time 600 -o "$crx" "$url" || die "could not download $url"
    printf '%s  %s\n' "$digest" "$crx" | sha256sum --check --quiet - || die "the package's SHA-256 is not $digest"
fi

parent=${dest%/*}
mkdir -p -- "$parent"
staging=$(mktemp -d "$parent/.WidevineCdm-new.XXXXXX")
trap 'rm -rf -- "$work" "$staging"' EXIT
helper unpack "$crx" "$staging/cdm" ${version:+"$version"} || die "the package holds no usable CDM"
if [ -e "$dest" ]; then
    mv -T -- "$dest" "$staging/old"
fi
mv -T -- "$staging/cdm" "$dest" || { [ ! -e "$staging/old" ] || mv -T -- "$staging/old" "$dest"; die "could not place $dest"; }
echo "Widevine CDM installed in $dest"
