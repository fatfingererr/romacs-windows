# 原生进程

Windows 进程通过一个完成项注册表及现有进程、通道、过滤器与哨兵模型集成到 Romacs。

```mermaid
flowchart LR
    Lisp[Lisp 进程 API] --> Runtime[Romacs 进程运行时]
    Runtime --> Registry[IOCP 支持的来源注册表]
    Registry --> Create[CreateProcessW 与句柄列表]
    Create --> Child[原生子进程与作业所有权]
    Child --> Registry
    Registry --> Events[过滤器、哨兵与等待事件]
    Events --> Lisp
```

**阅读路径。**

1. [异步进程运行时](/zh/porting/processes/asynchronous-runtime)
2. [完成项注册表](/zh/porting/processes/completion-registry)
3. [进程创建](/zh/porting/processes/process-creation)
4. [进程事件](/zh/porting/processes/process-events)
5. [同步进程调用](/zh/porting/processes/synchronous-process)
6. [命令执行](/zh/porting/processes/command-execution)
7. [主目录语义](/zh/porting/processes/home-directory)
8. [故障与恢复](/zh/porting/processes/failure-recovery)
9. [进程能力边界](/zh/porting/processes/capability-boundary)

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
