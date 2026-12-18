# 發行邊界

可執行檔、整合編輯器與可發行套件是不同交付物，各有不同的驗證要求。

<ArchifyDiagram name="porting-gui-distribution-boundary" />

**套件契約。** 要求、檔案配置、原生依賴與啟動行為必須明確。

**驗證契約。** 成品總和檢查碼與簽章把發行位元組繫結到發行版本和簽章身分。

**範圍規則。** GUI 行為不能證明背景工作虛擬機器、使用中映像、keeper、遠端、瀏覽器或外部呼叫能力。每項能力都有自己的契約與原始碼證據。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
