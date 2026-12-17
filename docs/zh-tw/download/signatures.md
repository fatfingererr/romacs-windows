# 簽章驗證

有效的分離式簽章把成品位元組繫結到簽章金鑰。完整主金鑰指紋還必須與發行版本公佈的指紋相符。

如果無法使用 `gpg`，請安裝 Gpg4win：

```powershell
winget install --id GnuPG.Gpg4win
```

開啟新的 PowerShell 視窗，匯入公開金鑰，並驗證清單與所選成品：

```powershell
gpg --import .\romacs-windows.asc
gpg --verify .\SHA256SUMS.asc .\SHA256SUMS
gpg --verify .\romacs-x86_64-windows-setup.exe.asc .\romacs-x86_64-windows-setup.exe
```

**接受成品必須同時滿足三個條件：**

- `gpg` 報告簽章良好；
- 被簽章檔名與下載成品相符；
- 完整主金鑰指紋與發行版本指紋相符。

::: danger 驗證失敗
簽章無效、指紋不符或檔名不相符時，都不得執行或安裝該成品。
:::

金鑰未經認證的警告描述本機信任配置，不能替代指紋比對。
