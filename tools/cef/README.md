# tools/cef

Romacs's own CEF runtime for Linux x86_64. It is built from upstream CEF and
Chromium with only GN arguments changed, and has the codecs stock CEF builds
lack: H.264, AAC, MP3 and HEVC (`proprietary_codecs`), plus VA-API. Releases go
to `romacs-org/cef-builds` on GitHub. Romacs never ships Google's Widevine CDM:
the browser helper uses one that is already on the machine.

| File | What it does |
|---|---|
| `build-cef.sh` | Builds a minimal distribution with CEF's `automate-git.py` |
| `package-cef.sh` | Packs a built tree into a deterministic `.tar.xz` and writes `SHA256SUMS` |
| `fetch-widevine.sh` | Optional, run by the user: fetches the CDM from Google into `$XDG_DATA_HOME/romacs/widevine` |
| `widevine.py` | The fetcher's update request, the parsing of Google's answer, and CRX3 unpacking |

The tests are in `tools/tests/test_cef_packaging.py` and run offline:
`python3 -m unittest -v tools/tests/test_cef_packaging.py`.

## Build

You need an x86_64 Linux host with at least 150 GB free and 16 GB of RAM (32 GB
or more is better). The build takes hours. Run Chromium's
`build/install-build-deps.sh` once, as CEF's Linux build guide says.

    tools/cef/build-cef.sh --dry-run              # check the host, print the plan
    tools/cef/build-cef.sh --work-dir /big/disk/cef-build

The work directory may not contain whitespace, because `automate-git.py` splits
on it. Every run passes `--force-build`, so a retry, or a change to
`ROMACS_CEF_GN_EXTRA`, regenerates the GN arguments and runs Ninja
incrementally instead of being skipped.

The pin is the CEF that `tools/install.sh` installs: branch `8127`, commit
`8900448` (CEF 158.0.7, Chromium 158.0.8127.108). To move it, pass
`--branch`/`--checkout` and change the defaults in `build-cef.sh`.

The script sets these GN arguments. The first four groups were checked against
Chromium's tag 158.0.8127.108 and CEF's branch 8127; the rest were not:

- **`proprietary_codecs=true ffmpeg_branding=Chrome`**: H.264, AAC and MP3.
  `proprietary_codecs` defaults to false outside Chrome-branded builds
  (`build/config/features.gni`). This is the reason the build exists.
- **`enable_platform_hevc=true enable_hevc_parser_and_hw_decoder=true`**: HEVC.
  Both are real `declare_args` in `media/media_options.gni`, and both default to
  true on Linux once `proprietary_codecs` is set. Setting them states the
  intent.
- **`use_vaapi=true`**: from `media/gpu/args.gni`. It is already the default on
  Linux x64 with X11 or Wayland.
- **`enable_widevine=true`**: CEF's `tools/gn_args.py` requires it, so stock CEF
  has it too.
- **`is_official_build=true`** (not verified): CEF's `gn_args.py` allows it
  without a debug build. The script passes `--with-pgo-profiles`, on the
  assumption that an official build wants PGO profiles.
- **`use_sysroot=true symbol_level=1 is_cfi=false`** (not verified): CEF's
  usual Linux release settings, from its build guide. The sysroot gives a
  portable glibc baseline. CEF's `gn_args.py` recommends `use_sysroot=false` by
  default, so drop it if the sysroot gets in the way.

Also unread: where `ffmpeg_branding` is declared (the tag's
`third_party/ffmpeg/ffmpeg_options.gni` returned 404), and the defaults of
`chrome_pgo_phase`, `symbol_level` and `is_cfi`. If the official build
complains about PGO, add `ROMACS_CEF_GN_EXTRA='chrome_pgo_phase=0'`.
`ROMACS_CEF_GN_EXTRA` takes any extra arguments.

## Package and release

    tools/cef/package-cef.sh \
      --name cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_linux64_romacs \
      WORK/code/chromium/src/cef/binary_distrib/cef_binary_*_linux64_minimal out/

- **What it keeps.** It takes only an upstream binary distribution, and only its
  `Release/`, `Resources/` and `LICENSE.txt` go into the archive, under one
  top-level directory. A flat runtime such as `/usr/lib/cef`, or a tree without
  `LICENSE.txt`, is refused. Links are resolved and setuid bits are dropped.
- **No CDM, ever.** A tree holding a `WidevineCdm` directory or a
  `libwidevinecdm` file is refused: Google's CDM is never redistributed.
- **What it checks.** The script checks the archive with the same rule
  `tools/install.sh`'s `cef_dir_valid` uses. The tests also run install.sh's
  own `place_cef` on archives built this way.
- **Determinism.** Files are sorted, owned by 0, and stamped
  `$SOURCE_DATE_EPOCH` (default 0). `xz` runs single-threaded, which takes a
  few minutes for a full libcef.

