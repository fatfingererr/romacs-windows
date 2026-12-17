# 執行與整合

執行與整合元件實作原生解析、外部呼叫、記錄、服務、AI 代理、郵件與遠端協定。

| 領域 | 位置 |
| --- | --- |
| Tree-sitter | `crates/romacs-vm/src/treesit/`、`crates/romacs-grammars` |
| 直接 C FFI | `crates/romacs-vm/src/foreign/`、`lisp/romacs-foreign.el` |
| 處理程序間記錄 | `crates/romacs-record` |
| Keeper | `crates/romacs-keeper` |
| 瀏覽器輔助程式與協定 | `crates/romacs-browser`、`crates/romacs-browser-proto` |
| AI 代理與 MCP | `crates/romacs-mcp`、`lisp/agents/` |
| 郵件 | `crates/romacs-mail`、`lisp/mail/` |
| 遠端協定與 UI | `crates/romacs-remote-proto`、`crates/romacs-remote`、`lisp/remote/` |
| 通用服務登錄 | `lisp/session/romacs-service*.el` |

**整合規則。** 協定 crate 與處理程序邊界是架構的一部分，不是輔助封裝程式碼。它們的所有權、影格格式與世代規則，應與功能一起接受同一輪審查。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
