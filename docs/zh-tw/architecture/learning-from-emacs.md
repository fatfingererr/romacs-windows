# Romacs 的不可變影格

**不可變影格**是在某個時刻取得的穩定顯示結果。可以把它想成編輯器的一張**照片**：緩衝區之後仍可繼續變化，但正在版面配置或繪製的這張照片不會在算繪器腳下被改掉。

實作把邊界上的值稱為 `FrameSnapshot`。「不可變影格」強調顯示結果，「不可變快照」強調有版本的資料。不可變的是交付出去的這個版本，**不是**編輯器繼續編輯的能力。

本文先說明快照是什麼、Romacs 為什麼需要它，再分析優點與代價，最後對照 GNU Emacs 的不同做法。

## 1. 不可變影格位於哪裡？

`romacs-store` 管理可變、有版本的編輯器狀態：緩衝區文字、markers、文字屬性、overlays、復原資訊與交易。主虛擬機器和 Emacs Lisp 命令修改這些狀態。顯示準備完成後，Romacs 把一份穩定結果交給呈現層：

```text
romacs-store 中可變的編輯器狀態
   ↓
主虛擬機器：命令與 Emacs Lisp 顯示準備
   ↓
不可變 FrameSnapshot
   ↓
純 Rust 版面配置
   ↓
場景
   ↓
算繪執行緒／GPU
```

邊界只有一個方向：

- 編輯側可以繼續產生新狀態。
- 呈現側讀取自己拿到的版本。
- 版面配置與算繪不能在繪製時修改緩衝區或回呼 Lisp。

所以，「不可變」不是說畫面永遠凍結，而是說**一個影格內部保持穩定；更新的狀態會產生新的快照**。

參見 [`frame.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/frame.rs)、[編輯器狀態](/zh-tw/architecture/runtime/editor-state)與[影格處理管線](/zh-tw/architecture/rendering/frame-pipeline)。

## 2. Romacs 為什麼需要這條邊界？

需求不只是「讓繪製更快」，而是讓編輯、可程式化顯示準備與呈現透過明確的所有權邊界合作。

### 並行變化時仍看到一致畫面

舊影格可能還在版面配置或算繪執行緒上，命令已經產生了新文字。如果雙方共享可變狀態，算繪器可能讀到一半舊、一半新的內容。避免這種情況需要單執行緒順序、鎖定或細粒度版本檢查。

快照則讓每個取用者看到一個完整、一致的版本。如果它已經過期，Romacs 可以直接捨棄，而不必在繪製到一半時修補它。

### 呈現不依賴使用中的 Lisp 世界

Emacs Lisp 仍負責命令、模式與顯示相關策略；但快照交付後，算繪器不必遍歷使用中的 Lisp 物件、求值 mode line 表達式，或向主模式詢問 face。

這讓算繪側更容易排程與推理。緩慢的繪製只會延遲呈現，不會重寫編輯歷史，也不要求算繪器與任意 Lisp 執行同步。

### 明確處理過期結果與背壓

有版本的交付讓「這個結果已經舊了」成為可表達的狀態。當較早的顯示工作尚未完成、新輸入又到達時，系統可以捨棄過期工作，而不是讓過期影格無限排隊。

AI 代理驅動的編輯也會受益：背景或自動命令產生新狀態時，舊影格可能仍在呈現。不過，快照並不是 AI 代理專用機制；普通輸入、視窗變化與算繪同樣使用這條邊界。

### 為算繪管線提供穩定輸入

GPU 繪製會受益於穩定、準備好的輸入，但 **GPU 不是不可變影格存在的根本原因**。可變算繪器也能使用 GPU。Romacs 主要透過快照定義所有權、一致性與並行規則。

同樣，Lisp 虛擬機器並不強制採用這種設計。Lisp 虛擬機器可以搭配許多顯示架構；Romacs 選擇它，是為了把呈現與使用中的 Lisp 機器分開。

## 3. 快照變成不可變之前發生什麼？

Romacs 沒有移除可程式化 redisplay，而是在純呈現邊界**之前**完成依賴 Lisp 的準備：

```text
frame_snapshot
   ↓
prepare_redisplay
   ├─ pre-redisplay-functions
   └─ window-change hooks
   ↓
逐個視窗處理
   ├─ 可選的提前 fontify
   ├─ 調整 point 可見性
   ├─ window-start 改變時執行 window-scroll-functions
   ├─ fontify 可見範圍
   └─ 展開 mode line／header line 的 :eval
   ↓
不可變 FrameSnapshot
   ↓
純 Rust 版面配置 → 場景 → 算繪執行緒／GPU
```

圖中所有 Lisp 求值都在主虛擬機器產生快照之前或之中執行，不在算繪執行緒或 GPU 上執行。

### 字體化

Rust 找出仍需字體化的可見範圍，再呼叫 Lisp，並防止遞迴 redisplay 與遞迴字體化。Lisp 修改文字屬性後，Rust 會重新讀取狀態並進行有上限的重試，而不是假定一次呼叫必定成功。

處理大型檔案時，背景工作虛擬機器可以在編輯器閒置時字體化緩衝區快照，分批傳回文字屬性。主虛擬機器套用有效結果、捨棄過期結果；如果範圍尚未完成，它可以自行完成，而不是等待背景工作虛擬機器。

在經典 C 模式中，小幅 `self-insert-command` 編輯可能先以繼承的 face 顯示插入字元，下一影格再字體化。這項有意的差異記錄在 [`VM2-CC-FONTIFY-AFTER-FRAME.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-CC-FONTIFY-AFTER-FRAME.md)。

