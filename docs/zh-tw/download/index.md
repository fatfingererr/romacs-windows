# 下載與驗證

Windows 成品透過 GitHub Releases 發行。驗證鏈從成品位元組開始，依次經過總和檢查碼清單、分離式簽章與簽章金鑰指紋。

```mermaid
flowchart LR
    Release[GitHub Release] --> Artifact[安裝程式或可攜式壓縮檔]
    Release --> Sums[SHA256SUMS]
    Release --> Signature[分離式簽章]
    Release --> Key[公開簽章金鑰]
    Artifact --> Hash[SHA-256 比對]
    Sums --> Hash
    Hash --> Verify[簽章驗證]
    Signature --> Verify
    Key --> Fingerprint[完整指紋比對]
    Fingerprint --> Verify
```

**閱讀路徑。**

1. [成品型別](/zh-tw/download/artifacts)說明安裝程式、可攜式版本、原始碼與清單檔案。
2. [SHA-256 驗證](/zh-tw/download/sha256)檢查下載位元組。
3. [簽章驗證](/zh-tw/download/signatures)驗證成品與清單的來源。
4. [簽章金鑰](/zh-tw/download/signing-key)說明指紋驗證。
5. [下載常見問題](/zh-tw/download/faq)回答發行問題。
6. [發行檢查清單](/zh-tw/download/release-checklist)定義維護者契約。

**發行位置。** Windows 成品使用 [Windows 儲存庫 Releases](https://github.com/fatfingererr/romacs-windows/releases)，上游成品使用[上游 Releases](https://github.com/romacs-org/romacs/releases)。
