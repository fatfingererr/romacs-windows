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

## 6. 為什麼航班查詢不用 worker VM？

昂貴部分是等待遠端服務，不是 Romacs 內部的 CPU 計算。CPU worker 不會讓網路更快回應，主要範例也不需要讓原命令 parked。

如果服務之後回傳大型凍結資料集，需要昂貴的純分析，那個獨立分析步驟可以用 `isolate-spawn` 交給 worker。主 VM 仍要驗證並套用最終結果。

### 對照範例：用 worker 計算質數

「計算不超過 N 的質數數量」是計算機領域常見的 CPU 密集任務。以下使用**埃拉托斯特尼篩法**：建立布林向量，從每個質數的平方開始，把它的倍數標記成非質數，最後計算仍為質數的位置。

```lisp
(defun my-count-primes (n)
  (interactive "nCount primes through N: ")
  (message "Counting primes through %d ..." n)
  (isolate-on-done
   (isolate-spawn
    '(lambda (limit)
       (if (< limit 2)
           0
         (let ((sieve (make-vector (1+ limit) t))
               (p 2)
               (count 0))
           (aset sieve 0 nil)
           (aset sieve 1 nil)
           (while (<= (* p p) limit)
             (when (aref sieve p)
               (let ((multiple (* p p)))
                 (while (<= multiple limit)
                   (aset sieve multiple nil)
                   (setq multiple (+ multiple p)))))
             (setq p (1+ p)))
           (setq p 2)
           (while (<= p limit)
             (when (aref sieve p)
               (setq count (1+ count)))
             (setq p (1+ p)))
           count)))
    n)
   (lambda (job)
     (message "Primes: %d" (isolate-await job 0)))))
```

執行 `M-x my-count-primes RET 100000 RET`，完成後會在 echo area 顯示：

```text
Primes: 9592
```

這個任務符合 worker 的三個條件：

1. **輸入可凍結**：只有整數 `n`，worker 不需要讀取會變化的 buffer。
2. **計算純粹且昂貴**：篩選向量與迴圈都是 CPU 工作；向量只存在於 worker 的計算中。
3. **輸出是資料**：只回傳一個整數，不直接修改權威編輯器狀態。

執行順序如下：

```text
主 VM：接收 N → isolate-spawn → 註冊 callback → 原命令結束 → 其他編輯 → 顯示數量
Worker：             建立篩選向量 → CPU 計算 ───────────────→ 回傳整數
```

`isolate-spawn` 回傳 future；`isolate-on-done` 註冊完成 callback，所以原命令可以先結束。Worker 計算時，主 VM 可以處理其他編輯命令。完成後，主 VM 在適當等待點執行 callback，並以 `(isolate-await job 0)` 取出已完成的結果。

這個範例只顯示訊息，沒有把結果套用到某個 buffer，因此不需要 buffer 版本檢查。如果改成更新「目前報告」或 mode line，就仍要加入請求身分與新鮮度檢查，避免舊計算覆蓋新結果。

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
