# 下載與驗證

**目前的 Alpha：0.3.0-win.alpha.1**，2026 年 12 月 27 日發布，以上游 Romacs `v0.3.0` 為基礎。[發行說明](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1)（英文）。

Romacs 是一台以 Rust 撰寫、以 Emacs Lisp 為執行環境的 Lisp 機器。這裡提供的是 **Romacs for Windows** 的套件：一個友善的下游移植，逐版跟隨[上游 Romacs](https://github.com/romacs-org/romacs)，在 Windows 上原生執行。它不是 Romacs 的官方發行版。

::: warning Alpha
0.3.0-win.alpha.1 只在 Windows 11 26H2 上測試過（見[系統需求](#requirements)）。請預期會有缺陷，重要檔案請保留備份，依賴它之前請先閱讀發行說明的 *Known limitations*（已知限制）。
:::

## 檔案

| 檔案 | 說明 | 大小 |
| --- | --- | --- |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.zip](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.zip) | Windows x64 可攜式程式：解壓縮即可執行，不安裝任何東西 | 52.9 MiB |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt) | 建置的 commit、tree 與各程式的雜湊值，與 zip 內的相同 | 3.8 KiB |
| [SHA256SUMS](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS) | zip、其 BUILD-INFO 與原始碼的 SHA-256 | 331 位元組 |
| [SHA256SUMS.sig](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS.sig) | 它的 SSH 簽章 | 294 位元組 |
| [romacs-windows-allowed-signers](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-windows-allowed-signers) | 簽章金鑰，供 `ssh-keygen` 使用 | 122 位元組 |
| [romacs-9df2f04a4c1c-source.tar.gz](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-9df2f04a4c1c-source.tar.gz) | 完整的對應原始碼，包含所有 Rust 套件 | 170.4 MiB |

這個 Alpha 沒有安裝程式。請只從本站或本 fork 的 [GitHub Releases](https://github.com/fatfingererr/romacs-windows/releases) 下載，執行前先[驗證檔案](/zh-tw/download/sha256)。

## 系統需求 {#requirements}

- 64 位元（x64）Windows 11。
- 支援 Vulkan 的顯示卡驅動程式。沒有 Vulkan 時會嘗試 Direct3D 12，這一點未經測試。
- 解壓縮後的資料夾約需 180 MB 磁碟空間。
- 執行編輯器不需要其他東西：不需要 Rust、MSYS2 或 WSL。程式在 C 執行階段方面只匯入 Windows 內建的 Universal CRT（`BUILD-INFO.txt` 列出了它們的匯入），因此應該不需要 Visual C++ 可轉散發套件；但兩台測試電腦都裝有該執行階段，沒有它的電腦未經測試。
- 使用 agent：需要安裝並登入 Claude Code 或 Codex。使用版本控制與獨立的 agent 工作樹：需要 Git for Windows。

**測試環境：** Windows 11 26H2，build 26300.10251，兩台電腦：一台 NVIDIA 顯示卡的筆電，一台 Intel 內建顯示晶片的迷你電腦。除此之外不作任何聲明。

**未測試：** Windows 10、26H2 之前的 Windows 11、虛擬機器、遠端桌面、軟體繪製、Direct3D 12、其他顯示卡廠商、高 DPI、多螢幕。它們也許可以執行，歡迎回報。早於 Windows 10 1903 版的系統無法執行。沒有 Arm 版本。

## Alpha 中可用的功能

| 領域 | 0.3.0-win.alpha.1 |
| --- | --- |
| 編輯器：GPU 視窗、具 CJK 後援的字型、輸入法、剪貼簿、保留 ACL 與備份的存檔 | 可用 |
| Emacs Lisp 執行環境；GNU 的 Lisp | 可用 |
| 行程；`M-x shell`；`M-x eshell` | 可用 |
| 終端機（ConPTY），本機與經由 `/ssh:` | 可用（經由 `/ssh:`：以較早的建置試過）；終端機不會跟隨 shell 進入 `\\host\share` 路徑（對應的磁碟機或指向共用資料夾的連結仍會跟隨） |
| 經由 `/ssh:` 的遠端檔案 | 可用（以較早的建置試過） |
| Claude Code 與 Codex 工作階段、核准（預設由 Romacs 詢問你，針對 agent 程式詢問的內容）、看板 | 可用 |
| MCP 工具、跨工作樹的任務委派 | 可用 |
| 比編輯器存活更久的 agent 工作階段 | 需手動開啟；預設情況下工作階段隨編輯器結束，並在你的下一則訊息時繼續 |
| 未存檔文字的當機復原 | 可用，從最後一個檢查點復原 |
| World 映像、worker VM、比編輯器存活更久的終端機 | 尚未提供 |
| Lisp 的網路功能（套件庫、郵件）、瀏覽器、PDF、在網頁瀏覽器中開啟連結 | 尚未提供 |
| 安裝程式、Authenticode 簽章 | 尚未提供 |

[發行說明](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1)列出了已知限制。最常遇到的幾項：

- Windows 可能警告發行者不明（沒有 Authenticode）。
- 關閉隨 Romacs 開啟的主控台視窗會結束 Romacs，且不會詢問未存檔的緩衝區：請用 `C-x C-c` 結束。
- 登出 Windows 預期會像當機一樣結束 Romacs（未經測試）：最後一個檢查點之後未存檔的文字將會遺失。
- 連結還不能在網頁瀏覽器中開啟。
- 舊式主控台程式輸出的 CJK 文字可能顯示錯誤。

## 接下來閱讀

<ArchifyDiagram name="download-index" />

1. [檔案類型](/zh-tw/download/artifacts)：六個檔案各是什麼。
2. [SHA-256 驗證](/zh-tw/download/sha256)：檔案完整。
3. [簽章驗證](/zh-tw/download/signatures)：由本專案簽章。
4. [簽章金鑰](/zh-tw/download/signing-key)：要比對的指紋。
5. [下載常見問題](/zh-tw/download/faq)：官方身分、警告、回報、升級。
6. [發行檢查清單](/zh-tw/download/release-checklist)：維護者每次發行要做的事。

## 版本

| 版本 | 日期 | 上游 | 說明 |
| --- | --- | --- | --- |
| [0.3.0-win.alpha.1](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1) | 2026-12-27 | v0.3.0 | 第一個 Alpha |

版本號由上游版本號、`-win`、本移植自己的成熟度與序號組成。先前的 "preview" zip 從來不是公開發行版。上游自己的套件在其 [Releases](https://github.com/romacs-org/romacs/releases)。
