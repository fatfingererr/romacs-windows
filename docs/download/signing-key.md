# Signing Key

Releases of Romacs for Windows are signed with one SSH key. Compare the fingerprint that `ssh-keygen` prints with the one on this page, not with a file that came with the download.

| | |
| --- | --- |
| Type | ED25519 (SSH) |
| Fingerprint | `SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY` |
| Public key | `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j` |
| Principal | `romacs-windows-release`, namespace `file` |
| Also at | the fork's [README](https://github.com/fatfingererr/romacs-windows/blob/windows/v0.3.0-win.alpha.1/README.md) (in the signed release commit); GitHub's list of the maintainer's [SSH signing keys](https://api.github.com/users/fatfingererr/ssh_signing_keys), the key that signs the fork's commits and tags. Each release's notes repeat it, but they sit beside the downloads: compare with this page or the README |

To make `romacs-windows-allowed-signers` from this page instead of downloading it, in PowerShell, in the download folder:

```powershell
Set-Content romacs-windows-allowed-signers 'romacs-windows-release namespaces="file" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j'
```

**Rules.**

- Compare the whole fingerprint, every character, not a part of it.
- A different fingerprint is a different key: do not run what it signed.
- The private key is never in this site or in the release downloads.
