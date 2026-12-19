# 第 3 課：搬走計算，還是停止原地等待？

Worker VM 與 parked turn 都能改善回應能力，但解決的是不同瓶頸。

> Worker 改變**誰來計算**；parking 改變**等待時主 VM 是否必須留在原地**。

## 1. 先找出時間花在哪裡

### CPU 密集型工作

```text
主 VM：計算計算計算……
```

例如分析大型凍結輸入、搜尋大型文字快照或轉換資料。如果任務純粹且可隔離，worker 可能有幫助。

### I/O 密集型工作

```text
主 VM：發送請求 → 等外部結果
```

例如 Git、語言伺服器、HTTP、檔案或網路 I/O。主要問題是等待，因此需要非同步完成；若保留原命令等待結果，也可能使用 parked turn。

## 2. Worker 的實際 API 與範例

任務需要符合這些條件：

1. 昂貴部分主要是 CPU 計算。
2. 輸入可以凍結。
3. 輸出是資料，不是任意修改使用中的狀態。
4. 所有者能附加版本並拒絕過期結果。

```text
凍結輸入 → worker 純計算 → 有版本的資料 → 所有者驗證
```

Romacs 提供 `isolate-spawn` 在 worker isolate 執行函式並回傳 future。以下範例沿用官方效能指南的 TODO 計數器：

```lisp
(defvar-local my-todo-count nil)

(defun my-count-todos ()
  (let* ((source (current-buffer))
         (snapshot (buffer-snapshot))
         (job (isolate-spawn
               '(lambda (text)
                  (let ((case-fold-search nil) (start 0) (n 0))
                    (while (string-match "TODO" text start)
                      (setq start (match-end 0) n (1+ n)))
                    n))
               (snapshot-string snapshot))))
    (unwind-protect
        (let ((count (isolate-await job)))
          (when (buffer-snapshot-current-p snapshot source)
            (with-current-buffer source
              (when (and (= (point-min) (snapshot-begin snapshot))
                         (= (- (point-max) (point-min))
                            (length (snapshot-string snapshot))))
                (setq my-todo-count count)))))
      (unless (isolate-future-done-p job)
        (isolate-future-cancel job)))))
```

這段程式碼同時展示四件重要的事：

- `buffer-snapshot` 與 `snapshot-string` 把輸入凍結，worker 不會一邊搜尋、主 VM 一邊修改同一份文字。
- `isolate-spawn` 接受符號或 quoted lambda form；這裡把純文字交給 worker 計算 TODO 數量。
- `isolate-await` 等待 future 的結果。等待期間主機可以執行其他命令，不代表主 VM 忙等。
- 套用結果前，`buffer-snapshot-current-p` 與 narrowing 範圍檢查確保來源仍然符合快照；未完成工作則在 `unwind-protect` 中取消。

小型 `setq`、在目前 point 編輯，或任意依賴上下文的 `:eval`，不會只因為可能很慢就變成 worker 任務。

## 3. 等待與讓出的實際 API

| 需求 | 已核實的 API | 作用 |
| --- | --- | --- |
| 在 worker 執行純計算 | `isolate-spawn` | 建立工作並回傳 future |
| 保留原命令並等待 worker | `isolate-await` | 取得結果；等待時主機可執行其他命令 |
| 以完成通知處理 worker 結果 | `isolate-on-done` | 註冊 callback；callback 可用 `(isolate-await done 0)` 取結果 |
| 等待外部程序輸出 | `accept-process-output`、`call-process` | 在可停駐 turn 中，支援的等待點可自動 parking |
| 主 VM 長命令分批讓出 | `romacs-yield` | 在可停駐邊界主動讓出，不是等待某個 HTTP 回應 |

不能在任何程式外層包一個自創名稱，就讓任意計算變成可恢復的非同步工作。必須使用 Romacs 實際提供、且支援目前等待方式的 API。

Parking 需要三層合作：

| 層 | 職責 |
| --- | --- |
| Elisp | 到達由支援停駐的 API 提供的等待點 |
| Rust VM | 判斷目前 run 能否停駐，保存可恢復 engine 與回合狀態 |
| Host | 啟用可停駐執行，保存 turn ID，排程其他工作並以完成事件恢復 |

任意同步 API 仍可能阻塞；連續兩秒的 CPU `:eval` 也沒有可以停駐的外部等待點。概念上 parking 類似 `async/await`：Elisp 到達支援的等待點，VM 保存 continuation，host 之後恢復原計算。

## 4. 選擇指南

| 任務 | 優先模型 | 原因 |
| --- | --- | --- |
| 對 20 MB 凍結文字做純搜尋 | Worker VM | CPU 工作，輸入輸出都是資料 |
| 向語言伺服器請求診斷 | 非同步 callback，或支援的等待點＋parked turn | 主要時間是外部等待 |
| 在目前 point 插入字元 | 主 VM | 修改權威狀態並依賴活動上下文 |
| 便宜的 mode line 格式化 | 主 VM | 隔離成本會超過工作本身 |
| 根據凍結資料計算昂貴 mode line 摘要 | 重設計後可用 worker | 必須定義過渡顯示與新鮮度 |
| 使用活動上下文的任意 mode line `:eval` | 除非重設計，否則主 VM | Worker 無法透明重現活動上下文 |

## 5. 兩種機制可以組合

主 VM 可以把工作交給 worker，並以 `isolate-await` 等待結果。Worker 搬走計算，parking 避免原地等結果。若改用 `isolate-on-done`，原命令可以先結束，完成後再執行 callback，不需要保存原 turn。

並非每個 worker 任務都需要 parking，也不是每個 parked turn 都涉及 worker。兩種模型都需要取消、有界佇列、完成身分、新鮮度檢查，以及明確的可見效果所有者。

## 6. 常見誤解

- **「Parking 能讓任意 Lisp 非同步。」** 只有支援的等待點可以停駐。
- **「`romacs-yield` 就是等待特定請求完成。」** 它是長命令分批讓出的機制。
- **「Worker 完成後能直接更新真實 buffer。」** 所有者必須驗證並套用結果。
- **「每個慢操作都需要 worker。」** I/O 等待需要另一項機制。
- **「A 停駐、B 執行，就代表它們在主 VM 平行執行。」** VM 只在明確邊界交錯執行回合。

## 自測

1. 為什麼凍結文字搜尋比 Git 請求更適合 worker？
2. `isolate-await` 與 `isolate-on-done` 對原命令的生命週期有什麼不同要求？
3. 為什麼存在 parking 時，同步 I/O 仍可能阻塞？
4. 為什麼把 mode line 計算交給 worker 後，必須定義過渡期顯示？

下一課：[航班查詢](/zh-tw/tutorial/flight-query)。
