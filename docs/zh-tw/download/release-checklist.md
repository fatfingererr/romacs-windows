# 發行檢查清單

當一次發行的檔案、簽章、本站與程式本身都描述同一個版本時，這次發行才算完成。每次發行，維護者會：

1. 從已簽章的發行 commit 只建置一次，並在 `BUILD-INFO.txt` 中記錄 commit、tree 與各程式的雜湊值。
2. 從同一個 commit 製作完整的對應原始碼壓縮檔，每個 Rust 套件都已 vendor。
3. 為 zip、其 BUILD-INFO 與原始碼寫出 `SHA256SUMS`，並以發行金鑰簽章（`ssh-keygen -Y sign`，命名空間 `file`）。
4. 以同一把金鑰簽署發行標籤 `vVERSION`（例如 `v0.3.0-win.alpha.1`）；標籤訊息重複 commit、tree 與三個雜湊值。
5. 發行前在 Windows 上測試 zip，並寫明在哪些系統上測試過。
6. 把六個檔案上傳到這個標籤的 GitHub 發行版，再下載回來，檢查雜湊值、簽章與大小。
7. 提供每個檔案不可變的位址：`https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`。
8. 檢查本站的檔名、大小、命令與指紋與發行版一致。

<ArchifyDiagram name="download-release-checklist" />
