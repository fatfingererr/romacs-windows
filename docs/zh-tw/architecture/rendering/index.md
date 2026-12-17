# 顯示與算繪

顯示層會取用不可變的編輯器資料。本章追蹤單一影格從 VM 到 GPU 的流程，再劃分主機特有機制與外部產生者的邊界。

```mermaid
flowchart LR
    VM[主 VM] --> Protocol[顯示協定]
    Protocol --> Input[由版面配置擁有的輸入]
    Input --> Layout[純版面配置]
    Layout --> Scene[場景資料]
    Scene --> Runtime[顯示執行階段]
    Runtime --> GPU[wgpu 與 GPU 表面]
```

**閱讀路徑。**

1. [影格處理管線](/zh-tw/architecture/rendering/frame-pipeline)
2. [元件邊界](/zh-tw/architecture/rendering/component-boundaries)
3. [主機邊界](/zh-tw/architecture/rendering/host-boundary)
4. [外部表面](/zh-tw/architecture/rendering/external-surfaces)
5. [失敗與背壓](/zh-tw/architecture/rendering/failure-backpressure)

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
