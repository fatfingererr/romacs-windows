# 處理程序能力邊界

處理程序執行階段是 AI 代理與本機服務的基礎，但它的存在不表示所有高層傳輸或生命週期模型都已具備。

<ArchifyDiagram name="porting-processes-capability-boundary" />

**獨立契約。** 本機通訊端存取、路由檔、服務世代、keeper 所有權與持久 AI 代理的重新連線，都需要各自的原生行為。

**靜態基線。** 固定版本的能力矩陣指出原始碼樹公開的處理程序與 AI 代理形式，而不是從底層組成元件推斷它們。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
