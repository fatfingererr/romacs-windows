# 移植原則

移植在取代平台機制的同時，保留 Romacs Lisp 機器模擬器及其可觀察契約。目標不是創造一個帶 Windows 特有行為的第二編輯器。

| 原則 | 設計涵義 |
| --- | --- |
| Romacs 優先 | 讓求值器、編輯器、顯示、處理程序與服務語意與共用 Lisp 機器模擬器保持一致 |
| Rust 優先 | 把原生機制放在現有 Rust 所有權邊界內 |
| 原生 Windows 優先 | 直接使用 Windows 路徑、SID、ACL、檔案、記憶體、處理程序與 I/O 設施 |
| 極簡優先 | 新增滿足現有契約所需的最小能力 |

**執行階段獨立。** 執行中的編輯器不需要 WSL、MSYS2 或 Cygwin。建置工具與執行階段相容層屬於不同的依賴類別。

**語意獨立。** 原生取代不允許隱藏更換配置器、降低安全性、引入第二套處理程序模型或回報不實成功。

**Lisp 穩定。** 平台檢查應位於原生能力之下，避免模式與命令積累獨立的 Windows 策略。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
