# 执行与集成

执行与集成组件实现原生解析、外部调用、记录、服务、代理、邮件与远程协议。

| 领域 | 位置 |
| --- | --- |
| Tree-sitter | `crates/romacs-vm/src/treesit/`、`crates/romacs-grammars` |
| 直接 C FFI | `crates/romacs-vm/src/foreign/`、`lisp/romacs-foreign.el` |
| 进程间记录 | `crates/romacs-record` |
| Keeper | `crates/romacs-keeper` |
| 浏览器辅助程序与协议 | `crates/romacs-browser`、`crates/romacs-browser-proto` |
| 代理与 MCP | `crates/romacs-mcp`、`lisp/agents/` |
| 邮件 | `crates/romacs-mail`、`lisp/mail/` |
| 远程协议与 UI | `crates/romacs-remote-proto`、`crates/romacs-remote`、`lisp/remote/` |
| 通用服务注册表 | `lisp/session/romacs-service*.el` |

**集成规则。** 协议 crate 与进程边界是架构的一部分，不是辅助打包代码。它们的所有权、帧格式与代次规则，应与功能一起接受同一轮审查。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
