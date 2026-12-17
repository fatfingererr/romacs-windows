# 进程创建与所有权

`CreateProcessW` 通过显式可继承句柄列表及明确的作业或父级所有权启动原生子进程。

**创建契约。**

- 有意构造原生命令行与环境。
- 只把预期句柄标为可继承。
- 向子进程传递显式句柄列表。
- 建立 stdio 端点，并关闭未使用的父端或子端。
- 把子进程生命周期关联到声明的编辑器、作业或服务负责方。

```mermaid
flowchart TD
    Handles[候选父进程句柄] --> Filter[显式继承过滤器]
    Filter --> Create[CreateProcessW]
    Create --> Child[原生子进程]
    Create --> Job[作业或所有者注册]
    Job --> Cleanup[确定性清理]
    Child --> Cleanup
```

**安全与资源规则。** 宽泛继承可能泄漏无关资源。句柄列表约束与清理是进程正确性的一部分，不是可选加固。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
