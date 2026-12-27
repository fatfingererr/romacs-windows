# 簽章驗證

`SHA256SUMS.sig` 是對 `SHA256SUMS` 的 SSH 簽章。一個有效的簽章，若由指紋列在[簽章金鑰](/zh-tw/download/signing-key)頁上的那把金鑰所簽，就表示這些雜湊值由本專案發布；再加上 [SHA-256 驗證](/zh-tw/download/sha256)，就涵蓋了 zip。

## 有沒有 ssh-keygen？ {#is-ssh-keygen-there}

驗證需要 `ssh-keygen` 8.1 或更新版本，它屬於 Windows 的選用功能 OpenSSH 用戶端。許多 Windows 已經裝有它，有些沒有。在 PowerShell 中先檢查：

```powershell
where.exe ssh-keygen
ssh -V
```

顯示一個路徑，而且是 `OpenSSH_for_Windows_8.1` 或更新版本：繼續。顯示 "Could not find files"、"not recognized" 或較舊的版本：見[沒有 Windows 內建的 ssh-keygen 時](#without-ssh-keygen)。

## 驗證

把 `SHA256SUMS`、`SHA256SUMS.sig` 和 `romacs-windows-allowed-signers` 放到 zip 所在的資料夾，在那裡的 PowerShell 中原樣執行這一行：

```powershell
cmd /d /c "ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS"
```

它必須輸出：

```text
Good "file" signature for romacs-windows-release with ED25519 key SHA256:1p7sp4NUDhF7aKdFRmo/kRXN20sylu1dOS1V3dFMIOY
```

請原樣使用這一行：在 PowerShell 中用管線把檔案傳給 `ssh-keygen` 會改變它的位元組，有效的簽章也會因此驗證失敗。

**然後把它輸出的指紋與[簽章金鑰](/zh-tw/download/signing-key)頁上的指紋逐字比對。** 不要與隨下載一起得到的檔案比對：`romacs-windows-allowed-signers` 與 zip 來自同一個發行版，單憑它無法為 zip 作保。你也可以用簽章金鑰頁上的金鑰行自己產生這個檔案。

::: danger 驗證失敗時
如果檔案不完整、簽章無效或指紋不同，不要執行 zip 中的任何東西。
:::

## 沒有 Windows 內建的 ssh-keygen 時 {#without-ssh-keygen}

- 如果裝有 Git for Windows，就用它內附的。貼上這一行，單引號也要包含在內：

  ```powershell
  cmd /d /c '"C:\Program Files\Git\usr\bin\ssh-keygen.exe" -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS'
  ```

  如果 Git 只為你一個使用者安裝，它的資料夾通常是 `%LOCALAPPDATA%\Programs\Git`：用它取代 `C:\Program Files\Git`。
- 或者在 WSL 中，或在另一台裝有 OpenSSH 8.1 或更新版本的電腦上，執行 `ssh-keygen -Y verify -f romacs-windows-allowed-signers -I romacs-windows-release -n file -s SHA256SUMS.sig < SHA256SUMS`。
- 或者不用任何工具：把 `SHA256SUMS` 的三行與本 fork [標籤頁](https://github.com/fatfingererr/romacs-windows/tags)上簽章標籤 `windows/v0.3.0-win.alpha.1` 訊息中的三行比對，GitHub 在那裡把它標為 Verified。這依靠的是 GitHub 的檢查，而不是你自己的。

在 Windows 中新增 OpenSSH 用戶端（設定、系統、選用功能）需要系統管理員權限。

## 它來自哪份原始碼

`BUILD-INFO.txt` 寫明了原始碼的 commit 與 tree。它們必須與簽章標籤 `windows/v0.3.0-win.alpha.1` 的相同：commit `9df2f04a4c1c08be0ce1bb8b56826f7b3e26d865`，tree `253271256b53e620df7af9c7fdffb71692d1cfad`。

這些檢查不能證明程式確實由那份原始碼建置。建置並非逐位元可重現；原始碼與建置方法都已公開，任何人都可以重新建置並比較。

## 三種簽章

| | 涵蓋範圍 | 本 Alpha |
| --- | --- | --- |
| Git 簽章 | 發行 commit 與標籤，以[簽章金鑰](/zh-tw/download/signing-key)頁上的金鑰簽章；GitHub 將它們標為 Verified | 有 |
| 壓縮檔簽章 | `SHA256SUMS.sig` 對 `SHA256SUMS` 的簽章，後者列出各下載檔案：即上面的驗證 | 有 |
| Authenticode | Windows 自己對程式的簽章 | **沒有**：Windows 可能警告發行者不明。有效的壓縮檔簽章不會改變這個警告 |
