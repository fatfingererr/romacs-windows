# 協定能力邊界

即使某個傳輸或監督器不在平台實作內，可移植記錄型別仍然可以共用。

**可移植層。** `romacs-record` 影格格式、版本範圍、請求身分、負載限制與資料模型保持平台無關。

**原生層。** 通訊端建立、控制代碼或描述元傳遞、監督與端點探索，需要同一契約的原生實作。

```mermaid
flowchart LR
    Types[可移植記錄與請求] --> Contract[服務契約]
    Contract --> Transport[原生傳輸能力]
    Contract --> Supervisor[原生監督能力]
    Transport --> Discovery[執行階段發現]
    Supervisor --> Discovery
```

**如實表示能力缺失。** Keeper 與遠端資料型別不代表 keeper 或遠端連線目前正在運作。選用能力在執行階段發現，核心編輯器無需它們即可啟動。

**不得偽造。** 缺失的描述元、連線或擁有者，絕不能改用偽造的成功值。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d` · [Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
