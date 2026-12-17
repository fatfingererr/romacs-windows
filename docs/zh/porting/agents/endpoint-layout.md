# 代理端点布局

持久运行时端点使用简短、私有、按用户划分的路径，让套接字名称保持在 Windows `AF_UNIX` 端点长度限制内。

```text
%LOCALAPPDATA%\romacs\agents\<agent-identity>\
    control.sock
    route.json
    journal...
```

**设计理由。** 受控基础目录让完整端点保持在 107 字节边界内，并集中管理 ACL 与清理策略。

**布局规则。**

- 推导身份时不嵌入用户控制的长路径。
- 保护按用户划分的目录与路由文件。
- 让控制、发现与持久记录保持可区分。
- 在重新挂接检查中包含端点与代次身份。
- 只有验证所有权后才删除过期运行时文件。

**安全关系。** 短路径改善可达性，而不是授权；同用户访问检查仍是强制要求。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
