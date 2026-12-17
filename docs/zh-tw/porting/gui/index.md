# 圖形主機

圖形主機將原生 Windows 事件與表面連結到共用 VM 和顯示管線。本章各頁分別說明視窗、文字輸入、指標輸入、儲存與驗證。

```mermaid
flowchart LR
    Window[winit 視窗] --> Host[Windows 主機]
    IME[Microsoft IME] --> Host
    Clipboard[剪貼簿與滑鼠] --> Host
    Host --> VM[共用 VM 命令]
    VM --> Snapshot[不可變影格]
    Snapshot --> GPU[wgpu 與 Vulkan]
    GPU --> Window
    VM --> Save[原生儲存能力]
```

**閱讀路徑。**

1. [主機整合契約](/zh-tw/porting/gui/integration-contract)
2. [視窗與 GPU 主機](/zh-tw/porting/gui/window-gpu)
3. [字型與輸入法](/zh-tw/porting/gui/fonts-ime)
4. [剪貼簿與指標輸入](/zh-tw/porting/gui/clipboard-pointer)
5. [儲存整合](/zh-tw/porting/gui/save-integration)
6. [GUI 設計限制](/zh-tw/porting/gui/design-constraints)
7. [GUI 驗證契約](/zh-tw/porting/gui/verification-contract)
8. [發行邊界](/zh-tw/porting/gui/distribution-boundary)

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
