# 有上限的堆疊成長

讀取器與編譯器遞迴使用顯式堆疊成長機制，並在 Windows 原生堆疊預算下定義限制與失敗行為。

```mermaid
flowchart TD
    Enter[巢狀讀取器或編譯器呼叫] --> Check{剩餘堆疊預算足夠？}
    Check -->|是| Continue[繼續在原生堆疊執行]
    Check -->|否| Grow[在配置上限內成長]
    Grow --> Continue
    Grow --> Limit{超過上限？}
    Limit -->|是| Error[明確錯誤，而非記憶體損壞]
    Continue --> Return[展開並復原執行狀態]
```

**不是固定大小變通方案。** 僅選擇更大的初始堆疊，無法定義任意巢狀下的行為。

**不是無上限成長。** 資源限制與 Lisp 可見失敗路徑都是契約的一部分。

**驗證形式。** 深度巢狀的有效輸入、無效輸入、限制耗盡與清理，同時測試成長和回傳路徑。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
