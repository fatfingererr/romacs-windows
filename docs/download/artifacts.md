# Artifact Types

Each artifact serves a distinct installation or verification role. Release notes supply the version-specific requirements and file sizes.

| Artifact | Purpose |
| --- | --- |
| `romacs-x86_64-windows-setup.exe` | Guided Windows x64 installation |
| `romacs-x86_64-windows.zip` | Portable Windows x64 directory |
| `SHA256SUMS` | Expected SHA-256 for each released file |
| `SHA256SUMS.asc` | Detached signature authenticating the manifest |
| Artifact-specific `.asc` | Detached signature for one installer or archive |
| `romacs-windows.asc` | Public signing key for fingerprint and signature verification |
| Source repository | Source inspection and independent build |

**Installer versus portable.** The installer manages installation; the portable archive is unpacked into a directory and launched there.

**Version binding.** Download every verification file from the same release tag as the artifact. Do not combine an artifact from one tag with a manifest or signature from another.
