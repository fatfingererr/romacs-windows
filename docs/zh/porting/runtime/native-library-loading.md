# 原生库加载

原生库解析受到约束，避免外部调用依赖不受控的 DLL 搜索位置。

**解析规则。**

- 确定目标库及其原生依赖契约。
- 避免通过 `PATH` 或进程工作目录隐式解析。
- 通过受限 Windows 库机制加载。
- 缺失或不兼容的库必须报告为显式错误。

```mermaid
flowchart LR
    Name[请求的库] --> Resolve[受限解析]
    Resolve --> Validate[架构与依赖验证]
    Validate --> Load[原生 DLL 句柄]
    Load --> FFI[libffi 调用边界]
    FFI --> VM[同步虚拟机执行]
```

**FFI 边界。** 外部调用在发起调用的虚拟机上运行。崩溃可能终止进程，慢调用可能拖住虚拟机；有状态或长时间工作应放在外部服务。

**证据区别。** 受限加载与 `libffi` 的存在，本身不能证明完整 Lisp 外部调用测试套件通过。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
