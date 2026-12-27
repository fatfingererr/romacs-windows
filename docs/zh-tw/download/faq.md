# 下載常見問題

這些回答區分 Windows 下游發行版與上游 Romacs。

<details>
<summary>這是 Romacs 的官方發行版嗎？</summary>

不是。這是一個友善的下游 fork，把 Romacs 原生帶到 Windows，並跟隨上游的發行。Romacs 本身在 [romacs-org/romacs](https://github.com/romacs-org/romacs) 開發。

</details>

<details>
<summary>我應該下載哪個檔案？</summary>

zip：這個 Alpha 沒有安裝程式。先[驗證它](/zh-tw/download/sha256)，解壓縮到獨立的資料夾，在那裡啟動 `romacs.cmd`。套件裡的 `README.txt` 有更多說明。

</details>

<details>
<summary>Romacs 啟動前 Windows 發出警告，為什麼？</summary>

程式沒有 Authenticode 簽章，因此 Windows 可能顯示 SmartScreen（「Windows 已保護您的電腦」）或「開啟檔案 - 安全性警告」。請先驗證下載。解壓縮前先解除 zip 的封鎖（內容中的**解除封鎖**）可以避免檔案警告。

</details>

<details>
<summary>Linux 版本在哪裡？</summary>

在上游的 [Releases](https://github.com/romacs-org/romacs/releases)，安裝方法見上游的[安裝說明](https://github.com/romacs-org/romacs#install)。

</details>

<details>
<summary>問題應該回報到哪裡？</summary>

這個 Windows 建置的問題：[本 fork 的 issues](https://github.com/fatfingererr/romacs-windows/issues)。請寫明你的 Windows 版本（`winver`）、顯示卡、你做了什麼，以及 `BUILD-INFO.txt` 的前幾行。不要附上設定、工作階段日誌或歷史紀錄：其中可能含有私人文字。在 Linux 上也會發生的問題：[上游的 issues](https://github.com/romacs-org/romacs/issues)。

</details>

<details>
<summary>如何從開發者預覽版升級？</summary>

停止 agent 工作階段，關閉 Romacs，把新的 zip 解壓縮到一個**新**資料夾，從那裡啟動，然後刪除舊資料夾。設定、歷史紀錄與工作階段都在你的使用者資料夾中，會保留下來。

</details>
