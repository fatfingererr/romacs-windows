# 规范路径

路径转换具有幂等性：反复跨越原生或协议边界，不会改变路径所标识的文件。

```mermaid
flowchart LR
    Input[编码或原生输入] --> Boundary[单一规范路径边界]
    Boundary --> Decode[按上下文进行百分号解码]
    Decode --> Native[原生路径表示]
    Native --> Lossless[无损编解码且不漂移]
    Lossless --> Boundary
```

**设计规则。**

- 区分路径语法与任意文本。
- 只在拥有该编码的路径上下文中解码。
- 保留原生分隔符、大小写行为与命名空间规则。
- 让重复转换具有幂等性。
- 避免在临时 Lisp 字符串操作中转换路径。

**故障规则。** 无效或无法表示的输入必须产生错误，而不是通过有损替换指向另一个文件。

**验证形态。** 无损转换、重复转换、编码分隔符与规范身份案例都测试同一个边界。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
