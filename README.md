# Romacs for Windows

A native Windows port of [Romacs](https://github.com/romacs-org/romacs), the
Lisp machine in Rust with Emacs Lisp as its runtime.  The same evaluator,
collector, GPU display and agent orchestration as on Linux, built with MSVC
and running on Windows itself, with no WSL, MSYS2 or Cygwin at run time.  This is a friendly downstream fork: Romacs is developed upstream, on Linux, and this fork follows its releases, keeping its own changes to what Windows needs.  It is not an official Romacs release.  The first Windows Alpha, **0.3.0-win.alpha.1**, is built on upstream's v0.3.0; whatever Linux Romacs has that Windows does not have yet is marked **TBD**.

- **Native Windows editor.**  `romacs-vm-gui.exe` opens a `winit` window and
  draws through `wgpu` on Vulkan from its own render thread, finds fonts in
  the Windows font folders with CJK fallback, and takes the Microsoft IME's
  composition, the clipboard and the mouse.  Files are saved under Windows's
  own rules, with their ACLs, locks and backups kept.
- **Emacs Lisp runtime.**  The evaluator, collector, reader and compiler are
  Linux's, the reader and compiler made to grow Windows's smaller native
  stack as they nest.  GNU's loadup reaches all 132 of its load sites, and the
  core Lisp suite agrees with Linux Romacs on 2,532 of 2,536 cases.
- **Composable syntax engine.**  The tree-sitter grammars are linked into the
  executable and parse natively, as on Linux: `c-ts-mode` and its kin need no
  DLL.
- **Processes and agents.**  Lisp's asynchronous processes run natively
  through Romacs's own select, channels and sentinels.  Romacs's own agent
  sessions run Claude Code and Codex, with `romacs-agent-host` as the
  editor's child over stdio.
- **Live image.**  TBD.  World snapshots and session images need mappings at
  fixed addresses that the port does not make yet, so every start loads GNU's
  Lisp from source: 1.5 s for `-Q --batch` and 2.0 s to an idle window,
  against GNU's 0.19 s and 0.41 s.
- **Isolated worker VMs.**  TBD.  On Linux worker VMs start from a shared
  file heap; Windows has neither yet, so parses, searches and loads run on the
  main VM.
- **Direct C FFI.**  Built on `libffi`, and libraries load without searching
  `PATH` or the current directory; Lisp's foreign-call tests have not been run
  on Windows yet.

## Where it stands (0.3.0-win.alpha.1)

**[0.3.0-win.alpha.1](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1)**, the first
Alpha, on upstream's v0.3.0, built with the hybrid C runtime: Microsoft's compiler runtime inside the programs, the Universal
CRT Windows's own.  It is tested on Windows 11 only; the release notes name the builds.  Windows 10 and Windows 11 before 24H2
are not tested.

| | Alpha 1 |
| --- | --- |
| Editor: GPU window, Windows fonts with CJK fallback, IME, clipboard, saving with ACLs, locks and backups | yes |
| Emacs Lisp: evaluator, collector, compiler, one bounded native stack | yes |
| Processes, `M-x shell` (`cmd.exe`, MSYS2 bash), `M-x eshell` | yes |
| Terminals on ConPTY (`M-x romacs-term`), here and over `/ssh:` | yes; a terminal does not follow a shell into a network share |
| Remote files, `/ssh:` through Windows's OpenSSH | yes |
| Agents: Claude Code and Codex sessions, approvals (Romacs asks first by default), board, journal | yes |
| Romacs's MCP tools, delegation across worktrees | yes, over named pipes |
| Sessions that outlive the editor | opt-in (`romacs-agent-host-supervision`); by default sessions end with the editor |
| Unsaved text recovered after a crash (last checkpoint) | yes |
| Opening links in a web browser | TBD |
| Installer, Authenticode signature | no: a portable zip; the release is signed with an SSH key |
| World images, worker VMs, terminals that outlive the editor | TBD |
| Network from Lisp (package archives, mail), the browser, PDF | TBD |

Known limitations: [the release notes](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1).

## Comparison with similar programs on Windows

### GNU Emacs and Neomacs

The official GNU Emacs 31.1 for Windows (natively compiled) and Neomacs
0.0.22's Windows build, on the same pinned inputs and through the same Lisp as
upstream's Linux figures.  Romacs on Windows still loads its Lisp from source:
no compiled store and no world image yet.

| | Romacs | GNU Emacs | Neomacs | vs GNU Emacs | vs Neomacs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Syntax parse a 40K-line C file (10 edits) | **610 µs** | 258 ms | 53.5 ms | **423×** | **88×** |
| Open a 15 MB C header, UI freeze | **36.7 ms** | 820 ms | 911 ms | **22×** | **25×** |
| Fuzzy file-find across 5,000 files (`C-x C-f`) | **4.09 ms** | 282 ms | 284 ms | **69×** | **70×** |
| Type a key in a 40K-line C file | **1.77 ms** | 28.9 ms | 29.2 ms | **16×** | **16×** |
| Fontify a 40K-line C file | **367 ms** | 695 ms | 782 ms | **1.9×** | **2.1×** |
| Open a 15 MB C header | **37.1 ms** | 898 ms | 963 ms | **24×** | **26×** |
| Open a 40K-line C file | **47.9 ms** | 528 ms | 532 ms | **11×** | **11×** |

File-find compares Romacs's own completion with `fido-vertical-mode`, as
upstream's table does.  Measured on a 12th Gen Intel Core i7-12700H laptop,
median of 3 runs, wall time only (Windows has no `perf`), each engine with its
own `gc-cons-threshold` as upstream measures; with every engine's at Romacs's
128 MiB, the table's batch rows stay within noise.  Romacs still loses
where its missing world image shows: 1.5 s to run `-Q --batch` against GNU's
0.19 s, and 2.0 s to an idle window against GNU's 0.41 s.  The run also found
long loops of Lisp loaded from source that overflow the stack of Romacs's
evaluator thread on Windows; those rows have no Romacs figure.  These
figures are from 15 December, before the move to upstream's v0.3.0.  Long
loops no longer overflow the evaluator's stack in optimized builds (22
kinds of loop, 1.5 million times each); the table has not been measured
again.

