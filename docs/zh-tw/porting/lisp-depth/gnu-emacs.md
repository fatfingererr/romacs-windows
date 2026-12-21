# GNU Emacs：深度與 C 堆疊

GNU Emacs 是 Romacs 的行為參考。本頁記錄從鏡像修訂版 [`d12a1f9f`][gnu] 原始碼中讀取到的深層 Lisp 工作限制方式，以及其官方 Windows 版本（31.1）在與 Romacs 相同探測下的表現。這裡關注的是行為而非架構：Romacs 沒有複製其中任何實作。

**修訂版說明。** Romacs 的測試固定使用 GNU 修訂版 `45b0f7699df36b3849edc3bdef37d4cb9e75b9ea`，但公開鏡像中沒有這個修訂版（按 hash 查詢 GitHub 的 `emacs-mirror` 與 Savannah，均回覆「not our ref」）。`d12a1f9f` 是下游簽出旁保留作參考的 GNU 檔案修訂版；以下每項陳述都針對該原始碼樹。

## 摘要

1. GNU 為讀取器（`rdstack`）、印出器（`prstack`）、印出循環結構預處理（`ppstack`）和 GC 標記（`mark_stk`）保留**顯式、可在堆積上成長的堆疊**。它們都沒有深度限制。
2. 求值器、C 到 Lisp 的呼叫、`equal`、巨集展開和位元組編譯器都在 **C 堆疊**上遞迴（或寫成 Lisp）。**一個計數器**負責保護：`lisp_eval_depth` 對 `max-lisp-eval-depth`，預設值為 1,600。
3. 真正的 C 堆疊溢位會在**故障發生後處理**：備用堆疊上的訊號處理函式（POSIX）或未處理例外篩選器（Windows）跳回命令迴圈。Lisp 無法捕捉它，而且在垃圾回收期間是致命的。

## 讀取器

`read0` 是一個迭代函式：此修訂版中不存在 `read1`。語法上下文保存在 `enum read_entry_type`（[lread.c 3572–3590][l3572]）；項目位於一個靜態堆疊 `rdstack`（[lread.c 3622–3629][l3622]），由 `xpalloc` 成長且無最大值（[lread.c 3686–3701][l3686]）。開始標記會壓入一個項目並跳回 `read_obj`；每完成一個物件，`while` 迴圈會附加或彈出項目（[lread.c 4263–4374][l4263]）。非區域離開會透過展開項目截回該堆疊（[lread.c 3734–3736][l3734]），因此巢狀的 `read0` 呼叫是安全的。GC 會標記存活項目（[lread.c 3631–3664][l3631]）。

剩餘的一處 C 遞迴是 `substitute_object_recurse`（[lread.c 4398–4474][l4398]），用於 `#N=` 標籤指向非 cons 物件時：它會遞迴處理向量槽位、car **和 cdr**，以及字串屬性列表，且沒有深度計數器。讀取器從不使用 `lisp_eval_depth`。`load` 會拒絕遞迴載入超過三次的檔案（[lread.c 1308–1316][l1308]）：這是計數器，不是堆疊檢查。

## 求值器與計數器

`eval_sub`（[eval.c 2584–2801][e2584]）在 C 堆疊上遞迴：subr 引數、巨集展開和 lambda 主體都會再巢狀一層 `eval_sub`。計數器只在三個位置遞增：

| 位置 | 遞增與檢查 | 錯誤 |
| --- | --- | --- |
| `eval_sub` | [eval.c 2604–2610][e2604]，位於 `maybe_quit` 和 `maybe_gc` 之後 | `(excessive-lisp-nesting DEPTH)` |
| `Ffuncall` | [eval.c 3196–3202][e3196] | `(excessive-lisp-nesting DEPTH)` |
| 位元組碼 `Bcall` | [bytecode.c 783–789][b783] | 普通 `error`，"Lisp nesting exceeds \`max-lisp-eval-depth'"，不含深度資料 |

在 `eval_sub` 中只有 cons 會計數；符號與自求值物件會先回傳。預設值為 1,600（[eval.c 4424–4432][e4424]），其文件字串說明該限制旨在「在無限遞迴導致真正的 C 堆疊溢位（這對 Emacs 是致命的）之前幫你捕捉它」。條件 `excessive-lisp-nesting` 的父條件是 `recursion-error` 和 `error`（[data.c 4184–4190][d4184]）。發出訊號前深度不會遞減；`unwind_to_catch` 會恢復捕捉者儲存的深度（[eval.c 1458][e1458]）。

