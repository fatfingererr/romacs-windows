# 顯示與內容

顯示與內容 crate 把編輯器資料轉換為版面配置、場景、影像、文件與 GPU 輸出，而不取得求值所有權。

| 領域 | 位置 |
| --- | --- |
| 虛擬機器與顯示交換 | `crates/romacs-display-protocol` |
| 自有輸入與版面配置處理 | `crates/romacs-layout-input`、`crates/romacs-layout` |
| 字型樣式、主題、字型 | `crates/romacs-face`、`crates/romacs-font` |
| 算繪執行緒、場景、GPU 繪製 | `crates/romacs-display-runtime`、`crates/romacs-scene`、`crates/romacs-renderer-wgpu` |
| 影像與 3D 模型 | `crates/romacs-imaging`、`crates/romacs-model` |
| 圖示與標誌 | `crates/romacs-icon-font`、`crates/romacs-logo` |
| PDF 引擎 | `crates/romacs-documents` |

**邊界提醒。** 這張地圖與相依性規則一致：協定與純版面配置先於顯示執行階段和 GPU 繪製，而且這些元件都不負責 Lisp 求值。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
