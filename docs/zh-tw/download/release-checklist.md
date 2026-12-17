# 發行檢查清單

當成品、驗證資料、文件與安裝後行為都描述同一版本時，發行才算完成。

1. 把安裝程式、可攜式壓縮檔、分離式簽章、`SHA256SUMS` 與 `SHA256SUMS.asc` 上傳到同一個 GitHub 發行標籤。
2. 將公開金鑰發佈至 `docs/public/romacs-windows.asc`，不得包含私鑰材料。
3. 記錄版本、日期、系統需求、成品 URL、大小、問題報告位置、金鑰使用者 ID 與完整指紋。
4. 使用形式為 `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE` 的不可變發行 URL。
5. 在全新 Windows 環境中驗證安裝程式與可攜式壓縮檔。
6. 只使用已發行檔案驗證 SHA-256、分離式簽章與完整指紋。
7. 檢查文件檔名和命令與發行檔案完全一致。

```mermaid
flowchart LR
    Build[建置成品] --> Test[測試安裝後行為]
    Test --> Sign[簽署成品與清單]
    Sign --> Publish[發佈單一發行標籤]
    Publish --> Verify[從發行頁下載並驗證]
    Verify --> Docs[讓文件與發行檔案一致]
```
