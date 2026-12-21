# 計數與成長設計

這項設計讓**計數**決定形式可以巢狀多深，再讓**原生堆疊隨計數成長**，在空間不足時使用堆積記憶體。它不新增套件、`unsafe`、執行緒或直譯器：成長由讀取器原本就使用的 `stacker` 完成。以下程式碼引自候選樹 `5f4b9915`（下游，尚未發布）；上游檔案連結指向 v0.3.0。

## 權衡過的方案

| 方案 | 優點 | 缺點 | 用於 |
| --- | --- | --- | --- |
| A. 更大的堆疊（執行緒大小、`/STACK`、更多區段） | 無需改程式碼 | 只改變限制出現的位置，不改變決定限制的機制；編輯器已有 64 MiB，仍與命令列不同 | 無 |
| B. 顯式遍歷堆疊 | 深度消耗堆積而非堆疊 | 資料物件轉換需要逐層保留反引號層級、引用身分與拼寫決策，約需 150 行狀態機才能得到相同結果；顯式堆疊編譯器則要重新設計 `compile.rs` 和 `node/` | **寬度**（節點路徑原本就有迴圈）與**釋放** |
| C. VM 框架與延續 | 已是 Lisp 呼叫 Lisp 的方式 | 編譯器與轉換器不是 Lisp | Lisp 呼叫，不變 |
| D. 結構上有界的分派 | 上界不依賴程式碼產生 | | 保留備用；機器碼顯示這些建置並不需要 |
| **計數加保證成長** | 由常數決定；記憶體 = 深度 × 框架，並受常數約束 | 病態形式需要堆疊區段（開發建置達到限制時約有 96 MiB 框架） | **形式深度**，用於轉換與編譯 |

## 計數

```rust
// eval_depth.rs
pub(crate) const NESTING_LIMIT: usize = 16_384;
pub(crate) const NESTING_EXCEEDED: &str = "source nesting limit exceeded";

thread_local! {
    /// The compile steps open on this thread: a compile begun inside another
    /// (a macro's expander compiling) counts on from it, as its frames sit
    /// on the same stack.
    static COMPILE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One open compile step: the count it took is given back when it drops,
/// unwinding too.
pub(crate) struct Step(usize);
impl Drop for Step {
    fn drop(&mut self) { COMPILE_STEPS.set(self.0); }
}

pub(crate) fn compile_step_open() -> Result<Step> {
    let open = COMPILE_STEPS.get();
    if open >= NESTING_LIMIT {
        return Err(NESTING_EXCEEDED.into());
    }
    COMPILE_STEPS.set(open + 1);
    Ok(Step(open))
}
```

- **按執行緒計數**，因為堆疊也按執行緒劃分；在另一個編譯內部開始的編譯（會編譯的 Lisp 巨集展開器）接續其計數，因為它們的框架位於同一堆疊上。
- **由保護物件恢復**，因此每次離開（錯誤、穿過編譯器的 `throw`、Rust panic）都會歸還計數。被拒絕的步驟不改變計數。
- **每步一次比較和兩次執行緒區域存取**，這是熱路徑上唯一的額外成本。

資料物件轉換使用自己的 `depth` 引數（正在轉換的層級）計數，並在上游原本檢查堆疊的位置，以同一個常數拒絕（[`reader/mod.rs`][readermod] `datum_form`）：

```rust
// GNU's eval has no nesting limit of its own, only the C stack: a
// macro's expansion may nest deeper than any source does, so the
// limit is the compiler's, the same on every stack, not the reader's.
if depth >= crate::eval_depth::NESTING_LIMIT {
    return Err("source nesting limit exceeded".into());
}
```

## 堆疊隨計數成長

每個編譯步驟在至少剩有 512 KiB 預留區時原地執行，否則在新的 2 MiB 區段上執行：

```rust
// compile.rs
pub(crate) fn expr(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
    let _step = eval_depth::compile_step_open()?;
    if eval_depth::compile_room() { self.expr_inner(b, f) } else { self.expr_stepped(b, f) }
}

// eval_depth.rs
const COMPILE_RED_ZONE: usize = 512 * 1024;
const COMPILE_SEGMENT: usize = 2 * 1024 * 1024;

pub(super) fn compile_room() -> bool {
    stacker::remaining_stack().is_some_and(|room| room >= COMPILE_RED_ZONE)
}

#[cold]
#[inline(never)]
pub(super) fn compile_step<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    if stacker::remaining_stack().is_none() {
        return Err(COMPILE_EXHAUSTED.into()); // only where the stack bound is unknown
    }
    stacker::grow(COMPILE_SEGMENT, run)
}
```

