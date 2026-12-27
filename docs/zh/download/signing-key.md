# 签名密钥

Romacs for Windows 的发行版用同一把 SSH 密钥签名。请把 `ssh-keygen` 输出的指纹与本页上的指纹比对，而不是与随下载一起得到的文件比对。

| | |
| --- | --- |
| 类型 | ED25519（SSH） |
| 指纹 | `SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY` |
| 公钥 | `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j` |
| Principal | `romacs-windows-release`，命名空间 `file` |
| 也列于 | 本 fork 的 [README](https://github.com/fatfingererr/romacs-windows/blob/windows/v0.3.0-win.alpha.1/README.md)（在已签名的发布 commit 中）；GitHub 上维护者的 [SSH 签名密钥列表](https://api.github.com/users/fatfingererr/ssh_signing_keys)，即为本 fork 的 commit 与标签签名的密钥。每个发行版的说明也会重复列出，但它们与下载文件放在一起：请与本页或 README 比对 |

若要用本页的内容生成 `romacs-windows-allowed-signers`，而不是下载它，在下载文件夹的 PowerShell 中运行：

```powershell
Set-Content romacs-windows-allowed-signers 'romacs-windows-release namespaces="file" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j'
```

**规则。**

- 比对完整的指纹，每一个字符，而不是其中一部分。
- 指纹不同就是另一把密钥：不要运行它签名的东西。
- 私钥永远不会出现在本站或发行版的下载文件中。
