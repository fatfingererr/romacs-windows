# Windows 最佳化建置的指令分派

計數與成長設計約束的是程式碼執行*前*消耗的堆疊。程式碼執行*期間*消耗的堆疊，取決於串線式程式碼如何把控制權從一條指令交接給下一條，而這由最佳化器決定。開發測試通過在這裡不能作為證據：只有最佳化程式的機器碼才能證明。本頁記錄如何為 Windows 最佳化建置確立上界，以及它仍依賴哪些條件。

## 直譯器如何交接

處理函式的型別是 `fn(engine, registers, instruction)`。它透過該指令處理函式槽位中的尾端呼叫，交接給下一條指令。若編譯為 `jmp`，處理函式的框架會在下一條指令執行前移除；若編譯為 `call`，該框架會一直保留到執行回傳。Windows 有兩個重要事實：

- **Win64 用暫存器傳遞四個引數**，System V 則傳遞六個。處理函式若要把工作交給有五個或六個引數的輔助函式，在 Windows 上就必須使用 `call`。由一百萬次這類呼叫組成的迴圈曾耗盡任何大小的堆疊（「Win64 尾端呼叫洩漏堆疊」缺陷，只在最佳化建置中出現）。
- **下游修復（T-DIST-1），僅 Windows**：每次輪詢都穿過所有保留框架回傳驅動器（`lend.rs`、`after_poll`），由驅動器恢復指令；Windows 上每 `POLL_TICKS` = 512 tick 輪詢一次（其他平台為 10,000）；原生呼叫也計為一個 tick（`native_tick`），因為它可能保留框架。

```rust
// threaded/lend.rs (downstream)
pub(super) const POLL_TICKS: i64 = if cfg!(windows) { 512 } else { 10_000 };

pub(super) fn native_tick(e: &mut Engine<'_>) {
    if cfg!(windows) { e.budget -= 1; }
}
```

## 讀取機器碼

最佳化程式採用儲存庫的 `release` 組態（thin LTO、16 個程式碼產生單元）、混合 C 執行階段，並保留行表以解析名稱。腳本用 `dumpbin /DISASM` 反組譯整個 `romacs-vm-gui.exe`，找出所有經由處理函式槽位的間接控制轉移，將其分類為 `jmp` 或 `call`，量測每個函式序言（壓疊和 `sub rsp`），再透過 Windows 的 `dbghelp`（`SymFromAddr`）從 PDB 解析位址名稱。

| | 基線（v0.3.0 + Windows） | 候選版本 |
| --- | --- | --- |
| 讀取的指令數 | 9,777,220 | 9,771,420 |
| 透過 `jmp` 交接 | 95 | 95 |
| 透過 `call` 交接 | 2，都在直譯器之外（`piper::Reader::poll_available`、`std` `read_to_end`）：符合模式但屬於另一種間接呼叫 | 同樣 2 個 |
| 執行交接的直譯器函式 | 77；最大框架 208 位元組（`closures::enter_closure_slow`） | 77；相同 |
| 雖執行交接卻被**呼叫**的直譯器函式 | 2：`calls::enter_resolved` 由 `calls::resolve_entry` 呼叫（呼叫方框架 224 位元組）；`closures::t2_enter_closure` 由 `continuation::t2_dispatch` 呼叫（160 位元組） | **4**：上述兩個，加上分別由 `calls::invoke_full`（112 位元組）和 `calls::direct_generic`（96 位元組）呼叫的 `calls::invoke_out` |

上游自己的機器碼測試只允許基線中的這兩個已知例外。經過最後一輪審核修復後重新建置的暫存樹，結果與候選版本相同：95 次 `jmp` 交接、同樣兩個誤匹配、同樣四條保留框架的路徑，最大框架為 224 位元組。

