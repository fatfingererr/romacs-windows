# 命令執行

可執行檔尋找、shell 呼叫、批次檔與Null 裝置是不同案例，各有顯式語意。

| 請求 | 執行規則 |
| --- | --- |
| 原生可執行檔 | 解析並啟動，不注入 shell |
| `cmd` 內建命令 | 呼叫該語意所需的 shell |
| 批次檔 | 使用 Windows 批次處理執行契約 |
| Null 裝置 | 透過共用 `null-device` 抽象路由 |
| 開發命令 | 使用原生處理程序 API，不用 POSIX 包裝程式 |

**Shell 規則。** 只有請求行為需要時才使用 `cmd`，不把它當作通用啟動器。`sh` 不是隱藏執行階段依賴。

**引數規則。** 命令列引號處理與可執行檔解析由原生邊界處理，而不是在 Lisp 中拼接含糊的命令字串。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
