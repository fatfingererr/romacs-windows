# AI 代理端點配置

持久執行階段端點使用簡短、私有、按使用者劃分的路徑，讓通訊端名稱保持在 Windows `AF_UNIX` 端點長度限制內。

```text
%LOCALAPPDATA%\romacs\agents\<agent-identity>\
    control.sock
    route.json
    journal...
```

**設計理由。** 受控基礎目錄讓完整端點保持在 107 位元組限制內，並集中管理 ACL 與清理策略。

**配置規則。**

- 推導身分時不嵌入使用者控制的長路徑。
- 保護按使用者劃分的目錄與路由檔。
- 讓控制、發現與持久化記錄保持可區分。
- 在重新連線檢查中包含端點與世代身分。
- 只有驗證所有權後才刪除過期執行階段檔案。

**安全性關係。** 短路徑改善可達性，而不是授權；同一使用者存取檢查仍是強制要求。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
