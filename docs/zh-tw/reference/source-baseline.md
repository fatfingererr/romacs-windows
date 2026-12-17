# 不可變原始碼基線

設計參照使用完整的 Git commit hash。產生的 GitHub 永久連結會指向確切的檔案與目錄樹，而非可變的分支內容。

| 來源 | Commit | 在本指南中的用途 |
| --- | --- | --- |
| Windows 下游儲存庫 | [`7335923d8dc3a059f3932af448654afa9accf460`](https://github.com/fatfingererr/romacs-windows/commit/7335923d8dc3a059f3932af448654afa9accf460) | Windows README、共用架構與服務契約 |
| 上游 Romacs | [`d82d94c377c90f641ef8d65ccf5aee1ad1c421ac`](https://github.com/romacs-org/romacs/commit/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac) | 共用架構與儲存庫職責劃分 |

**永久連結格式。**

```text
https://github.com/OWNER/REPOSITORY/blob/FULL_COMMIT/PATH
https://github.com/OWNER/REPOSITORY/tree/FULL_COMMIT/DIRECTORY
```

**參照規則。**

- 永久連結 URL 使用完整 hash；頁尾只顯示前 8 個字元。
- 區分設計契約與固定版本原始碼樹實作該契約的證據。
- 以不可變的原始碼證據為依據，而非流程後設資料或可變分支。
- 直接透過這些 URL 閱讀原始碼，不必將原始碼分支擷取到文件工作區。

---

<small>更多見：[Windows README](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
