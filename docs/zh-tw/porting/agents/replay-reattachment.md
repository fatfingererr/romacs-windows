# 重播與重新連線

重新連線會根據持久化記錄檔狀態與新的連線世代重新建立連線，而不假定先前的用戶端狀態仍然有效。

<ArchifyDiagram name="porting-agents-replay-reattachment" />

**重播規則。** 事件有序且可識別，使重建不會重複使用者可見效果。

**狀態協調規則。** 舊連線控制代碼與進行中請求不會悄悄進入新世代。用戶端區分持久化工作階段狀態與臨時連線狀態。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
