# 签名验证

有效的分离签名把构件字节绑定到签名密钥。完整主密钥指纹还必须与发布版本公布的指纹匹配。

如果无法使用 `gpg`，请安装 Gpg4win：

```powershell
winget install --id GnuPG.Gpg4win
```

打开新的 PowerShell 窗口，导入公开密钥，并验证清单与所选构件：

```powershell
gpg --import .\romacs-windows.asc
gpg --verify .\SHA256SUMS.asc .\SHA256SUMS
gpg --verify .\romacs-x86_64-windows-setup.exe.asc .\romacs-x86_64-windows-setup.exe
```

**接受构件必须同时满足三个条件：**

- `gpg` 报告签名良好；
- 被签名文件名与下载构件匹配；
- 完整主密钥指纹与发布版本指纹匹配。

::: danger 验证失败
签名无效、指纹不符或文件名不匹配时，都不得运行或安装该构件。
:::

密钥未经认证的警告描述本地信任配置，不能替代指纹比较。
