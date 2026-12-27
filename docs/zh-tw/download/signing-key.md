# 簽章金鑰

Romacs for Windows 的發行版以同一把 SSH 金鑰簽章。請把 `ssh-keygen` 輸出的指紋與本頁上的指紋比對，而不是與隨下載一起得到的檔案比對。

| | |
| --- | --- |
| 類型 | ED25519（SSH） |
| 指紋 | `SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY` |
| 公開金鑰 | `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j` |
| Principal | `romacs-windows-release`，命名空間 `file` |
| 也列於 | 本 fork 的 [README](https://github.com/fatfingererr/romacs-windows/blob/windows/v0.3.0-win.alpha.1/README.md)（在已簽章的發行 commit 中）；GitHub 上維護者的 [SSH 簽章金鑰清單](https://api.github.com/users/fatfingererr/ssh_signing_keys)，即為本 fork 的 commit 與標籤簽章的金鑰。每個發行版的說明也會重複列出，但它們與下載檔案放在一起：請與本頁或 README 比對 |

若要用本頁的內容產生 `romacs-windows-allowed-signers`，而不是下載它，在下載資料夾的 PowerShell 中執行：

```powershell
Set-Content romacs-windows-allowed-signers 'romacs-windows-release namespaces="file" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIPI+kBVtf7X34ZJatUQY2t1CRlVzZwEi26EBnqKI6X7j'
```

**規則。**

- 比對完整的指紋，每一個字元，而不是其中一部分。
- 指紋不同就是另一把金鑰：不要執行它簽章的東西。
- 私密金鑰永遠不會出現在本站或發行版的下載檔案中。
