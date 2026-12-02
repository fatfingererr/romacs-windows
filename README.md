<!-- perfbench-lead-begin -->
# Romacs

A Lisp machine in Rust with a Smalltalk-style live image: isolated worker VMs,
decoupled GPU rendering, direct C FFI, and native agent orchestration.  Ready
out of the box — tree-sitter, fuzzy completion, embedded terminal, PDF reader,
themes, and agents work on first launch.

- **Live image.**  World snapshots, atomic session images, and live Lisp
  updates carry buffers, windows, histories, and running sessions across
  supervised restarts — closer to a Pharo image than a cold-boot text editor.
- **Isolated worker VMs.**  Message-passing isolates run parses, searches,
  syncs, and background loads over frozen snapshots off the main VM.
- **Composable syntax engine.**  Monoidal rope syntax summaries skip untouched
  text on edits; tree-sitter queries compile and match natively in Rust.
- **Direct C FFI.**  Call any shared library straight from Lisp via `libffi`,
  with no C glue required.
- **Decoupled GPU display & agents.**  Immutable frame snapshots hand off to a
  dedicated `wgpu` render thread; Claude, Codex, and multi-agent sessions live
  inside the machine with every buffer, window, and process open to Lisp and
  MCP.
- **Emacs Lisp runtime.**  Programmable top to bottom in Emacs Lisp and held to
  the GNU test suite — existing packages and init files carry over if you have
  them.

For a full overview of Romacs's design and repository layout, see
[ARCHITECTURE.md](ARCHITECTURE.md).

## Comparison with similar programs

### GNU Emacs

The OG Emacs.  Romacs brings ~15× faster key input, 100×+ faster syntax
parsing, GPU rendering, isolated worker VMs, and a complete out-of-the-box
setup.  It also gives you real freedom to modify the machine as you wish:
direct `libffi` binds any shared library or external program straight from
Lisp, with no module gatekeeping deciding what software you are allowed to run.

| | Romacs | GNU Emacs | |
| --- | ---: | ---: | ---: |
| Syntax parse a 40K-line C file (10 edits) | **1.63 ms** | 256 ms | **157×** |
| Open a 15 MB C header, UI freeze | **139 ms** | 5.26 s | **38×** |
| Fuzzy file-find across 5,000 files (`C-x C-f`) | **6.98 ms** | 171 ms | **24×** |
| Type a key in a 40K-line C file | **2.5 ms** | 42.8 ms | **17×** |
| Fontify a 40K-line C file | **749 ms** | 2.01 s | **2.7×** |
| Open a 15 MB C header | **2.59 s** | 5.39 s | **2.1×** |
| Open a 40K-line C file | **580 ms** | 1.07 s | **1.8×** |

Full results, losses included: [doc/benchmarks.md](doc/benchmarks.md).
<!-- perfbench-lead-end -->

## Install

```sh
curl -fsSL https://thanosapollo.org/romacs/install.sh | bash
```

Romacs runs on x86_64 Linux with glibc 2.39 or newer, such as Ubuntu 24.04,
Debian 13 and Arch, in a Wayland or X11 session with a Vulkan driver.  The installer
checks the download against its `SHA256SUMS`, installs under `~/.local`, and
asks before using `sudo`, only to add missing system libraries.

Options go after `bash -s --`.  `--nightly` installs the rolling build of
`beta`, the development branch, and `--uninstall` removes Romacs and leaves
your init and data:

```sh
curl -fsSL https://thanosapollo.org/romacs/install.sh | bash -s -- --nightly
curl -fsSL https://thanosapollo.org/romacs/install.sh | bash -s -- --uninstall
```

## Build and run

On Linux with a Wayland or X11 session, install the Rust toolchain specified in
`rust-toolchain.toml` and the native dependencies in `nix/dependencies.nix`.

From the repository root:

```sh
cargo build --release --locked -p romacs-vm-gui
tools/romacs
```

## Licence

Romacs is a modified version of GNU Emacs, not affiliated with the FSF or the
GNU Project; see [NOTICE](NOTICE).
