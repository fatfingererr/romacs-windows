# Signature Verification

`SHA256SUMS.sig` is an SSH signature over `SHA256SUMS`. A good signature, made by the key whose fingerprint is on the [Signing Key](/download/signing-key) page, shows that the project published these sums; together with [SHA-256 Verification](/download/sha256) it covers the zip.

## Is ssh-keygen there? {#is-ssh-keygen-there}

The check needs `ssh-keygen` 8.1 or later, part of Windows's optional OpenSSH Client. Many Windows installations have it; some do not. In PowerShell:

```powershell
where.exe ssh-keygen
ssh -V
```

A path and `OpenSSH_for_Windows_8.1` or later: go on. "Could not find files", "not recognized", or an older version: see [Without Windows's ssh-keygen](#without-ssh-keygen).

## Verify

Put `SHA256SUMS`, `SHA256SUMS.sig` and `romacs-windows-allowed-signers` in the folder with the zip, and run this line in PowerShell there, as it is:

```powershell
cmd /d /c "ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS"
```

It must print:

```text
Good "file" signature for romacs-windows-release with ED25519 key SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY
```

Use the line as it is: piping the file into `ssh-keygen` in PowerShell changes its bytes, and a good signature then fails.

**Then compare the fingerprint it prints with the one on the [Signing Key](/download/signing-key) page**, character for character. Do not compare it with a file that came with the download: `romacs-windows-allowed-signers` comes from the same release as the zip, so on its own it cannot vouch for it. You can also make that file yourself from the key line on the Signing Key page.

::: danger If a check fails
If the file is not intact, the signature is bad, or the fingerprint differs, do not run anything from the zip.
:::

## Without Windows's ssh-keygen {#without-ssh-keygen}

- With Git for Windows installed, use its own. Paste this line, single quotes included:

  ```powershell
  cmd /d /c '"C:\Program Files\Git\usr\bin\ssh-keygen.exe" -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS'
  ```

  If Git was installed for you only, its folder is usually `%LOCALAPPDATA%\Programs\Git`: put that in place of `C:\Program Files\Git`.
- Or run `ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS` in WSL, or on another computer with OpenSSH 8.1 or later.
- Or, with no tool, compare the three lines of `SHA256SUMS` with the ones in the message of the signed tag `windows/v0.3.0-win.alpha.1` on the fork's [tags page](https://github.com/fatfingererr/romacs-windows/tags), where GitHub shows it Verified. That relies on GitHub's check instead of your own.

Adding the OpenSSH Client to Windows (Settings, System, Optional features) needs an administrator.

## Which source it came from

`BUILD-INFO.txt` names the source commit and tree. They must be those of the signed tag `windows/v0.3.0-win.alpha.1`: commit `9df2f04a4c1c08be0ce1bb8b56826f7b3e26d865`, tree `253271256b53e620df7af9c7fdffb71692d1cfad`.

These checks do not prove that the programs were built from that source. The build is not bit-for-bit reproducible; the source and the build recipe are published so that anyone can rebuild and compare.

## Three kinds of signature

| | Covers | In this Alpha |
| --- | --- | --- |
| Git signatures | the release commit and the tag, signed with the key on the [Signing Key](/download/signing-key) page; GitHub shows them Verified | yes |
| The archive signature | `SHA256SUMS.sig` over `SHA256SUMS`, which lists the downloads: the check above | yes |
| Authenticode | Windows's own signature on the programs | **no**: Windows may warn that the publisher is unknown. A good archive signature does not change that warning |
