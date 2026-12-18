# 家目錄語意

家目錄解析是由 Lisp 與原生元件共用的原生身分能力。

**解析契約。** 透過 Windows 身分邊界確定使用者使用者設定檔目錄，並公開一條一致的展開規則。

**避免的假設。** Unix passwd 資料庫、硬編碼使用者設定檔路徑或任意啟動器環境，都不能定義使用者家目錄。

<ArchifyDiagram name="porting-processes-home-directory" />

**一致性規則。** Lisp 展開與原生狀態儲存來自同一個已解析身分，避免不同子系統選擇不同使用者設定檔目錄。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
