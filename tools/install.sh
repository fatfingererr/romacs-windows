#!/usr/bin/env bash
# Install Romacs for the current user on x86_64 Linux.
#
#   curl -fsSL https://thanosapollo.org/romacs/install.sh | bash
#
# Arguments, after `bash -s --' when piped:
#
#   --nightly     the rolling build of beta, not the latest stable release
#   --uninstall   remove the installation; your init and data stay
#
# It verifies the release against its SHA256SUMS and installs under
# ~/.local: it downloads, checks and unpacks, nothing more.  Romacs's
# first start prepares its startup image, which its window shows as it
# goes, and its Lisp compiles in the background while it is idle
# (lisp/session/romacs-precompile.el). It asks before using sudo, and only to install missing system
# libraries. The whole script is inside `main', so a truncated download
# runs nothing.
set -euo pipefail

releases=${ROMACS_RELEASES:-https://github.com/romacs-org/romacs/releases}
name=romacs-x86_64-linux
opt=$HOME/.local/opt
prefix=$opt/$name
bin=$HOME/.local/bin
share=$HOME/.local/share
cache=${XDG_CACHE_HOME:-$HOME/.cache}/romacs
launcher=$bin/romacs
staging=''
work=''
min_glibc=2.39
libraries=(libfontconfig.so.1 libfreetype.so.6 libz.so.1 libwayland-client.so.0
           libxkbcommon.so.0 libvulkan.so.1 libX11.so.6 libX11-xcb.so.1
           libxcb.so.1 libXi.so.6 libxkbcommon-x11.so.0)

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
warn() { printf 'romacs: %s\n' "$*" >&2; }
die() { warn "$*"; exit 1; }

# The release URL of CHANNEL (stable or nightly).
release_url() {
    case $1 in
        nightly) printf '%s/download/nightly\n' "$releases" ;;
        *) printf '%s/latest/download\n' "$releases" ;;
    esac
}

# True when dotted version $1 is at least $2.
version_at_least() {
    [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" = "$2" ]
}

check_platform() {
    [ "$(uname -s)" = Linux ] || die "Romacs needs Linux; this is $(uname -s)."
    [ "$(uname -m)" = x86_64 ] || die "releases are x86_64 only; this is $(uname -m). See README.md to build from source."
    local glibc
    glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}') || true
    [ -n "$glibc" ] || die "releases need glibc; this system has another C library. See README.md to build from source."
    version_at_least "$glibc" "$min_glibc" ||
        die "releases need glibc $min_glibc or newer; this system has $glibc (Ubuntu 24.04, Debian 13 or newer work)."
    local flags flag
    flags=$(grep -m1 '^flags' /proc/cpuinfo 2>/dev/null) || true
    for flag in cx16 lahf_lm popcnt pni sse4_1 sse4_2 ssse3; do
        [[ " ${flags#*:} " = *" $flag "* ]] ||
            die "releases need an x86-64-v2 CPU (2009 or later); this one lacks $flag. See README.md to build from source."
    done
}

# The system libraries from `libraries' the dynamic linker can't find.
missing_libraries() {
    local known library
    known=$(PATH=/usr/sbin:/sbin:/usr/bin:/bin:$PATH ldconfig -p 2>/dev/null) || true
    for library in "${libraries[@]}"; do
        grep -qF "$library" <<<"$known" || printf '%s\n' "$library"
    done
}

# The command that installs the runtime's packages here, or nothing when
# this distribution isn't one we know.
package_command() {
    local id='' id_like=''
    if [ -r /etc/os-release ]; then
        id=$(. /etc/os-release && printf '%s' "${ID:-}")
        id_like=$(. /etc/os-release && printf '%s' "${ID_LIKE:-}")
    fi
    case " $id $id_like " in
        *' arch '*)
            echo 'pacman -S --needed fontconfig freetype2 zlib wayland libxkbcommon libxkbcommon-x11 libx11 libxcb libxi vulkan-icd-loader vulkan-swrast ttf-dejavu' ;;
        *' debian '* | *' ubuntu '*)
            echo 'apt-get install -y libfontconfig1 libfreetype6 zlib1g libwayland-client0 libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcb1 libxi6 libvulkan1 mesa-vulkan-drivers fonts-dejavu-core' ;;
    esac
}

# Ask on the terminal even with the script on stdin; no terminal is a no.
confirm() {
    local answer=''
    { : </dev/tty; } 2>/dev/null || return 1
    printf '%s [y/N] ' "$1" >/dev/tty
    read -r answer </dev/tty
    case $answer in [yY]*) return 0 ;; *) return 1 ;; esac
}

