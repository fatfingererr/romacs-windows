# 第 4 課：查詢航班，但不原地等待

這一課把前面的概念組合成一個 Elisp 風格範例：查詢航班，在網路請求等待期間讓其他編輯工作繼續，最後只發布最新請求的結果。

::: warning 教學假程式碼
以下 `romacs-await` 與航班輔助函式都是範例名稱，不是已核實的 Romacs API。本課重點是執行順序與所有權，不是可直接複製的網路程式碼。
:::

## 1. 命令範例

```lisp
(defvar my-flight-request-serial 0)

(defun my-query-flight (flight-number)
  (interactive "sFlight number: ")

  ;; 新命令讓舊請求失效。
  (setq my-flight-request-serial
        (1+ my-flight-request-serial))

  (let ((request-id my-flight-request-serial)
        (request
         (my-start-flight-request flight-number)))

    (message "正在查詢 %s ..." flight-number)

    ;; 僅用於教學的停駐點。
    (let ((response (romacs-await request)))

      ;; 恢復後，只發布最新請求的結果。
      (when (= request-id my-flight-request-serial)
        (with-current-buffer (get-buffer-create "*Flight Status*")
          (erase-buffer)
          (insert
           (format "航班：%s\n狀態：%s\n預計時間：%s\n"
                   (my-flight-number response)
                   (my-flight-status response)
                   (my-flight-eta response))))
        (display-buffer "*Flight Status*")))))
```

成功結果可能是：

```text
航班：BR712
狀態：準時
預計時間：14:35
```

## 2. 跟隨執行順序

```text
1. 主 VM 執行 my-query-flight
2. 命令啟動外部航班請求
3. Elisp 到達 romacs-await
4. VM 保存回合，主機記住 turn ID
5. 主 VM 處理其他編輯命令
6. 航班服務回應
7. 主機根據完成事件恢復保存的回合
8. Elisp 從 romacs-await 後繼續
9. 主 VM 驗證 request-id 並更新 *Flight Status*
10. 準備新的顯示快照
```

```text
主 VM：
查詢 BR712 → 停駐 → 使用者編輯 → 恢復 → 顯示結果

外部：
             航班請求執行中 ─→ 回應
```

原命令與編輯命令不是在主 VM 上平行執行，而是在明確等待點讓出，之後再恢復。

## 3. 為什麼檢查序號？

假設連續發出兩次查詢：

```text
第一次：BR712
第二次：CI100
```

網路按以下順序回應：

```text
CI100 先到達
BR712 後到達
```

如果不檢查身分，較晚到達的 BR712 可能覆蓋更新的 CI100 結果。

```lisp
(when (= request-id my-flight-request-serial)
  ...)
```

這個條件表示：**只有它仍是使用者最新請求時才發布結果。** 第二次命令遞增序號，所以第一次結果恢復時已經過期。

## 4. 每一步由誰負責？

| 步驟 | 所有者 |
| --- | --- |
| 啟動命令並擷取請求 ID | 主 VM |
| 執行 HTTP 請求 | 外部請求執行階段或處理程序 |
| 保存與恢復停駐計算 | VM 與主機 |
| 等待期間接收無關鍵盤輸入 | 主機 |
| 等待期間執行無關編輯命令 | 第一回合停駐後的主 VM |
| 判斷結果是否最新 | 恢復後的主 VM |
| 修改 `*Flight Status*` | 主 VM |
| 繪製更新後的緩衝區 | 新快照之後的呈現層 |

航班服務不能直接編輯結果緩衝區；主機收到回應，也不能證明結果仍然最新。

## 5. 對比同步命令

同步版本概念上是：

```lisp
(let ((response (my-flight-request-sync "BR712")))
  (display-flight-result response))
```

如果同步請求占用主 VM 兩秒，其他需要該 VM 的命令也會等待。只在外層加上「park」沒有幫助：底層操作必須支援非同步完成，VM 也必須允許目前執行邊界停駐。

## 6. 為什麼不用 worker VM？

昂貴部分是等待遠端服務，不是 Romacs 內部的 CPU 計算。CPU worker 不會讓網路更快回應。

如果服務之後回傳大型凍結資料集，需要昂貴的純分析，那一個獨立分析步驟可以考慮 worker。主 VM 仍要驗證並套用最終結果。

## 7. 嘗試擴充範例

1. 為每個航班增加獨立結果 buffer，更新前應檢查什麼身分？
2. 新查詢開始時取消舊查詢；如果取消與完成同時發生，還要做什麼？
3. 加入逾時；哪一層應該恢復回合，Elisp 恢復後應做什麼？
4. 在 mode line 顯示「查詢中……」；最新有效結果到達前應顯示什麼過渡值？

## 自測

1. 為什麼 `my-query-flight` 等待時，使用者仍能編輯？
2. 為什麼發出更新的 CI100 查詢後，BR712 結果會被忽略？
3. 為什麼外部航班服務不能直接更新 `*Flight Status*`？
4. 為什麼這個範例使用 parking，而不是 CPU worker？

回到[教學首頁](/zh-tw/tutorial/)，或繼續閱讀[執行回合與等待](/zh-tw/architecture/runtime/turns-and-waits)的架構契約。
