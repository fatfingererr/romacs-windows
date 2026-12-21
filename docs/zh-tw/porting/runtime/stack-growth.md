# 有上限的堆疊成長

讀取器與編譯器遞迴使用顯式堆疊成長機制，並在 Windows 原生堆疊預算下定義限制與失敗行為。

<ArchifyDiagram name="porting-runtime-stack-growth" />

**不是固定大小變通方案。** 僅選擇更大的初始堆疊，無法定義任意巢狀下的行為。

**不是無上限成長。** 資源限制與 Lisp 可見失敗路徑都是契約的一部分。

**驗證形式。** 深度巢狀的有效輸入、無效輸入、限制耗盡與清理，同時測試成長和回傳路徑。

**深入閱讀。** [Lisp 巢狀深度](/zh-tw/porting/lisp-depth/)記錄完整研究：所有消耗原生堆疊的路徑、GNU Emacs 與 Neomacs 的機制和量測結果比較，以及讓任何執行緒和建置都得到相同答案的計數與成長設計。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
