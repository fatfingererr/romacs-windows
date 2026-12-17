# 兼容性不变量

兼容性语料与有意差异必须保持可审计，不能为了迁就实现而重塑。

**固定测试。** 除已声明的排除项外，GNU 测试树在其固定版本保持逐字节一致。验证依据可观察的 Lisp 与命令行为。

**已声明差异。** 有意差异在 `ledger/divergences/` 下形成单独文件，解释行为与理由。

**诚实失败。** 无法满足契约的操作必须报告错误，不能在执行了较弱或不同语义后仍返回成功。

```mermaid
flowchart LR
    Expected[GNU 预期行为] --> Test[兼容性测试]
    Implementation[Romacs 实现] --> Test
    Test --> Match{可观察行为一致？}
    Match -->|是| Pass[已验证行为]
    Match -->|否| Decision{有意差异？}
    Decision -->|是| Record[差异记录与测试]
    Decision -->|否| Fix[修正实现]
```

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
