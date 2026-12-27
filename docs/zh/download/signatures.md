# 签名验证

`SHA256SUMS.sig` 是对 `SHA256SUMS` 的 SSH 签名。一个有效的签名，若由指纹列在[签名密钥](/zh/download/signing-key)页上的那把密钥所签，就表示这些校验和由本项目发布；再加上 [SHA-256 验证](/zh/download/sha256)，就覆盖了 zip。

## 有没有 ssh-keygen？ {#is-ssh-keygen-there}

验证需要 `ssh-keygen` 8.1 或更新版本，它属于 Windows 的可选功能 OpenSSH 客户端。许多 Windows 已经装有它，有些没有。在 PowerShell 中先检查：

```powershell
where.exe ssh-keygen
ssh -V
```

显示一个路径，并且是 `OpenSSH_for_Windows_8.1` 或更新版本：继续。显示 "Could not find files"、"not recognized" 或较旧的版本：见[没有 Windows 自带的 ssh-keygen 时](#without-ssh-keygen)。

## 验证

把 `SHA256SUMS`、`SHA256SUMS.sig` 和 `romacs-windows-allowed-signers` 放到 zip 所在的文件夹，在那里的 PowerShell 中原样运行这一行：

```powershell
cmd /d /c "ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS"
```

它必须输出：

```text
Good "file" signature for romacs-windows-release with ED25519 key SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY
```

请原样使用这一行：在 PowerShell 中用管道把文件传给 `ssh-keygen` 会改变它的字节，有效的签名也会因此验证失败。

**然后把它输出的指纹与[签名密钥](/zh/download/signing-key)页上的指纹逐字比对。** 不要与随下载一起得到的文件比对：`romacs-windows-allowed-signers` 与 zip 来自同一个发行版，单凭它无法为 zip 作保。你也可以用签名密钥页上的密钥行自己生成这个文件。

::: danger 验证失败时
如果文件不完整、签名无效或指纹不同，不要运行 zip 中的任何东西。
:::

## 没有 Windows 自带的 ssh-keygen 时 {#without-ssh-keygen}

- 如果装有 Git for Windows，就用它自带的。粘贴这一行，单引号也要包括在内：

  ```powershell
  cmd /d /c '"C:\Program Files\Git\usr\bin\ssh-keygen.exe" -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS'
  ```

  如果 Git 只为你一个用户安装，它的文件夹通常是 `%LOCALAPPDATA%\Programs\Git`：用它代替 `C:\Program Files\Git`。
- 或者在 WSL 中，或在另一台装有 OpenSSH 8.1 或更新版本的电脑上，运行 `ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS`。
- 或者不用任何工具：把 `SHA256SUMS` 的三行与本 fork [标签页](https://github.com/fatfingererr/romacs-windows/tags)上签名标签 `windows/v0.3.0-win.alpha.1` 消息中的三行比对，GitHub 在那里把它标为 Verified。这依靠的是 GitHub 的检查，而不是你自己的。

在 Windows 中添加 OpenSSH 客户端（设置、系统、可选功能）需要管理员权限。

## 它来自哪份源码

`BUILD-INFO.txt` 写明了源码的 commit 与 tree。它们必须与签名标签 `windows/v0.3.0-win.alpha.1` 的相同：commit `9df2f04a4c1c08be0ce1bb8b56826f7b3e26d865`，tree `253271256b53e620df7af9c7fdffb71692d1cfad`。

这些检查不能证明程序确实由那份源码构建。构建并非逐位可重现；源码与构建方法都已公开，任何人都可以重新构建并比较。

## 三种签名

| | 覆盖范围 | 本 Alpha |
| --- | --- | --- |
| Git 签名 | 发布 commit 与标签，用[签名密钥](/zh/download/signing-key)页上的密钥签名；GitHub 将它们标为 Verified | 有 |
| 压缩包签名 | `SHA256SUMS.sig` 对 `SHA256SUMS` 的签名，后者列出各下载文件：即上面的验证 | 有 |
| Authenticode | Windows 自己对程序的签名 | **没有**：Windows 可能警告发布者未知。有效的压缩包签名不会改变这个警告 |
