# GUI 驗證契約

GUI 證據測試整合行為，不能把單個原始函式當作整個編輯器的證明。

| 證據層 | 必需案例 |
| --- | --- |
| 視窗與表面 | 建立、呈現、調整大小與復原 |
| 文字與字型 | 拉丁、CJK、後備、度量與插入點 |
| IME | 組合、提交、取消與命令邊界 |
| 剪貼簿與指標 | 資料解碼、選擇、座標與命令 |
| 編輯 | 宣告、復原、快照與顯示一致性 |
| 儲存 | ACL、鎖、備份、取代與失敗復原 |
| 效能 | 回應迅速的輸入與有上限的影格佇列 |

**證據範圍。** 每層都有自己的可觀察結果。視窗開啟不能證明輸入正確，編輯場景也不能證明每項原生服務或發行成品。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
