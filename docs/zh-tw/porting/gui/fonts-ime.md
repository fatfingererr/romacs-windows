# 字型與輸入法

Windows 字型偵測、CJK 字型後備與 Microsoft IME 文字組合透過字型和主機邊界進入系統，而不是被簡化為普通按鍵。

```mermaid
flowchart LR
    Fonts[Windows 字型目錄] --> Discovery[字型偵測]
    Discovery --> Fallback[CJK 字型後備]
    Fallback --> Layout[文字整形與版面配置]
    IME[IME 組合事件] --> Host[主機組合狀態]
    Host --> Commit[已提交文字或命令]
    Commit --> Layout
```

**字型契約。** 偵測、度量、文字整形與後備屬於呈現層，求值器不搜尋字型目錄。

**IME 契約。** 組合、已提交文字與命令是不同狀態。組合更新不能繞過普通文字插入與顯示契約。

**驗證形式。** 拉丁與 CJK 混合文字、後備字型選擇、組合更新、提交、取消與插入點呈現共同測試完整路徑。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