節點路徑（`Vm::expr_value`）以相同方式開啟步驟。轉換在**每一層**使用讀取器的預留區與區段進行成長（`grown_datum_form` 中的 `stacker::maybe_grow`）；上游原本只成長到 256 層，之後便由堆疊剩餘空間決定。不計數的形式遍歷（複製、字面量、反引號遍歷）使用較輕量的輔助函式：

```rust
const TREE_RED_ZONE: usize = 128 * 1024;
pub(crate) fn grown<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(TREE_RED_ZONE, COMPILE_SEGMENT, run)
}
```

計數為深度設定上界，也為區段設定上界；區段會隨遍歷回傳而釋放。成長不會進入 Lisp，也不會觸發回收。在 Windows 上，區段是 fiber 的堆疊，Windows 會整體認可。

**為什麼每一步都探測，而不像 Neomacs 每十六步探測一次**：一次探測只是讀取堆疊指標和執行緒堆疊限制，成本低於一個步驟；每步探測也不需要自適應預留量來覆蓋兩次取樣之間的堆疊消耗，而 Neomacs 的開發建置正是在這裡失敗。

## 由迴圈編譯寬度

在節點路徑（原地編譯資料物件）上，上游原本就透過迴圈編譯 `and`、`or` 和 `cond`（[`node/control.rs`][control]：`short_circuit`、`expr_cond`）。在 `Form` 路徑上，它們會經過 `expand` 的重寫（[`expand/flow.rs`][flow]），把 N 個子句變成 N 層巢狀 `if`，並在每層複製剩餘引數。候選版本把 `Form` 路徑也導向同樣的迴圈：

```rust
// compile.rs, called first in expr_unexpanded
fn expr_wide(&mut self, b: &mut Builder, f: &Form) -> Option<Result<usize>> {
    let Form::List(items) = f else { return None };
    let Some((Form::Sym(head), args)) = items.split_first() else { return None };
    if !matches!(head.as_str(), "and" | "or" | "cond") {
        return None;
    }
    let nodes = node::form_nodes(args);
    match (head == "cond").then(|| nodes.iter().position(|&clause| self.node_items(clause).is_err())) {
        Some(Some(cut)) => self.expr_cond_cut(b, items, cut),
        _ => Some(self.datum_rewrite(b, Node::F(f), head, &nodes)),
    }
}
```

**不是正規列表的 `cond` 子句。** GNU 的 `Fcond` 只有在*到達*非列表子句時才發出 `(wrong-type-argument listp CLAUSE)`，而點對子句 `(TEST . X)` 按其列表部分執行（`(TEST . X)` 為 nil，`(TEST B . X)` 為主體）。上游的 `flow::cond` 重現了這一行為。迴圈只接受正規列表子句，因此 `expr_cond_cut` 會在第一個其他子句處切開 `cond`：

| 形式 | 編譯為 |
| --- | --- |
| `(cond C0 … Ck-1 BAD Ck+1 …)`，k > 0 | `(cond C0 … Ck-1 (t (cond BAD Ck+1 …)))`，前 k 個子句由迴圈處理 |
| `(cond BAD C1 …)` | `(cond BAD (t (cond C1 …)))`，經由上游未變更的 `flow::cond`，對 `BAD` 發出訊號或加以執行 |
| `(cond BAD)` | 與之前一樣使用上游重寫 |

每個內層 `cond` 又會在自己的下一個異常子句處切開，因此 `cond` 的巢狀層數取決於非列表子句數量，而不是寬度。結果和求值順序與 GNU 相同；探測檢查 `(cond (t 1) 5)` → 1（未到達的異常子句）、`(cond (t . x))` → nil、`(cond (t 3 . x))` → 3、切點後的單測試子句，以及在中間和開頭含點對或非列表子句的 200,000 子句形式。上游的 `flow::cond` 和 `and_or` 保持不變。

## 所有形式都透過迴圈釋放

`Form` 的巢狀深度與資料物件相同，現在即使在 256 KiB 執行緒上也可能達到 16,384 層。Rust 的釋放膠水原本每層遞迴一次。`Drop for Form`（候選版本的 [`repr.rs`][repr]）透過迴圈釋放，對不含巢狀列表的形式不配置任何記憶體：

