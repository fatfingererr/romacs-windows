# 第 4 課：查詢航班，但不原地等待

這一課用已核實的 `url-retrieve` 組合前面的概念：發出非同步請求，讓原命令先結束；網路等待期間繼續編輯，完成後由主 VM 執行 callback，而且只發布最新請求的結果。

::: info 範例範圍
指令直接接受航班狀態服務的 URL，並把原始 HTTP 回應放進 `*Flight Status*`。實際 endpoint、認證方式與回應格式由航班服務決定，本課不假造航班資料解析器。
:::

## 1. 可直接研究的命令範例

```lisp
(require 'url)

(defvar my-flight-request-serial 0)

(defun my-query-flight (url)
  (interactive "sFlight status URL: ")
  (setq my-flight-request-serial
        (1+ my-flight-request-serial))
  (let ((request-id my-flight-request-serial))
    (message "Querying flight status ...")
    (url-retrieve
     url
     (lambda (status id)
       (when (= id my-flight-request-serial)
         (if (plist-get status :error)
             (message "Flight query failed: %S"
                      (plist-get status :error))
           (let ((response (current-buffer)))
             (with-current-buffer (get-buffer-create "*Flight Status*")
               (erase-buffer)
               (insert-buffer-substring response)
               (goto-char (point-min)))
             (display-buffer "*Flight Status*")))))
     (list request-id))))
```

這裡使用的都是實際函式：

- `url-retrieve` 發起非同步請求，完成時呼叫 callback。
- callback 的第一個引數是 `status`，後面的 `id` 來自第三個引數 `CBARGS`，也就是 `(list request-id)`。
- `plist-get` 檢查 `:error`；成功時，callback 的目前 buffer 是回應 buffer。
- `insert-buffer-substring` 把回應複製到結果 buffer，`display-buffer` 將它顯示出來。

這個範例**沒有讓原命令 parked**。原命令在 `url-retrieve` 返回後就結束，之後執行的是完成 callback。

## 2. 跟隨執行順序

```text
1. 主 VM 執行 my-query-flight
2. url-retrieve 啟動外部 HTTP 請求
3. 原命令結束，不保留等待中的 turn
4. 主 VM 處理其他編輯命令
5. 航班服務回應
6. 主 VM 在適當邊界執行完成 callback
7. callback 驗證 request-id 並更新 *Flight Status*
8. 準備新的顯示快照
```

```text
主 VM：
發出查詢 → 命令結束 → 使用者編輯 → 執行 callback → 顯示結果

外部：
           HTTP 請求進行中 ─→ 回應
```

原命令與編輯命令不是在主 VM 上平行執行。網路工作在外部進行，callback 則與其他主 VM 工作依序執行。

## 3. 為什麼檢查序號？

假設連續發出兩次查詢：

```text
第一次：BR712 的狀態 URL
第二次：CI100 的狀態 URL
```

網路按以下順序回應：

```text
CI100 先到達
BR712 後到達
```

如果不檢查身分，較晚到達的 BR712 可能覆蓋更新的 CI100 結果。

```lisp
(when (= id my-flight-request-serial)
  ...)
```

這個條件表示：**只有它仍是使用者最新請求時才發布結果。** 第二次命令遞增序號，所以第一次回應的 callback 執行時已經過期。`CBARGS` 把每次請求自己的 `request-id` 帶進 callback，不需要依賴捕捉 lexical closure。

## 4. 每一步由誰負責？

| 步驟 | 所有者 |
| --- | --- |
| 啟動命令並產生請求 ID | 主 VM |
| 執行 HTTP 請求 | URL 請求執行階段與外部處理程序 |
| 等待期間接收無關鍵盤輸入 | 主機 |
| 等待期間執行無關編輯命令 | 原命令結束後的主 VM |
| 判斷結果是否最新 | 執行 callback 的主 VM |
| 修改 `*Flight Status*` | 主 VM |
| 繪製更新後的緩衝區 | 新快照之後的呈現層 |

航班服務不能直接編輯結果緩衝區；主機收到回應，也不能證明結果仍然最新。

## 5. 對比同步命令

Romacs 也提供實際的同步介面 `url-retrieve-synchronously`：

```lisp
(let ((response (url-retrieve-synchronously url nil nil 10)))
  (when response
    (with-current-buffer response
      (goto-char (point-min))
      (message "%s" (buffer-string)))))
```

最後一個 `10` 是逾時秒數。其等待迴圈使用 `accept-process-output`；在可停駐 turn 中，這些支援的等待點可以自動 parking，讓主機執行其他工作。這不是「所有環境都保證不阻塞」：目前 run 必須允許停駐，且程式仍保留原命令等待回應。

本課主要範例採用更簡單的非同步 callback：原命令先結束，因此不需要為它保存與恢復 turn。

## 6. 為什麼不用 worker VM？

昂貴部分是等待遠端服務，不是 Romacs 內部的 CPU 計算。CPU worker 不會讓網路更快回應，主要範例也不需要讓原命令 parked。

如果服務之後回傳大型凍結資料集，需要昂貴的純分析，那個獨立分析步驟可以用 `isolate-spawn` 交給 worker。主 VM 仍要驗證並套用最終結果。

## 7. 嘗試擴充範例

1. 為每次查詢保留獨立結果 buffer，更新前應檢查什麼身分？
2. 新查詢開始時取消舊請求；如果取消與完成同時發生，為什麼仍需要序號檢查？
3. 加入逾時與錯誤回應 buffer 的清理，應由哪一層負責？
4. 在 mode line 顯示「查詢中……」；最新有效結果到達前應顯示什麼過渡值？

## 自測

1. 為什麼 `url-retrieve` 發出請求後，原命令可以結束？
2. 為什麼發出更新的 CI100 查詢後，BR712 結果會被忽略？
3. 為什麼外部航班服務不能直接更新 `*Flight Status*`？
4. 為什麼主要範例不需要 worker VM，也不需要讓原命令 parked？

回到[教學首頁](/zh-tw/tutorial/)，或繼續閱讀[執行回合與等待](/zh-tw/architecture/runtime/turns-and-waits)的架構契約。
