# 原生运行时

原生运行时设计把 Windows 身份、安全、文件与完成来源连接到共享虚拟机。阅读路径从能力开始，以 Lisp 层证据结束。

```mermaid
flowchart TD
    Security[来源、端点、SID 与 ACL] --> Paths[WTF-8 与规范路径]
    Paths --> Identity[文件与用户身份]
    Identity --> Save[替换、锁与备份]
    Security --> Sources[带代次标签的来源]
    Sources --> VM[原生虚拟机求值]
    VM --> Stack[有界栈增长]
    Stack --> Lisp[Core Lisp 兼容性]
```

**阅读路径。**

1. [源码与端点安全](/zh/porting/runtime/source-endpoint-security)
2. [原生语义](/zh/porting/runtime/native-semantics)
3. [WTF-8 路径](/zh/porting/runtime/wtf8-paths)
4. [文件与用户身份](/zh/porting/runtime/file-user-identity)
5. [原子保存与替换](/zh/porting/runtime/atomic-save)
6. [编辑器锁](/zh/porting/runtime/editor-locks)
7. [时区语义](/zh/porting/runtime/timezones)
8. [原生库加载](/zh/porting/runtime/native-library-loading)
9. [源码代次](/zh/porting/runtime/source-generations)
10. [原生虚拟机求值](/zh/porting/runtime/native-vm)
11. [运行时一致性](/zh/porting/runtime/runtime-parity)
12. [有界栈增长](/zh/porting/runtime/stack-growth)
13. [Core Lisp 兼容性](/zh/porting/runtime/lisp-compatibility)
14. [运行时能力边界](/zh/porting/runtime/capability-boundaries)

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
