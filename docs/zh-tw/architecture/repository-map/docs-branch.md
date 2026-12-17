# 文件網站

`docs/windows` 分支是獨立的多語文件網站。它透過不可變 GitHub 連結引用原始碼，而不攜帶原始碼樹。

```text
docs/
  .vitepress/
  architecture/
  porting/
  download/
  reference/
  zh/
  zh-tw/
  public/
  index.md
.github/workflows/deploy.yml
package.json
package-lock.json
README.md
```

**內容結構。**

- 英文頁面位於文件根目錄。
- 簡體中文頁面在 `zh/` 下對應相同路徑。
- 繁體中文頁面在 `zh-tw/` 下對應相同路徑。
- 架構、移植設計、下載與參考各有獨立學習路徑。
- 原始碼引用使用完整 commit hash 與不可變 GitHub 連結。

**獨立文件。** 讀者無需下載 Romacs 原始碼樹，即可理解設計並查閱原始碼引用。文件分支包含文件網站，而不是應用儲存庫的副本。

---

<small>更多見：[Windows 原始碼概覽](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
