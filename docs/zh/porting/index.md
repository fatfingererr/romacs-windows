# 原生 Windows 设计

Windows 设计在共享 Romacs 契约之下适配原生机制。本指南以能力为导向：路径表示、身份、文件、内存、进程、显示与代理各有专门的设计边界。

```mermaid
flowchart TD
    Principles[移植原则] --> Foundation[路径、构建与内存]
    Foundation --> Runtime[身份、文件与虚拟机运行时]
    Runtime --> GUI[窗口、输入与显示宿主]
    Runtime --> Processes[原生进程运行时]
    Processes --> Agents[代理与本地服务契约]
    GUI --> Matrix[不可变能力矩阵]
    Agents --> Matrix
```

**学习路径。**

1. [移植原则](/zh/porting/principles)定义必须保持不变的内容。
2. [决策规则](/zh/porting/decision-rules)解释如何选择原生机制。
3. [基础机制](/zh/porting/foundation/)涵盖路径、构建输入、编译、分配与协议。
4. [原生运行时](/zh/porting/runtime/)涵盖身份、文件、源码注册、栈行为与 Lisp 兼容性。
5. [图形宿主](/zh/porting/gui/)涵盖窗口、字体、输入、保存与显示集成。
6. [进程](/zh/porting/processes/)涵盖完成、创建、事件、同步调用与恢复。
7. [代理](/zh/porting/agents/)涵盖 stdio 宿主、本地服务、持久化、重放与生命周期。
8. [能力矩阵](/zh/porting/capability-matrix)把实现陈述绑定到不可变 commit。

**静态阅读规则。** 每项实现陈述都指向完整 commit hash。设计契约与其实现证据属于不同类型的陈述。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