### Mode line 與視窗 Hook

固定 `%` mode line 格式由 Rust 處理。`:eval` 項目仍會透過 [`mode_line.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/mode_line.rs) 呼叫 Lisp 求值器，但它屬於顯示準備，不是 GPU 算繪器的回呼。

Rust 會先檢查相關狀態，再決定是否因視窗大小變化進入 Lisp。捲動時，它偵測 `window-start` 的變化，呼叫 Hook，然後重新讀取視窗狀態，因為 Lisp 可能再次修改它。參見 [`redisplay.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/redisplay.rs) 與 [`window_change.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/window_change.rs)。

三種執行角色因此必須區分：

| 角色 | 職責 |
| --- | --- |
| 主虛擬機器 | 持有權威編輯器狀態，執行命令與 redisplay 相關 Lisp。 |
| 背景工作虛擬機器 | 從緩衝區快照計算隔離工作，例如字體化。 |
| 算繪執行緒／GPU | 取用版面配置與場景資料，不求值 Lisp，也不修改緩衝區。 |

## 4. 優點與代價

| 優點 | 代價與限制 |
| --- | --- |
| 每個取用者都看到一個一致的顯示版本。 | 必須準備並傳遞顯示資料。 |
| 所有權明確，算繪沒有反向修改緩衝區的路徑。 | 舊影格在取用者釋放前可能繼續占用記憶體。 |
| 工作可以跨執行緒，不必回呼使用中的 Lisp 機器。 | 為過期影格做的工作可能浪費。 |
| 可以識別並捨棄過期影格。 | 可見影格可能暫時落後於最新編輯狀態。 |
| 緩慢呈現不需要與任意 Lisp 同步。 | 快照準備期間的慢 Lisp 仍會延遲新影格。 |

最後一項很重要：**不可變影格不會消除慢 mode line Lisp 或所有字體化延遲。** 它把這些成本與純版面配置、算繪分開，並不會讓所有顯示準備免費。

持久化或有版本的資料結構可能降低複製成本，但那是另一項實作選擇。這項設計既不要求、也不能證明 Romacs 使用 rope。

效能結果也不能只歸因於不可變影格。回應能力取決於有上限的工作、版本檢查、背景工作虛擬機器隔離、排程、算繪與其他實作決策；分析 benchmark 前必須先做效能剖析。

## 5. GNU Emacs 有何不同？

GNU Emacs 的 **redisplay** 決定哪些文字、視窗位置、face、mode line 與其他元素應該顯示。在此過程中，它可以直接呼叫 Lisp：

| Redisplay 情況 | Lisp 入口 |
| --- | --- |
| 可見文字尚未 fontify | `fontification-functions`，通常進入 JIT Lock、Font Lock 與主模式 |
| Mode line 項目包含 `:eval` | 該項目中的任意 Lisp |
| 視窗捲動或改變大小 | 相關的 window-scroll 或 window-change Hook |

這些都是條件式入口，不是每一影格都會執行的呼叫清單。

### GNU 做法的優點

**JIT Font Lock 避免不必要的工作。** 開啟大型檔案時先字體化整個檔案可能很昂貴，所以 GNU 可以只按需處理可見部分；參見 [Font Lock 手冊](https://www.gnu.org/software/emacs/manual/html_node/emacs/Font-Lock.html)。

**顯示時求值能得到最新結果，也極具擴充性。** Mode line 的 `:eval` 表達式可能讀取 point、目前緩衝區、視窗或 frame、narrowing、處理程序、版本控制狀態，以及 Lisp 能存取的任何其他狀態。在目前上下文中求值，不需要一套通用相依系統預測任意使用者自訂計算；參見 [Mode Line Data](https://www.gnu.org/software/emacs/manual/html_node/elisp/Mode-Line-Data.html)。

### 相應的取捨

同一設計也讓顯示決策與使用中的 Lisp 機器緊密耦合。慢 Lisp 會直接拖延 redisplay；求值程式碼可能修改顯示程式碼正在使用的全域狀態；獨立算繪執行緒也無法隨意回呼唯一的 Lisp 機器。

所以，核心差異不是「Emacs 的像素可變，Romacs 的像素不可變」，而是 **Lisp 執行與使用中的編輯器狀態位於呈現流程的哪個位置**：

| 問題 | Romacs | GNU Emacs |
| --- | --- | --- |
| 顯示相關 Lisp 何時執行？ | 快照準備之前或之中 | Redisplay 決策期間 |
| 什麼進入純版面配置與算繪？ | 不可變 `FrameSnapshot` | 沒有對應的 Romacs 式所有權邊界 |
| Romacs 算繪執行緒會求值 Lisp 嗎？ | 不會 | 不適用；GNU 顯示程式碼與 Lisp 機器緊密耦合 |
| 得到什麼？ | 穩定交付與獨立呈現 | 按需計算、最新結果與直接擴充能力 |
| 主要代價是什麼？ | 快照準備與明確的新鮮度管理 | 同步延遲與共享狀態耦合 |

Romacs 保留 Lisp 顯示準備。它改變的是準備完成後的邊界，不是把 Lisp 從編輯或顯示策略中移除。

## 6. 為什麼 GNU Emacs 不能只把繪製移到另一條執行緒？

只移動最後繪製操作，redisplay 對 Lisp 的呼叫與對 Lisp 物件的使用仍然留在原處。

在 [2025 年 emacs-devel 討論](https://lists.gnu.org/r/emacs-devel/2025-08/msg00209.html)中，Gerd Möllmann 提到自己在 redisplay 回呼 Lisp 之處停下，Eli Zaretskii 則把顯示程式碼與 Lisp 機器、Lisp 物件的關係描述為緊密耦合。相關的[並行 redisplay 討論](https://lists.gnu.org/archive/html/emacs-devel/2025-08/msg00240.html)考慮過先準備有版本的文字與顯示資訊，再交給 GUI 程式碼。Eli 也提醒，如果 `redisplay_windows` 仍等待主 Lisp 命令，只移動最後繪製步驟的收益可能有限。

相容性是另一項成本。Eli 在 [2023 年的討論](https://lists.gnu.org/archive/html/emacs-devel/2023-07/msg00400.html)中談到 redisplay Hook 與 mode line `:eval` 引起的全域狀態錯誤，包括求值期間選中的視窗或 frame 被刪除。[慢 mode line 討論](https://lists.gnu.org/archive/html/emacs-devel/2023-09/msg01190.html)考慮過對 `:eval` 做 debounce，在減少昂貴求值與可能顯示過期資訊之間取捨。

因此，GNU 若要採用 Romacs 式邊界，必須保留或有意重新定義可程式化 redisplay 語意，而不只是增加一條執行緒。

## 7. 簡短總結

> Romacs 在純版面配置與算繪之前準備穩定、有版本的快照。就像照片一樣，即使編輯器產生了新狀態，這個影格也不會改變。它讓呈現得到一致輸入，並移除算繪器對 Lisp 的回呼；代價是快照準備、可能浪費的過期工作，以及新鮮度管理。GNU Emacs 則允許 redisplay 直接呼叫 Lisp，以緊密耦合換取最新結果與彈性。

## 8. 檢查是否理解

1. 為什麼不可變影格不會阻止後續編輯？
2. `FrameSnapshot` 邊界改變了什麼所有權？
3. 為什麼過期快照可以捨棄，而不必修補？
4. 哪些 Lisp 回呼仍會在 Romacs 完成快照前執行？
5. 呈現與 Lisp 分開後，仍有哪些成本？
6. 為什麼 GNU Emacs 在 redisplay 時執行字體化與 mode line 程式碼？
7. 為什麼只把 GNU 最後的繪製呼叫移到另一條執行緒還不夠？

### 繼續閱讀

- [主要互動路徑](/zh-tw/architecture/interaction-path)
- [Romacs 的執行環境](/zh-tw/architecture/execution-environment)
- [影格處理管線](/zh-tw/architecture/rendering/frame-pipeline)
- [背景工作隔離](/zh-tw/architecture/concurrency/worker-isolation)
- [`VM2-REDISPLAY2.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-REDISPLAY2.md)：已記錄的 redisplay 差異
