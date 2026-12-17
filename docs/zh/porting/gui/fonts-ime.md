# 字体与输入法

Windows 字体发现、CJK 回退与 Microsoft IME 文本组合通过字体和宿主边界进入系统，而不是被简化为普通按键。

```mermaid
flowchart LR
    Fonts[Windows 字体目录] --> Discovery[字体发现]
    Discovery --> Fallback[CJK 回退]
    Fallback --> Layout[塑形与布局]
    IME[IME 组合事件] --> Host[宿主组合状态]
    Host --> Commit[已提交文本或命令]
    Commit --> Layout
```

**字体契约。** 发现、度量、塑形与回退属于呈现层，求值器不搜索字体目录。

**IME 契约。** 组合、已提交文本与命令是不同状态。组合更新不能绕过普通文本插入与显示契约。

**验证形态。** 拉丁与 CJK 混合文本、回退选择、组合更新、提交、取消与插入光标呈现共同测试完整路径。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