Full results, losses and TBDs included:
[doc/benchmarks-windows.md](doc/benchmarks-windows.md).  Upstream's Linux
figures: [doc/benchmarks.md](doc/benchmarks.md).

#### TRAMP

`romacs-remote`, upstream's multiplexed replacement for GNU TRAMP's shell
scraping, runs on Windows with the same manager, cache and requests as on
Linux.  `/ssh:` goes through the OpenSSH client Windows brings, with
connection sharing turned off (Microsoft's client cannot share one), and is
tried on a real host.  `/tailscale:`, `/docker:` and `/podman:` take the same
code and are not tried yet.  If the OpenSSH client is missing, add it in
Settings, System, Optional features.

### T3Code

Romacs's built-in agent orchestration is heavily inspired by
[T3Code](https://github.com/pingdotgg/t3code).  Like T3Code, Romacs works as
an ADE by wrapping existing agent harnesses (Claude Code, Codex, `agy`) rather
than replacing them with a custom agent loop.

On Windows:

- **Works.**  `romacs-agent-start`, the chat, approvals, interrupt, stop,
  resume and fork, the journal and its replay, and the agent board, with real
  Claude Code and Codex sessions.  `romacs-agent-host` runs as the editor's
  child and speaks the same attach, write and note lines over its stdin and
  stdout (`CONTRACT.md`'s child supervision), so a session ends with the
  editor.
- **Works, over named pipes.**  The MCP relay that gives harnesses Romacs's
  own tools (`romacs-mcp`), delegation across worktrees, and sessions that
  outlive the editor, each with its own supervisor (off by default: set
  `romacs-agent-host-supervision` to `detached`).

### ChatGPT desktop, Playwright MCP and Chrome DevTools MCP

TBD.  The browser, `romacs-browser` and its `libcef`, is not built on Windows
yet, so the agent benchmarks upstream runs against these have no Windows
figures.

## Install

Download the portable zip from the
[download page](https://fatfingererr.github.io/romacs-windows/) or the
[release](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1), check it, extract it
anywhere, and open `romacs.cmd`.  Nothing is installed, and no administrator rights are needed.  Leave the console window that
opens with it alone: Ctrl-C and Ctrl-Break there end neither Romacs nor the programs it started, and closing it ends Romacs without
asking about unsaved buffers, keeping their text for its next start if it ends within the few seconds Windows gives it; quit with
`C-x C-c`.

Every release has a `SHA256SUMS` signed with the project's SSH key:

    fingerprint  SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY
    public key   ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j

Compare the fingerprint `ssh-keygen -Y verify` prints with this one, not with a file from the release.  `ssh-keygen` 8.1 or
later is part of Windows's optional OpenSSH Client; the download page shows how to tell whether you have it, and what to do if
not.  The release commit and tag also carry Git signatures (GitHub shows them Verified).  The programs have no Authenticode
signature, so Windows warns that the publisher is unknown.

The complete corresponding source, every Rust package included, is published beside the zip.

For Linux, see upstream's README.

## Build and run

The port lives on `windows/master`.  You need Windows 10 (1903 or later) or
11 on x64 with a Vulkan driver, and:

- Visual Studio 2022 Build Tools with the C++ workload and the Windows SDK;
- `rustup`, which installs the toolchain `rust-toolchain.toml` pins;
- MSYS2 in `C:\msys64` with `mingw-w64-ucrt-x86_64-make` and `pkg-config`,
  for jemalloc's `configure`, a shell script (MSVC compiles the library
  itself);
- FreeType built with MSVC: `tools/build-release-windows.ps1` makes it once
  from the `freetype-sys` package's own sources.

[doc/windows-build.org](doc/windows-build.org) says it all, from a checkout
to a folder that runs on another computer.

Clone with LF line endings, which the build checks:

```powershell
git clone -c core.autocrlf=false --branch windows/master https://github.com/fatfingererr/romacs-windows
```

Then, from PowerShell rather than Git Bash, whose `link` hides MSVC's:

```powershell
powershell -ExecutionPolicy Bypass -File tools\build-release-windows.ps1
target\x86_64-pc-windows-msvc\release\romacs-vm-gui.exe --loadup
```

The executable finds its Lisp in the checkout it was built from.  Without
`--loadup` it opens Romacs's own workspace instead of GNU's loadup.

## Problems and questions

Windows problems with a release: https://github.com/fatfingererr/romacs-windows/issues.  Please give your Windows version
(`winver`), your graphics adapter, and the first lines of the release's `BUILD-INFO.txt`; do not attach settings, session
journals or histories.  Anything that also happens on Linux belongs [upstream](https://github.com/romacs-org/romacs/issues).

See [NOTICE](NOTICE) for Romacs's relation to GNU Emacs.
