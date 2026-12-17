# 基础机制

在高层能力形成依赖之前，基础机制先建立路径正确性、可复现原生输入、内存策略与协议边界。

```mermaid
flowchart LR
    Paths[规范路径] --> Build[原生构建环境]
    Integrity[源码完整性] --> Build
    Build --> Compile[编译边界]
    Compile --> Memory[分配器与内存策略]
    Memory --> Protocol[协议能力]
```

**阅读路径。**

1. [规范路径](/zh/porting/foundation/canonical-paths)
2. [原生构建环境](/zh/porting/foundation/build-environment)
3. [源码完整性](/zh/porting/foundation/source-integrity)
4. [原生编译边界](/zh/porting/foundation/native-compilation)
5. [分配器与内存策略](/zh/porting/foundation/allocator-memory)
6. [协议能力边界](/zh/porting/foundation/protocol-capabilities)
7. [移植不变量](/zh/porting/invariants)

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
