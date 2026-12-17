# Signature Verification

A valid detached signature binds the artifact bytes to a signing key. The full primary-key fingerprint must also match the release's published fingerprint.

Install Gpg4win when `gpg` is unavailable:

```powershell
winget install --id GnuPG.Gpg4win
```

Open a new PowerShell window, import the public key, and verify both the manifest and the selected artifact:

```powershell
gpg --import .\romacs-windows.asc
gpg --verify .\SHA256SUMS.asc .\SHA256SUMS
gpg --verify .\romacs-x86_64-windows-setup.exe.asc .\romacs-x86_64-windows-setup.exe
```

**Acceptance requires all three conditions:**

- `gpg` reports a good signature;
- the signed filename matches the downloaded artifact;
- the complete primary-key fingerprint matches the release's fingerprint.

::: danger Verification failure
A bad signature, an unexpected fingerprint, or a filename mismatch means the artifact must not be run or installed.
:::

A warning that the key is not certified describes local trust configuration; it does not replace fingerprint comparison.