**預留量。** `lisp-eval-depth-reserve`（200）透過 `max_ensure_room` 向除錯器借出深度（+200）、向每個符合的 `handler-bind` 處理函式借出深度（+200），並向 `signal-hook-function` 借出深度（+20），再由展開項目歸還（[eval.c 254–291][e254]、[1964–1976][e1964]、[2011–2026][e2011]）。`condition-case` 處理函式沒有預留量：它們在展開之後、捕捉者的深度處執行。

**specpdl**（繫結、展開項目、回溯框架）是由 `xpalloc` 成長的堆積陣列（[eval.c 2565–2580][e2565]）；`max-specpdl-size` 僅作為「現已無效」的過時變數保留。

## 位元組碼

每個執行緒有一個固定 4 MiB 的位元組碼堆疊（`BC_STACK_SIZE`，[bytecode.c 328–337][b328]）；會越過堆疊尾端的框架發出普通 `(error "Bytecode stack overflow")`（[bytecode.c 510–515][b510]）。詞法位元組碼函式透過 `Bcall` 呼叫另一個詞法位元組碼函式時，會透過 `goto setup_frame` 複用同一個 C 啟動記錄（[bytecode.c 805–817][b805]）。其他所有情況（包括 `funcall`、`apply`、`mapcar` 在內的 subr、別名、動態繫結位元組碼、直譯執行的閉包、原生編譯函式）都會啟動新的 C 啟動記錄（[bytecode.c 820–824][b820]）。

## C 堆疊溢位

| 平台 | 機制 |
| --- | --- |
| POSIX | 64 KiB 備用訊號堆疊；GC 期間或主執行緒之外發生 `handle_sigsegv`（[sysdep.c 1915–1943][s1915]）時致命，否則若故障位於已知堆疊頂端之外、堆疊大小 1/256 的範圍內，就執行 `siglongjmp (return_to_command_loop, 1)`（[sysdep.c 1863–1910][s1863]） |
| Windows | 透過 `SetUnhandledExceptionFilter` 安裝的 `my_exception_handler` 在 `EXCEPTION_STACK_OVERFLOW` 時把指令指標改寫為 `stack_overflow_handler`（[w32fns.c 12099–12124][w12099]）；該處理函式在 GC 期間終止，否則長跳轉到命令迴圈，並因 MinGW64 的 `longjmp` 會在 Win64 當機而使用 `__builtin_longjmp`（[w32fns.c 12077–12089][w12077]）；`_resetstkoflw` 重新設定保護頁（[w32fns.c 12057–12075][w12057]） |

這次跳轉不經過 `signal_or_quit`，因此 Lisp 處理函式不會看到它。批次位元組編譯會關閉復原機制，理由是「Better crash loudly than attempting to recover from undefined behavior」（寧可明確當機，也不要嘗試從未定義行為中復原）（[bytecomp.el 5749–5752][bc5749]）。求值器、讀取器、印出器或 `equal` 都沒有主動檢查 C 堆疊。Windows 上 `setrlimit` 總是失敗，`getrlimit` 回報的是已認可堆疊（[w32heap.c 484–552][wh484]）；官方 Windows 版本的主執行緒堆疊為 8 MiB。

## 非區域離開

處理函式是由 malloc 配置的 `struct handler` 鏈，包含 `sys_jmp_buf`，以及要恢復的深度、specpdl 索引和位元組碼框架（[lisp.h 3775–3871][lh3775]）。`unwind_to_catch`（[eval.c 1422–1462][e1422]）在 C 堆疊仍處於最深處時，**先執行所有清理再跳轉**，然後恢復 `lisp_eval_depth` 並長跳轉：中間每個 C 框架都會被跳過，不會為其執行任何程式碼。

## 印出器、`equal`、雜湊、複製

| 函式 | 機制 | 限制 |
| --- | --- | --- |
| `print_object`（[print.c 2269–2843][p2269]） | 在 `prstack` 上迭代；仍有少量 C 遞迴（反引號形式、文字屬性） | `print-circle` 為 nil 時巢狀 200：`(error "Apparently circular structure being printed")`（[print.c 2285–2289][p2285]）；為 t 時無限制 |
| `print_preprocess` | 顯式 `ppstack`（[print.c 1431–1514][p1431]） | 無 |
| `equal`（`internal_equal_1`，[fns.c 2860–3023][f2860]） | 在 car 和槽位上進行 C 遞迴、在 cdr 上迴圈，深度超過 10 後使用配對的 `eq` 雜湊表 | 超過 200：`(error "Stack overflow in equal")`（[fns.c 2865–2869][f2865]） |
| `value<` | 帶深度預算的 C 遞迴 | 200："Maximum depth exceeded in comparison"（[fns.c 3116–3119][f3116]） |
| `sxhash` | 有界遞迴 | 深度 3、長度 7（[fns.c 5338–5343][f5338]）；絕不發出訊號 |
| `copy-sequence`、`copy-alist` | 迴圈 | 遇到環時為 `circular-list` |
| `copy-tree` | Lisp（[subr.el 1002–1028][su1002]） | `max-lisp-eval-depth` |

