# Artifact Types

Each release of Romacs for Windows publishes six files under one tag. Their names carry the version; the source archive's name carries the first twelve digits of the release commit.

| Artifact | Role |
| --- | --- |
| `romacs-VERSION-x86_64-windows.zip` | The portable program for Windows x64. Extract it to a folder of its own and start `romacs.cmd` there. Nothing is installed. |
| `romacs-VERSION-x86_64-windows.BUILD-INFO.txt` | The build's identity: source commit and tree, compiler, C runtime, each program's size and SHA-256, the source archive's SHA-256, and the DLLs each program imports. The same file is inside the zip. |
| `romacs-COMMIT12-source.tar.gz` | The complete corresponding source: the commit's tree, every Rust package the build links (vendored, so it builds offline) and the build scripts. |
| `SHA256SUMS` | SHA-256 of the zip, its BUILD-INFO and the source archive. |
| `SHA256SUMS.sig` | An SSH signature over `SHA256SUMS` (namespace `file`, principal `romacs-windows-release`). |
| `romacs-windows-allowed-signers` | The signing key, in `ssh-keygen`'s allowed-signers format. It comes with the release, so on its own it proves nothing: compare its key with the [Signing Key](/download/signing-key) page. |

For 0.3.0-win.alpha.1, VERSION is `0.3.0-win.alpha.1` and COMMIT12 is `9df2f04a4c1c`.

**No installer.** This Alpha has the portable zip only.

**GitHub's own archives.** GitHub adds "Source code (zip)" and "Source code (tar.gz)" to every release by itself. They hold the repository at the tag without the vendored Rust packages, and `SHA256SUMS` does not cover them; the `-source.tar.gz` file is the complete source.

**Version binding.** Download every verification file from the same release tag as the zip. Do not combine a zip from one tag with a manifest or signature from another.
