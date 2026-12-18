# 不可變能力矩陣

此矩陣只描述 commit `7335923d8dc3a059f3932af448654afa9accf460` 所識別的 Windows 原始碼樹。它是該樹的快照，不是持續變化的狀態頁。

| 固定 commit 中的能力形式 | 文件化契約 |
| --- | --- |
| 原生編輯器 | `winit`、Vulkan 上的 `wgpu`、Windows 字型、CJK 字型後備、Microsoft IME、剪貼簿與滑鼠 |
| Lisp 執行階段 | 共用求值器、回收器、讀取器與編譯器，讀取器和編譯器支援堆疊成長 |
| Core Lisp 證據 | 記錄的 2,536 個案例中有 2,532 個與 Linux 參考一致；4 個資料轉換案例仍是明確差異 |
| Tree-sitter | 語法連結進可執行檔，無需載入語法 DLL |
| 非同步處理程序 | 原生處理程序使用 Romacs select、通道、篩選器與哨兵 |
| AI 代理主機 | 透過標準輸入與輸出執行的編輯器子處理程序 `romacs-agent-host` |
| 使用中映像 | 固定位址對應不在固定實作內；啟動時從原始碼載入 Lisp |
| 背景工作虛擬機器 | 隔離執行個體啟動使用的共用檔案堆積不在固定實作內 |
| 直接 C FFI | 存在 `libffi` 與受限 DLL 解析；外部呼叫測試套件不屬於已記錄的 Windows 證據 |
| Keeper、MCP 中繼、委派、遠端、瀏覽器 | 固定 README 未將其公開為 Windows 能力 |

**用法。** 透過各設計頁閱讀預期契約；此矩陣僅用於陳述固定實作。後續原始碼樹需要新的 hash 與新的證據陳述。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