## 垃圾回收

`process_mark_stack`（[alloc.c 6513–6766][a6513]）對「最常見的物件類型」在顯式 `mark_stk` 上進行深度優先處理；緩衝區、框架、視窗、字元表、覆疊和區間樹仍使用 C 遞迴。根包括 specpdl、位元組碼堆疊、讀取堆疊，以及對 C 堆疊的**保守掃描**（`mark_c_stack`、`mark_memory`，[alloc.c 5027–5260][a5027]）。兩個平台上的 GC 期間 C 堆疊溢位都是致命的。

## 位元組編譯器與巨集展開

兩者都以 Lisp 撰寫，只受 `max-lisp-eval-depth` 約束。`byte-compile-form` 每個巢狀形式遞迴一次；`and` 和 `or` 透過每個引數自我呼叫一次的函式編譯，所以即使註解寫著「We use tail recursion」（我們使用尾端遞迴），長 `and` 仍會每個引數消耗一層（[bytecomp.el 4747–4784][bc4747]）。`macroexp--accumulate` 使用 `while` 遍歷長形式列表，因為遞迴會「對非常長的輸入形式產生過深遞迴」（[macroexp.el 60–93][m60]）；`backquote-list*` 則被特殊處理，因為它會「從相對淺層的輸入形式產生極深的展開」（[macroexp.el 425–431][m425]）。

## 實測：Windows 版 GNU Emacs 31.1

使用與 Romacs 相同的探測（[深度量測](/zh-tw/porting/lisp-depth/measurements)），以 `emacs --batch -Q -l` 執行：

| 探測 | 預設設定 | 將 `max-lisp-eval-depth` 提高至 100,000,000 |
| --- | --- | --- |
| 讀取巢狀列表 | 1,048,576（探測上限） | — |
| 對巢狀執行 `eval`（`progn`、`1+`、巨集展開、lambda 主體） | 1,576，隨後 `excessive-lisp-nesting` | 28,672 至 34,816，隨後發生 **C 堆疊溢位**並回傳最上層 |
| 含一百萬個子句或引數的 `cond`、`and`、`or` | 接受 | 接受 |
| 函式自我呼叫 | — | 7,456，隨後 C 堆疊溢位 |
| `mapcar` 重入 Lisp | — | 5,056，隨後 C 堆疊溢位 |
| 印出巢狀列表 | 196，隨後出現循環結構錯誤 | 相同 |
| 對巢狀列表執行 `equal` | 196，隨後 "Stack overflow in equal" | 相同 |

數字是探測找到的最深成功值；每個探測程式自身也會增加少量層數。

---

<small>更多見：[GNU Emacs 鏡像][gnu] `d12a1f9f`</small>

[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[l3572]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3572-L3590
[l3622]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3622-L3629
[l3686]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3686-L3701
[l4263]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4263-L4374
[l3734]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3734-L3736
[l3631]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3631-L3664
[l4398]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4398-L4474
[l1308]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L1308-L1316
[e2584]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2584-L2801
[e2604]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2604-L2610
[e3196]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L3196-L3202
[b783]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L783-L789
[e4424]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L4424-L4432
[d4184]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/data.c#L4184-L4190
[e1458]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1458
[e254]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L254-L291
[e1964]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1964-L1976
[e2011]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2011-L2026
[e2565]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2565-L2580
[b328]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L328-L337
[b510]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L510-L515
[b805]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L805-L817
[b820]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L820-L824
[s1915]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1915-L1943
[s1863]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1863-L1910
[w12099]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12099-L12124
[w12077]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12077-L12089
[w12057]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12057-L12075
[bc5749]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L5749-L5752
[wh484]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32heap.c#L484-L552
[lh3775]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lisp.h#L3775-L3871
[e1422]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1422-L1462
[p2269]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2269-L2843
[p2285]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2285-L2289
[p1431]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L1431-L1514
[f2860]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2860-L3023
[f2865]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2865-L2869
[f3116]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L3116-L3119
[f5338]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L5338-L5343
[su1002]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/subr.el#L1002-L1028
[a6513]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L6513-L6766
[a5027]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L5027-L5260
[bc4747]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L4747-L4784
[m60]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L60-L93
[m425]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L425-L431
