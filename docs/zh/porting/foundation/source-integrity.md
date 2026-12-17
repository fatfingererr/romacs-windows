# 源码完整性

检出与编译器默认值不能悄悄改变源码文件、兼容性测试夹具或被测量的行为。

**源码约定。**

- 源码工作区明确使用 LF 换行。
- 固定测试输入保留其原始字节。
- 编译器诊断与目标条件在所属组件接受审计。
- 生成文件与源码文件明确区分。

```mermaid
flowchart LR
    Checkout[受控检出] --> Attributes[换行属性]
    Attributes --> Compiler[经审计的编译器配置]
    Compiler --> Tests[未修改的兼容性输入]
    Tests --> Evidence[可复现证据]
```

**兼容性规则。** 为了让测试通过而规范化夹具，改变的是测试而不是实现。因此，完整性检查必须先于行为比较。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
