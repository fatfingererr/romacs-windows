# 基礎機制

在高層能力形成依賴之前，基礎機制先建立路徑正確性、可復現原生輸入、記憶體策略與協定邊界。

```mermaid
flowchart LR
    Paths[標準化路徑] --> Build[原生建置環境]
    Integrity[原始碼完整性] --> Build
    Build --> Compile[編譯邊界]
    Compile --> Memory[配置器與記憶體策略]
    Memory --> Protocol[協定能力]
```

**閱讀路徑。**

1. [標準化路徑](/zh-tw/porting/foundation/canonical-paths)
2. [原生建置環境](/zh-tw/porting/foundation/build-environment)
3. [原始碼完整性](/zh-tw/porting/foundation/source-integrity)
4. [原生編譯邊界](/zh-tw/porting/foundation/native-compilation)
5. [配置器與記憶體策略](/zh-tw/porting/foundation/allocator-memory)
6. [協定能力邊界](/zh-tw/porting/foundation/protocol-capabilities)
7. [移植不變條件](/zh-tw/porting/invariants)

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
