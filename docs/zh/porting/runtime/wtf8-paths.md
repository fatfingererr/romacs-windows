# WTF-8 路径表示

WTF-8 让 Windows 路径文本跨越 Rust 与 Lisp 边界，而不假定每条原生路径都是有效 UTF-8。

```mermaid
flowchart LR
    Wide[Windows 宽字符路径] --> WTF8[WTF-8 表示]
    WTF8 --> Lisp[Lisp 可见路径]
    Lisp --> WTF8
    WTF8 --> Wide
    Wide --> Identity[相同原生文件身份]
```

**边界规则。** 转换发生在显式宿主接口。任意文本不会仅因使用相同字符串类型就被当作路径。

**无损转换规则。** 不能为了方便而用有损字符替换原生路径数据。无效路径输入在边界失败，而不是寻址另一个文件。

**与规范路径的关系。** WTF-8 保留表示；规范解码与路径规范化保留身份。两者都是必需的，不能互相替代。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