install_libraries() {
    local missing command
    missing=$(missing_libraries)
    [ -n "$missing" ] || return 0
    warn "missing system libraries: $(tr '\n' ' ' <<<"$missing")"
    command=$(package_command)
    [ -n "$command" ] || die "install them with your package manager, then run this again."
    if confirm "Run 'sudo $command'?"; then
        # shellcheck disable=SC2086
        sudo $command </dev/tty
    else
        die "run 'sudo $command', then run this again."
    fi
}

# Download the release to directory $2 and verify it.
fetch_release() {
    local url
    url=$(release_url "$1")
    say "Downloading Romacs ($1)"
    curl -fL --progress-bar -o "$2/$name.tar.gz" "$url/$name.tar.gz"
    curl -fsSL -o "$2/SHA256SUMS" "$url/SHA256SUMS"
    (cd "$2" && sha256sum --check --quiet SHA256SUMS) ||
        die "the download doesn't match its SHA256SUMS; nothing was installed."
}

# True when the launcher path is this installer's link.
launcher_is_ours() {
    [ "$(readlink "$launcher")" = "$prefix/bin/romacs" ]
}

# Refuse to replace a `romacs' this installer didn't put there.
check_launcher() {
    [ ! -e "$launcher" ] && [ ! -L "$launcher" ] && return 0
    launcher_is_ours || die "$launcher already exists and isn't this installer's; move it and run this again."
}

# Replace the installation with the tree in archive $1, so no file of an
# older release remains; any failure leaves the old one working.
place_release() {
    mkdir -p "$opt" "$bin" "$share"
    staging=$(mktemp -d "$opt/.romacs-new.XXXXXX")
    tar -xzf "$1" -C "$staging"
    [ -x "$staging/$name/bin/romacs" ] || die "the archive holds no bin/romacs; nothing was installed."
    [ ! -e "$prefix" ] || mv "$prefix" "$staging/old"
    if ! mv "$staging/$name" "$prefix"; then
        [ ! -e "$staging/old" ] || mv "$staging/old" "$prefix"
        die "couldn't place the new release; nothing was installed."
    fi
    ln -sfn "$prefix/bin/romacs" "$launcher"
    cp -r "$prefix/share/applications" "$prefix/share/icons" "$share/"
    # A desktop session's PATH often lacks ~/.local/bin.
    sed -i "s|^Exec=romacs|Exec=\"$launcher\"|" "$share/applications/romacs.desktop"
    if command -v update-desktop-database >/dev/null; then
        update-desktop-database -q "$share/applications" || true
    fi
}

# Move the agents' sessions still kept in journals (an earlier release's)
# into their SQLite store, before any Romacs starts: once, as every later
# install finds them done.  One whose agent still runs waits for the next.
migrate_agents() {
    [ -d "${XDG_STATE_HOME:-$HOME/.local/state}/romacs/agents" ] || return 0
    say "Moving the agents' sessions to their store"
    "$prefix/bin/romacs" --batch -l romacs-agent -f romacs-agent-events-migrate-batch ||
        warn "some agent sessions could not be moved; they stay in their journals for the next install."
}

# True when a Vulkan driver other than Mesa's CPU one (lavapipe) is installed.
gpu_vulkan_driver() {
    local icd
    for icd in /usr/share/vulkan/icd.d/*.json /etc/vulkan/icd.d/*.json; do
        [ -e "$icd" ] || continue
        case ${icd##*/} in lvp_icd.*) ;; *) return 0 ;; esac
    done
    return 1
}

report_session() {
    case :$PATH: in
        *":$bin:"*) ;;
        *) warn "$bin isn't on your PATH; add it to your shell's profile." ;;
    esac
    [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ] || warn "set WAYLAND_DISPLAY or DISPLAY to open a Romacs window."
    gpu_vulkan_driver ||
        warn "no Vulkan driver for your GPU found; Romacs draws with OpenGL, or on the CPU, slowly. Install your GPU's (Arch: vulkan-radeon, vulkan-intel or nvidia-utils)."
}

uninstall() {
    if launcher_is_ours; then rm -f -- "$launcher"; fi
    rm -rf -- "$prefix"
    rm -f -- "$share/applications/romacs.desktop" "$share/icons/hicolor/scalable/apps/romacs.svg"
    say 'Removed Romacs; your init and data stay where they were.'
}

main() {
    local channel=stable
    while [ $# -gt 0 ]; do
        case $1 in
            --nightly) channel=nightly ;;
            # Nothing is compiled at install any more: accepted, so
            # commands that still pass it work.
            --no-compile) ;;
            --uninstall) uninstall; return ;;
            *) die "unknown argument: $1" ;;
        esac
        shift
    done
    check_platform
    check_launcher
    install_libraries
    work=$(mktemp -d)
    trap 'rm -rf -- "$work" "$staging"' EXIT
    fetch_release "$channel" "$work"
    place_release "$work/$name.tar.gz"
    migrate_agents
    report_session
    say "Romacs is installed. Run: romacs (its first start prepares it, as its window shows)"
}

main "$@"