```rust
impl Drop for Form {
    fn drop(&mut self) {
        let nested = match self {
            Self::List(items) | Self::Vector(items) => items.iter().any(|f| !f.is_leaf()),
            Self::Dotted(items, tail) => !tail.is_leaf() || items.iter().any(|f| !f.is_leaf()),
            _ => false,
        };
        if !nested {
            return;
        }
        let mut pending = Vec::new();
        self.take_children(&mut pending);
        while let Some(mut form) = pending.pop() {
            form.take_children(&mut pending);
        }
    }
}
```

帶 `Drop` 的型別不能透過移動來解構，因此九處原本透過移出所有權拆解形式的程式碼，現在改為借用形式，再用 `take_items` 和 `take_tail` 取出各部分。編譯器原本只用於自身形式的迴圈 `Form::discard` 已移除。

## 其他形式遍歷

| 遍歷 | 變更 |
| --- | --- |
| 反引號展開（`expand.rs`、`Walk::process`） | 在成長的堆疊上逐層處理 |
| 原始碼快取的 `contains_identity`、`collect_symbols` | 保留上游遞迴，每層成長 |
| 原始碼快取的結構鍵（`form_stamp`，經由 `serde_json`） | 深度超過 256 層的形式不產生鍵（`stamp_depth`），因此不快取；產生鍵時按形式深度配置堆疊空間：64 KiB 加每層 8 KiB，使淺形式原地產生戳記，256 層形式在新區段上產生 |
| 窗格標題的 `humanise_mode_name` | 逐層成長 |
| 函式編解碼器與凍結程式碼 | 不變：它們只會看到 lambda 列表，其元素已檢查為符號 |

## 移除了什麼，保留了什麼

| 移除 | 不再需要的原因 |
| --- | --- |
| 下游編譯額度（`COMPILE_STACK`、`COMPILE_SEGMENTS`、`Allowance`）：從編譯起點向下最多 9 MiB 的區段，之後按剩餘空間拒絕 | 計數已為區段設定上界 |
| 轉換的 256 層成長上限及 `native_stack_room` 拒絕 | 由計數決定，每層成長 |
| `Form::discard` | 所有形式都透過迴圈釋放 |

| 保留 | 原因 |
| --- | --- |
| 讀取器 256 與印出器 100 | 上游的策略限制，在所有環境中一致 |
| `NATIVE_STACK_HEADROOM`、引擎原生堆疊底線、"native stack exhausted while compiling Lisp" | 緊急保護：用於堆疊邊界未知處，或作為防護 |
| 最上層展開計數器（128）及其空間檢查 | 上游原有機制 |
| Windows 每 512 tick 輪詢回傳 | 分派上界（[Windows 最佳化建置的指令分派](/zh-tw/porting/lisp-depth/optimized-dispatch)） |

## 回收器

沒有新增的 Lisp 值保存在回收器可能遺漏的位置。步驟計數是 `usize`。轉換接收 `&self`，不配置 Lisp 物件，也不執行 Lisp，因此內部不可能發生回收；它建立的 `FormObject` 與之前一樣是有根控制代碼。編譯在建構器保留未加根常數期間會暫停回收，因此編譯內部完全不會執行回收；請求回收的 Lisp 巨集展開器會被拒絕。區段屬於原生堆疊，Romacs 的精確回收器從不掃描它，與求值器自身堆疊完全相同。沒有移動任何 `REENTRY` 呼叫。

## 錯誤與展開清理

拒絕表現為 `Err`，像上游的拒絕一樣逐層回傳；每個 `Step` 在釋放時恢復計數，包括 panic。半轉換的形式透過迴圈釋放。編譯器現有錯誤路徑（截斷失敗形式的程式碼、展開失敗）保持不變。捕捉拒絕後不會留下狀態：下一次編譯從零開始。

## 對應 commit

| Commit（未簽章、未發布） | 檔案數 | 主題 |
| --- | --- | --- |
| `bf7934c2e1eafff8eed6e1e4bf397af912460a86` | 8 | repr: Drop a form by a loop, whatever its depth |
| `0d89782531023ec494d94e117a880b7c0dc01789` | 共 17 | compile: Hold nesting to a count, the same on every stack |

---

<small>更多見：[上游 `eval_depth.rs`][evaldepth] `a1abcc8d` · [上游 `compile.rs`][compile] `a1abcc8d` · [`stacker`](https://crates.io/crates/stacker)</small>

[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
