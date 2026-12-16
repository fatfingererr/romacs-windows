# Download and Verification

Romacs for Windows is a native downstream port of [Romacs](https://github.com/romacs-org/romacs). This page will carry its Windows packages, checksums, signatures, and signing key.

::: warning No package is released yet
The Windows port is still under development. Every value marked **Pending** will be filled in with the first release.
:::

**Latest release:** Pending

## Downloads

| Architecture | Artifact | Download | PGP signature | Size |
| --- | --- | --- | --- | --- |
| Windows x64 | Installer (`.exe`) | Pending | Pending | Pending |
| Windows x64 | Portable (`.zip`) | Pending | Pending | Pending |
| Other | `SHA256SUMS` | Pending | Pending | Pending |
| Source | Git repository | [GitHub repository](https://github.com/fatfingererr/romacs-windows) | — | — |

**Requirements:** Pending. The first release's notes will state them.

Download only from this page or the fork's [GitHub Releases](https://github.com/fatfingererr/romacs-windows/releases), and verify a file before running it.

## Verify a download

Open PowerShell in the directory containing the downloaded files. These commands use the installer filename; substitute the portable archive filename when verifying that artifact.

### SHA-256

The computed hash must match the artifact's line in `SHA256SUMS`, using either uppercase or lowercase hexadecimal. A matching checksum detects a damaged download, but does not identify who produced the file.

```powershell
Get-FileHash .\romacs-x86_64-windows-setup.exe -Algorithm SHA256
Get-Content .\SHA256SUMS
```

### PGP signature

Install Gpg4win unless `gpg` is already available, then open a new PowerShell window:

```powershell
winget install --id GnuPG.Gpg4win
```

Import the signing key and verify the artifact against its detached signature:

```powershell
gpg --import romacs-windows.asc
gpg --verify romacs-x86_64-windows-setup.exe.asc romacs-x86_64-windows-setup.exe
```

`gpg` must report a good signature, and the complete primary-key fingerprint must match the fingerprint below. A warning that the key is not certified means only that you have not marked it as trusted on your machine.

::: danger Stop if verification fails
If the signature is bad or the fingerprint differs, do not run the file.
:::

## Signing key

| Field | Value |
| --- | --- |
| User ID | Pending |
| Full primary-key fingerprint | Pending |
| Public key | `romacs-windows.asc` — Pending |

## Questions

<details>
<summary>Is this an official Romacs release?</summary>

No. It is a downstream fork that brings Romacs to Windows natively. Romacs itself is developed at [romacs-org/romacs](https://github.com/romacs-org/romacs).

</details>

<details>
<summary>Should I choose the installer or portable build?</summary>

Choose the installer for most installations. The portable build is a zip archive: unpack it and run Romacs from that directory without installing it.

</details>

<details>
<summary>Where is the Linux build?</summary>

Use upstream's [Releases](https://github.com/romacs-org/romacs/releases) and [installation instructions](https://github.com/romacs-org/romacs#install).

</details>

<details>
<summary>Where do I report a problem?</summary>

Windows package reporting: Pending. For behavior that also occurs on Linux, use [upstream's issue tracker](https://github.com/romacs-org/romacs/issues).

</details>

## Release checklist

This section is for maintainers preparing the first release.

1. Upload `romacs-x86_64-windows-setup.exe`, `romacs-x86_64-windows.zip`, their detached `.asc` signatures, `SHA256SUMS`, and `SHA256SUMS.asc` to GitHub Releases.
2. Export the public key as `docs/public/romacs-windows.asc`. Never place the private key in this repository.
3. Replace every **Pending** value with the release version, date, requirements, artifact URL, signature URL, size, reporting destination, key user ID, and full fingerprint.
4. Use release URLs of the form `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`, keeping each displayed size tied to its tag and artifact.
5. Remove the unreleased warning only after the files and verification instructions have been checked end to end.