To publish:

    gh release create cef-158.0.7-romacs1 --repo romacs-org/cef-builds \
      --title 'CEF 158.0.7 (Chromium 158.0.8127.108), full codecs' \
      out/*.tar.xz out/SHA256SUMS

Then bump `tools/install.sh`: set `default_cef_version` and `default_cef_url`
(the release asset URL), and set `default_cef_sha256` from `SHA256SUMS`. The
installer unpacks with `tar -xf`, so `.tar.xz` needs `xz` on the user's machine.
The installer checks for `bzip2` only when the URL ends in `.bz2`; it should
check for `xz` the same way when it moves to these archives.

## Widevine

**How CEF 158 loads the CDM on Linux.** CEF's `root_cache_path`, the helper's
profile, is Chromium's user data directory. The zygote loads the CDM at
startup from the directory named in
`PROFILE/WidevineCdm/latest-component-updated-widevine-cdm`, a JSON file of
the form `{"Path": "DIR"}`. `DIR` holds `manifest.json` and
`_platform_specific/linux_x64/libwidevinecdm.so`.

CEF 158 has no CEF registration API for the CDM: its bindings in
`crates/vendor/cef` name none. The `libcef.so` on the development machine (Arch's
CEF 158.0.6) contains no `widevine-cdm-path` switch string, but it does contain
the log line `Registering hinted Widevine`.

Real Chromium 158 loads a CDM through such a hint even when the hint points
outside the profile, both at a fetched directory and at a symlinked flat copy:
the zygote's processes map `libwidevinecdm.so`. A profile without a hint maps it
in no process.

**Where the CDM comes from.**

- **The component updater.** CEF's `gn_args.py` requires `enable_widevine`, so
  CEF builds have the Widevine component. It fetches the CDM into the profile
  and writes the hint, and on Linux the CDM is used only from the next start.
  This was observed with Arch's CEF build: a real Romacs profile held
  `WidevineCdm/4.10.3112.0` plus the hint. It was not checked on the CDN builds.
- **A CDM already on the machine.** On a profile with no usable hint, the helper
  writes one before CEF starts (`crates/romacs-browser/src/widevine.rs`).
  - **Where it looks.** First the fetched CDM in `$XDG_DATA_HOME/romacs/widevine`,
    then Chrome's, Chromium's, Brave's and Vivaldi's install directories.
  - **What counts.** A `manifest.json` that is a JSON object naming a `version`
    and the `x-cdm-module-versions`, `x-cdm-interface-versions` and
    `x-cdm-host-versions` Chromium checks. A hint naming anything else is
    replaced.
  - **Which one it takes.** The newest version wins.
  - **A flat copy** (the library beside its manifest) is linked into Chromium's
    layout inside the profile, as `WidevineCdm/romacs-linked-VERSION`.
  - **Two helpers at once.** Each builds its files under a name of its own and
    renames them into place, so two helpers starting on one profile cannot
    collide.
  - **A usable hint** is never changed, so the updater's own download stays in
    charge.
- **`fetch-widevine.sh`.** It asks Google's component update service
  (`update.googleapis.com/service/update2/json`, app
  `oimompecagnajdejgnnjijobebaeigek`) for the Linux x64 package, as Chromium
  and other Chromium-based browsers do.
  - **The download.** It takes only plain HTTPS URLs whose host is one of
    Google's download hosts, matched whole. It fetches the CRX3 and checks it
    against the SHA-256 the service names. The CRX signature itself is not
    verified.
  - **What it accepts.** The manifest must be the object described above, and the
    library an x86-64 ELF shared object.
  - **Install.** It unpacks the CDM in Chromium's layout, with the marker
    `.romacs-widevine-managed`. It replaces only a directory that is empty or
    holds that marker. The old CDM waits beside the new one until the new one
    is renamed into place, and comes back if the run fails.
  - **Old sources.** The old `dl.google.com/widevine-cdm/*.zip` downloads are
    gone. A DRM vendor (Axinom) reports that CDMs older than the 2025-11 release
    were revoked in 2026-01.

**The fetched CDM lives beside CEF, not inside it.** `tools/install.sh` replaces
`$XDG_DATA_HOME/romacs/cef` whole when it installs or upgrades CEF, and removes
it on `--uninstall`, so the CDM lives in `$XDG_DATA_HOME/romacs/widevine`.

**What Widevine gives on Linux.** Linux has only software Widevine (L3), and no
Verified Media Path. VMP signing and CDM host verification exist only on
Windows and macOS. Services that require VMP or hardware DRM (L1) treat every
Linux browser the same: they cap resolution, often at 720p or 1080p, or refuse
some titles. Nothing in this build changes that.
