# 主機整合契約

主機把原生機制轉換為共用編輯器與顯示契約，而不是實作 Windows 專用編輯器核心。

| 原生輸入或資源 | 共用目標 |
| --- | --- |
| 視窗與鍵盤事件 | 應用程式主機與虛擬機器命令迴圈 |
| IME 文字組合 | 文字組合與命令邊界 |
| 剪貼簿與指標事件 | 一般 Lisp 可見編輯器操作 |
| Windows 字型 | 字型偵測、後備與版面配置 |
| 原生視窗表面 | 顯示執行階段與 `wgpu` |
| 檔案操作 | 原生路徑、ACL、鎖、備份與取代能力 |

**所有權規則。** 主機擁有原生事件與表面資源；虛擬機器擁有 Lisp 可見狀態；算繪執行緒擁有呈現執行。

**不另立編輯模型。** 原生輸入不能透過私有路徑修改緩衝區，繞過命令、宣告或快照。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
