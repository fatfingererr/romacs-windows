# 主目录语义

主目录解析是由 Lisp 与原生组件共享的原生身份能力。

**解析契约。** 通过 Windows 身份边界确定用户配置文件目录，并公开一条一致的展开规则。

**避免的假设。** Unix passwd 数据库、硬编码配置文件路径或任意启动器环境，都不能定义用户主目录。

```mermaid
flowchart LR
    Identity[Windows 用户身份] --> Profile[原生配置文件目录解析]
    Profile --> Expand[共享主目录展开]
    Expand --> Lisp[Lisp 文件操作]
    Expand --> Native[原生状态位置]
```

**一致性规则。** Lisp 展开与原生状态存储来自同一个已解析身份，避免不同子系统选择不同配置文件目录。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
