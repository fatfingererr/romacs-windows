# Download and Verification

**Current Alpha: 0.3.0-win.alpha.1**, published 27 December 2026, built on upstream Romacs `v0.3.0`. [Release notes](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1).

Romacs is a Lisp machine in Rust, with Emacs Lisp as its runtime. These are the packages of **Romacs for Windows**, a friendly downstream port that follows [upstream Romacs](https://github.com/romacs-org/romacs) release by release and runs natively on Windows. It is not an official Romacs release.

::: warning Alpha
0.3.0-win.alpha.1 was tested on Windows 11 26H2 only (see [Requirements](#requirements)). Expect defects, keep copies of files you care about, and read the release notes' *Known limitations* before you rely on it.
:::

## Files

| File | What | Size |
| --- | --- | --- |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.zip](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.zip) | Portable program for Windows x64: extract and run, nothing installed | 52.9 MiB |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt) | The build's commit, tree and program sums, as inside the zip | 3.8 KiB |
| [SHA256SUMS](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS) | SHA-256 of the zip, its BUILD-INFO and the source | 331 bytes |
| [SHA256SUMS.sig](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS.sig) | Its SSH signature | 294 bytes |
| [romacs-windows-allowed-signers](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-windows-allowed-signers) | The signing key, for `ssh-keygen` | 122 bytes |
| [romacs-9df2f04a4c1c-source.tar.gz](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-9df2f04a4c1c-source.tar.gz) | The complete corresponding source, every Rust package included | 170.4 MiB |

There is no installer in this Alpha. Download only from this site or the fork's [GitHub Releases](https://github.com/fatfingererr/romacs-windows/releases), and [verify a file](/download/sha256) before you run it.

## Requirements

- 64-bit (x64) Windows 11.
- A graphics driver with Vulkan. Without Vulkan, Direct3D 12 is tried; that was not tested.
- About 180 MB of disk for the extracted folder.
- Nothing else to run the editor: no Rust, MSYS2 or WSL. The programs import, of the C runtime, only the Universal CRT that is part of Windows (`BUILD-INFO.txt` lists their imports), so no Visual C++ Redistributable should be needed; both tested PCs had that runtime installed, so a PC without it was not tried.
- For agents: Claude Code or Codex, installed and signed in. For version control and separate agent worktrees: Git for Windows.

**Tested on:** Windows 11 26H2, build 26300.10251, on two PCs: a laptop with NVIDIA graphics and a mini PC with integrated Intel graphics. Nothing else is claimed.

**Not tested:** Windows 10, Windows 11 before 26H2, virtual machines, remote desktop, software rendering, Direct3D 12, other graphics vendors, high DPI, several screens. They may work; reports are welcome. Nothing older than Windows 10 version 1903 can work. There is no Arm build.

## What works in the Alpha

| Area | 0.3.0-win.alpha.1 |
| --- | --- |
| Editor: GPU window, fonts with CJK fallback, IME, clipboard, saving with ACLs and backups | yes |
| Emacs Lisp runtime; GNU's Lisp | yes |
| Processes; `M-x shell`; `M-x eshell` | yes |
| Terminals (ConPTY), local and over `/ssh:` | yes (over `/ssh:`: tried with an earlier build); a terminal does not follow a shell into a `\\host\share` path (a mapped drive or a link to a share is still followed) |
| Remote files over `/ssh:` | yes (tried with an earlier build) |
| Claude Code and Codex sessions, approvals (Romacs asks you by default, for what the agent's program asks about), board | yes |
| MCP tools, delegation across worktrees | yes |
| Agent sessions that outlive the editor | opt-in; by default a session ends with the editor, and goes on with your next message |
| Crash recovery of unsaved text | yes, from the last checkpoint |
| World images, worker VMs, terminals that outlive the editor | not yet |
| Network from Lisp (package archives, mail), the browser, PDF, opening links in a web browser | not yet |
| Installer, Authenticode signature | not yet |

The [release notes](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1) list the known limitations. The ones most people meet:

- Windows may warn of an unknown publisher (no Authenticode).
- Closing the console window that opens with Romacs ends it without asking about unsaved buffers: quit with `C-x C-c`.
- Signing out of Windows is expected to end Romacs like a crash (not tested): unsaved text since the last checkpoint would be lost.
- Links do not open in a web browser yet.
- Old console programs' CJK text may show wrong.

## Read next

<ArchifyDiagram name="download-index" />

1. [Artifact Types](/download/artifacts): what each of the six files is.
2. [SHA-256 Verification](/download/sha256): the file is intact.
3. [Signature Verification](/download/signatures): the project signed it.
4. [Signing Key](/download/signing-key): the fingerprint to compare.
5. [Download FAQ](/download/faq): official status, warnings, feedback, upgrading.
6. [Release Checklist](/download/release-checklist): what the maintainer does for each release.

## Versions

| Version | Date | Upstream | Notes |
| --- | --- | --- | --- |
| [0.3.0-win.alpha.1](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1) | 2026-12-27 | v0.3.0 | First Alpha |

A version is upstream's version, `-win`, then this port's own maturity and number. Earlier "preview" zips were never public releases. Upstream's own packages are in its [Releases](https://github.com/romacs-org/romacs/releases).
