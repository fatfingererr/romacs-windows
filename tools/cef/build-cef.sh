#!/usr/bin/env bash
# build-cef.sh -- build a full-codec CEF binary distribution for Linux
# x86_64 with CEF's own automate-git.py: upstream CEF and Chromium, no
# patches of ours, only GN arguments.
#
#   tools/cef/build-cef.sh [--dry-run] [--work-dir DIR] [--branch N]
#                          [--checkout HASH] [--clean] [--skip-preflight]
#
#   --dry-run         print the preflight and the commands; run nothing
#   --work-dir DIR    checkout, depot_tools and build, ~100 GB
#                     (default $XDG_CACHE_HOME/romacs/cef-build)
#   --branch N        CEF branch, Chromium's branch number (default 8127)
#   --checkout HASH   CEF commit (default 8900448)
#   --clean           wipe and re-fetch the CEF and Chromium checkouts
#   --skip-preflight  build even when the disk or memory check fails
#
# The defaults are the CEF tools/install.sh pins, CEF 158.0.7+g8900448,
# Chromium 158.0.8127.108. ROMACS_CEF_GN_EXTRA adds GN arguments after
# ours. Every run regenerates the GN arguments and runs Ninja
# (--force-build), so a retry or changed arguments build incrementally
# rather than being skipped. DIR may hold no whitespace. The minimal
# distribution lands in DIR/code/chromium/src/cef/binary_distrib/;
# tools/cef/package-cef.sh packs it for release.
set -euo pipefail

branch=8127
checkout=8900448
case ${XDG_CACHE_HOME:-} in
    /*) work=$XDG_CACHE_HOME/romacs/cef-build ;;
    *)  work=$HOME/.cache/romacs/cef-build ;;
esac
dry_run='' clean='' preflight=1
need_disk_gb=150
need_ram_gb=16
# Chromium's codecs (H.264, AAC, MP3; HEVC parsing and hardware decoding),
# VA-API, and Widevine (which CEF requires anyway). An official build needs
# PGO profiles: --with-pgo-profiles below.
gn_defines=(
    is_official_build=true
    proprietary_codecs=true
    ffmpeg_branding=Chrome
    enable_platform_hevc=true
    enable_hevc_parser_and_hw_decoder=true
    use_vaapi=true
    enable_widevine=true
    use_sysroot=true
    symbol_level=1
    is_cfi=false
)

die() { printf 'build-cef: %s\n' "$*" >&2; exit 1; }
usage() { sed -n '/^#   tools/,/^#   --skip/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}" >&2; exit 2; }

while (($#)); do
    case $1 in
        --dry-run) dry_run=1 ;;
        --work-dir) work=${2:?}; shift ;;
        --branch) branch=${2:?}; shift ;;
        --checkout) checkout=${2:?}; shift ;;
        --clean) clean=1 ;;
        --skip-preflight) preflight='' ;;
        -h|--help) usage ;;
        *) printf 'build-cef: unknown argument %s\n' "$1" >&2; usage ;;
    esac
    shift
done
case $work in /*) ;; *) work=$PWD/$work ;; esac
# automate-git.py splits its directories on whitespace.
[[ $work != *[[:space:]]* ]] || die "--work-dir must hold no whitespace: $work"
[[ $branch =~ ^[0-9]+$ ]] || die "--branch takes a number, not $branch"
[[ $checkout =~ ^[0-9a-f]{7,40}$ ]] || die "--checkout takes a commit hash, not $checkout"
read -r -a extra <<<"${ROMACS_CEF_GN_EXTRA:-}"
gn_defines+=("${extra[@]}")

# Free space in GB on the filesystem that holds DIR or its nearest parent.
free_gb() {
    local dir=$1
    until [ -d "$dir" ]; do dir=$(dirname "$dir"); done
    df -Pk -- "$dir" | awk 'NR == 2 { print int($4 / 1048576) }'
}

# Report the host against the build's needs; succeed only when it meets them.
check_host() {
    local ok=0 disk ram tool
    disk=$(free_gb "$work")
    ram=$(awk '/^MemTotal:/ { print int($2 / 1048576) }' /proc/meminfo)
    echo "preflight: arch $(uname -m), disk ${disk} GB free at $work (need $need_disk_gb), RAM ${ram} GB (need $need_ram_gb)"
    [ "$(uname -m)" = x86_64 ] || { echo "preflight: the build targets x86_64 hosts"; ok=1; }
    ((disk >= need_disk_gb)) || { echo "preflight: too little disk"; ok=1; }
    ((ram >= need_ram_gb)) || { echo "preflight: too little RAM"; ok=1; }
    for tool in git python3 curl; do
        command -v "$tool" >/dev/null || { echo "preflight: $tool is missing"; ok=1; }
    done
    return "$ok"
}

automate=(python3 "$work/automate-git.py"
          --download-dir="$work/code" --depot-tools-dir="$work/depot_tools"
          --branch="$branch" --checkout="$checkout"
          --x64-build --no-debug-build --minimal-distrib --no-distrib-docs
          --with-pgo-profiles --build-target=cefsimple --force-build)
[ -z "$clean" ] || automate+=(--force-clean)
script_url=https://raw.githubusercontent.com/chromiumembedded/cef/$branch/tools/automate/automate-git.py

if [ -n "$dry_run" ]; then
    check_host || echo "preflight: would refuse (--skip-preflight to build anyway)"
    echo "would download $script_url"
    echo "would run: GN_DEFINES='${gn_defines[*]}' ${automate[*]}"
    exit 0
fi
if ! check_host && [ -n "$preflight" ]; then
    die "the host does not meet the build's needs (--skip-preflight to build anyway)"
fi
mkdir -p -- "$work"
curl -fsS --proto '=https' -o "$work/automate-git.py" "$script_url" || die "could not download $script_url"
GN_DEFINES="${gn_defines[*]}" "${automate[@]}"
echo "built; pack it with: tools/cef/package-cef.sh --name NAME $work/code/chromium/src/cef/binary_distrib/cef_binary_*_linux64_minimal OUT_DIR"