**候選版本新增的兩個呼叫。** 這項工作沒有變更 `threaded/`。然而在候選版本的最佳化建置中，`invoke_full` 和 `direct_generic` 對 `invoke_out` 由基線的跳轉變成了*呼叫*，儘管 `invoke_out` 自己的註解說明，把它放到行外正是為了讓這些慢路徑透過尾端呼叫到達。已變更 crate 的 thin LTO 在無人編輯的程式碼中作出了不同選擇。這正是機器碼檢查要捕捉的脆弱性，而且在實務上確實出現了。

## 上界

1. **指令之間的每次普通交接都是 `jmp`**，如上所示：連續指令執行不會保留框架。
2. **只有被呼叫的路徑會保留框架**（基線兩條，候選版本四條）。每條路徑隨後都會進入 Lisp 框架或呼叫原生程式碼。進入框架消耗一個 tick（`closures.rs`、`continuation.rs`、`calls.rs` 中的 `budget -= 1`），Windows 上原生呼叫也消耗一個 tick（來自 `primitives.rs` 和 `trace.rs` 的 `native_tick`）：`invoke_out` 最終進入 `invoke`，後者再進入二者之一。最大保留框架仍為 224 位元組。
3. **每 512 tick 輪詢都會回傳驅動器**，歸還所有保留框架。
4. 因此，兩次輪詢之間原生堆疊最多保留 512 ×（224 + 8）位元組，約 **116 KiB**。引擎啟動時至少剩有 256 KiB（否則 `entry.rs` 的 `execute_entry` 會使用新的 2 MiB 區段），低於 128 KiB 時可復原地拒絕（`depth_room`、`poll_resume`）：該上界可容納在內，並約剩 12 KiB；即使超過，結果也會是 Lisp 錯誤，而不是當機。

## 長時間工作負載

| 工作負載 | 基線 | 候選版本 |
| --- | --- | --- |
| `loops.py`：22 種操作（算術、`cons`、`car`、`gethash`、`puthash`、`aref`、lambda 的 `funcall`、`defun` 呼叫、`concat`、`format`、`goto-char`、`let`、`setcar`、`condition-case`、`apply`、`accept-process-output`……），各迴圈 1,500,000 次 | 22/22 | 22/22 |
| `leaf.py`：46 種呼叫（基本函式、別名、帶 advice 的函式、`string-match`、緩衝區編輯……），一個主體內 1,200 次 | 46/46 | 46/46 |
| 六種長工作負載期間，在編輯器視窗中按 `C-g`（緊密迴圈、呼叫、配置與回收、原生基本函式、重入 `eval`、深層形式） | 6/6 離開 | 6/6 離開 |

這些是原 Win64 缺陷僅在 release 建置中出現的復現；如果每次交接都為一條指令洩漏一個框架，它們就會因堆疊耗盡而失敗。

## 狀態：部分完成，以及如何補齊

在 Linux 上，上界由測試保證：上游的 [`threaded/dispatch_tests.rs`][dispatchtests] 在最佳化 `gate` 組態下，用 GNU `nm` 和 `objdump` 讀取自己的測試二進位機器碼；`every_dispatch_is_a_jump` 在暫存樹上通過，常數原生堆疊呼叫測試（`register_tests`）也通過。

在 Windows 上，第 1 點是編譯器的選擇，只是對這些程式讀取得到的結果，而不是語言保證：**Windows 上沒有測試持續約束它**。如果以後的編譯器把普通交接變成 `call`，一長串不含呼叫的形式就可能在下一個 tick 前耗盡堆疊。補救方法是把該測試移植到 Windows，像這裡的腳本一樣用 `dumpbin` 讀取 PE、用 `dbghelp` 解析名稱，使破壞第 1 點的建置在發行前失敗。

---

<small>更多見：[上游 `threaded/`](https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded) `a1abcc8d` · [上游 `dispatch_tests.rs`][dispatchtests] `a1abcc8d`</small>

[dispatchtests]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/dispatch_tests.rs
