# AI 代理與本機服務

AI 代理設計結合處理程序所有權、有上限的協定、私有端點、記錄檔、核准、重播與服務世代。每頁分別說明該契約的一部分。

```mermaid
flowchart TD
    Child[編輯器子處理程序 stdio 主機] --> Session[工作階段與記錄檔契約]
    Registry[共用完成項目登錄] --> Transport[私有本機傳輸]
    Transport --> Relay[MCP 中繼與委派]
    Session --> Persistent[持久主機契約]
    Persistent --> Liveness[存活與停止通道]
    Persistent --> Replay[重播與重新連線]
    Transport --> Security[生命週期與安全性]
```

**閱讀路徑。**

1. [編輯器子處理程序 AI 代理主機](/zh-tw/porting/agents/editor-child-host)
2. [工作階段契約](/zh-tw/porting/agents/session-contract)
3. [本機服務整合](/zh-tw/porting/agents/local-services)
4. [私有本機傳輸](/zh-tw/porting/agents/local-transport)
5. [中繼與委派](/zh-tw/porting/agents/relay-delegation)
6. [工具獨立性](/zh-tw/porting/agents/tool-independence)
7. [持久 AI 代理契約](/zh-tw/porting/agents/persistent-contract)
8. [存活與停止通道](/zh-tw/porting/agents/liveness-stop)
9. [端點配置](/zh-tw/porting/agents/endpoint-layout)
10. [重播與重新連線](/zh-tw/porting/agents/replay-reattachment)
11. [AI 代理生命週期與安全性](/zh-tw/porting/agents/lifecycle-security)

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
