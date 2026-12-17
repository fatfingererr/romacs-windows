# 相依性不變條件

允許的相依性應指向契約與純元件。純元件絕不能取得對應用程式主機的反向相依性。

**VM 相依性。** `romacs-vm` 透過 `romacs-display-protocol`、來自 `romacs-layout-input` 的自有輸入及主機 trait 使用顯示功能。它不相依於任何算繪器、版面配置引擎、字型、影片或 webview crate。

**純元件。** 顯示協定、版面配置輸入、版面配置、字型樣式、字型、模型與正規表示式都不含求值器。儲存與核心讓編輯器狀態和執行回合原始函式獨立於求值與呈現。

```mermaid
flowchart LR
    VM[VM] --> Protocol[顯示協定]
    VM --> HostTraits[主機 trait]
    Host[應用程式主機] --> Protocol
    Host --> Layout[純版面配置]
    Layout --> Scene[場景與算繪器契約]
    Protocol -. 無求值器 .-> Layout
```

**審查判據。** 只有當相依方本來就負責該相依性所代表的關注點時，新相依性才可接受。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
