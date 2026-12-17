# GUI 設計限制

圖形主機與所有其他 Romacs 主機一樣，受同一架構約束。

- 終端機前端不能替代圖形 Lisp 機器。
- Windows 專用編輯器核心不能繞過共用命令與緩衝區寫入宣告。
- 算繪器不能讀取或修改使用中的 Lisp 物件。
- 合成輸入捷徑不能避開正常命令分派。
- IME 組合與 CJK 字型後備是文字正確性的一部分。
- ACL、鎖定、備份與資料流是儲存正確性的一部分。
- GPU 與原生視窗錯誤留在求值器狀態之外。

```mermaid
flowchart LR
    NativeEvent[原生事件] --> SharedCommand[共用命令]
    SharedCommand --> Claim[需要時取得寫入宣告]
    Claim --> State[編輯器狀態]
    State --> Snapshot[不可變快照]
    Snapshot --> NativeSurface[原生表面]
```

這個迴圈是唯一的編輯器路徑；原生便利性 API 不會建立繞過它的捷徑。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
