# 同步處理程序呼叫

`call-process` 等同步 API，基於與非同步執行相同的原生處理程序語意和清理規則實作。

```mermaid
sequenceDiagram
    participant L as Lisp call-process
    participant P as 處理程序執行階段
    participant C as 原生子處理程序
    L->>P: 程式、引數、輸入與目標
    P->>C: 建立並執行原生處理程序
    C-->>P: 擷取的輸出與結束狀態
    P->>P: 讀完輸出並關閉控制代碼
    P-->>L: 文件所定義的狀態與目標效果
```

**沒有第二後端。** 同步等待不能成為使用不同的可執行檔尋找方式、繼承、輸出或錯誤語意的理由。

**完成規則。** API 只在所需處理程序與輸出語意完成後回傳。啟動失敗與非零結束狀態必須能與成功區分。

**資源規則。** 所有原生控制代碼與子處理程序登錄，都有正常回傳和錯誤情況下的清理路徑。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
