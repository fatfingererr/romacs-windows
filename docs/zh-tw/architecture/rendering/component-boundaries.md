# 顯示元件邊界

每個顯示 crate 都有範圍狹窄的輸入與輸出。純呈現元件中不存在求值器，是一項有意的架構特性。

| 元件 | 職責 | 禁止依賴 |
| --- | --- | --- |
| `romacs-display-protocol` | 虛擬機器與顯示交換資料 | 求值器或 GPU 策略 |
| `romacs-layout-input` | 由元件擁有的快照輸入 | 求值器 |
| `romacs-layout` | 純版面配置處理 | 視窗系統事件 |
| `romacs-face` | 字型樣式與主題解析 | 求值器 |
| `romacs-font` | 偵測、文字整形支援、度量 | 求值器 |
| `romacs-display-runtime` | 算繪執行緒與顯示執行 | Lisp 物件變更 |
| `romacs-renderer-wgpu` | GPU 繪製 | 編輯器策略 |

**相依性方向。** 虛擬機器與主機程式碼依賴顯示資料契約，純顯示元件不反向依賴虛擬機器。因此，版面配置、字型樣式、字型與正規表示式行為都能隔離測試。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
