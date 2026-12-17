# 服務契約

Romacs 服務是選用、有上限的、受監督且獨立封裝的元件。Lisp 仍是組合其結果的黏合層。

1. **發現：**命令在執行階段發現使用中的端點或已配置程式。
2. **影格格式：**使用具版本的 `romacs-record` 或有上限的 NDJSON 交換資料；不相容的協定範圍按名稱拒絕。
3. **錯誤：**失敗攜帶請求身分、錯誤符號與訊息，而不是無法解釋的斷線。
4. **監督：**使用者管理、編輯器子處理程序、keeper 所有與單次 stdio 生命週期均顯式表達。
5. **循序效果：**Lisp 在對應擁有者上套用緩衝區、顯示與選項變更。
6. **封裝：**核心建置與啟動不要求服務的外部執行階段。

```mermaid
flowchart LR
    Discover[發現端點] --> Hello[協商協定與限制]
    Hello --> Request[帶 ID 的請求]
    Request --> Reply[回覆或結構化錯誤]
    Reply --> Owner[擁有者套用效果]
```

服務不存在時，應在命令邊界產生可處理的錯誤，而不是導致載入失敗或削弱編輯器核心。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
