# 檔案類型

Romacs for Windows 的每次發行都在同一個標籤下發布六個檔案。檔名帶有版本號；原始碼壓縮檔的檔名帶有發行 commit 的前十二碼。

| 檔案 | 用途 |
| --- | --- |
| `romacs-VERSION-x86_64-windows.zip` | Windows x64 可攜式程式。解壓縮到獨立的資料夾，在那裡啟動 `romacs.cmd`。不安裝任何東西。 |
| `romacs-VERSION-x86_64-windows.BUILD-INFO.txt` | 建置的身分：原始碼 commit 與 tree、編譯器、C 執行階段、每個程式的大小與 SHA-256、原始碼壓縮檔的 SHA-256，以及每個程式匯入的 DLL。zip 內有同一個檔案。 |
| `romacs-COMMIT12-source.tar.gz` | 完整的對應原始碼：commit 的 tree、建置所連結的每個 Rust 套件（已 vendor，可離線建置）以及建置指令碼。 |
| `SHA256SUMS` | zip、其 BUILD-INFO 與原始碼壓縮檔的 SHA-256。 |
| `SHA256SUMS.sig` | 對 `SHA256SUMS` 的 SSH 簽章（命名空間 `file`，principal 為 `romacs-windows-release`）。 |
| `romacs-windows-allowed-signers` | 簽章金鑰，採用 `ssh-keygen` 的 allowed-signers 格式。它隨發行版一起提供，所以單憑它證明不了什麼：請把其中的金鑰與[簽章金鑰](/zh-tw/download/signing-key)頁比對。 |

對 0.3.0-win.alpha.1 而言，VERSION 是 `0.3.0-win.alpha.1`，COMMIT12 是 `9df2f04a4c1c`。

**沒有安裝程式。** 這個 Alpha 只有可攜式 zip。

**GitHub 自動產生的壓縮檔。** GitHub 會自動為每個發行版加上 "Source code (zip)" 與 "Source code (tar.gz)"。它們只包含標籤處的儲存庫，不含 vendor 的 Rust 套件，也不在 `SHA256SUMS` 的涵蓋範圍內；`-source.tar.gz` 檔案才是完整的原始碼。

**版本對應。** 所有驗證檔案都要從與 zip 相同的發行標籤下載。不要把一個標籤的 zip 與另一個標籤的清單或簽章混用。
