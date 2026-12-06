# Benchmarks

Romacs release build `f97cd95b4503` (2026-12-06, compiled Lisp store) against
pinned, natively compiled GNU Emacs `32.0.50` (`45b0f769`, `.elc` and native
compilation) and `notmuch 0.40`.  Both engines use the same pinned
`tree-sitter-c` grammar (`3aa2995549d5`, ABI 14), private `HOME`/`XDG`/`TMPDIR`
directories, and pinned inputs.  Every figure is the median of 3 runs on a
quiet host (`load 0.3 -> 1.9`), with user-space instructions counted via
`perf stat -e instructions:u`; losses are included.

```sh
python3 -B crates/romacs-vm-gui/harness/perfbench/perfbench.py --romacs BINARY --romacs-profile release
python3 -B crates/romacs-vm-gui/harness/perfbench/perfbench.py --romacs BINARY --romacs-profile release --only mail
python3 -B crates/romacs-vm-gui/harness/perfbench/perfbench.py --romacs BINARY --romacs-profile release --only elb
python3 -B crates/romacs-vm-gui/harness/perfbench/perfbench.py --romacs BINARY --romacs-profile release --only headline
```

## AMD Ryzen 9 5950X (x86_64 Linux)

### Interactive Responsiveness & Session Operations (GUI)

Measured under headless `labwc` (1280×900).  "UI freeze" is the longest gap
between ticks of a 5 ms main-loop timer (a 60 Hz frame is 16.7 ms).  Every
interactive operation below keeps Romacs under a single frame (`<= 12.8 ms`).

| Workload | Romacs | GNU Emacs | Speedup (wall) | Instr (R/G) |
| --- | ---: | ---: | ---: | ---: |
| Type during `keep-lines` on 6.5 MB — UI freeze | **5.71 ms** | 3.80 s | **664×** | — |
| Type during `keep-lines` on 6.5 MB — total wall | **144 ms** | 3.75 s | **26×** | `0.04×` |
| Open 15 MB C header (`c-ts-mode`) — total wall | **12.9 ms** | 1.90 s | **147×** | `0.14×` |
| Open 15 MB C header (`c-ts-mode`) — UI freeze | **12.8 ms** | 1.84 s | **144×** | — |
| Fuzzy file-find 5,000 files (`romacs-complete` vs GNU `fido`) | **2.51 ms** | 88.2 ms | **35×** | `0.03×` |
| Open `xdisp.c` (40K lines, `c-ts-mode`) — UI freeze | **12.2 ms** | 401 ms | **33×** | — |
| Open `xdisp.c` (40K lines, `c-ts-mode`) — total wall | **23.0 ms** | 423 ms | **18×** | `0.48×` |
| Type a key in `xdisp.c` (`c-ts-mode`, GUI) | **1.04 ms** | 15.4 ms | **15×** | `0.29×` |
| `vc-print-root-log` (entire GNU Emacs history) — UI freeze | **8.79 ms** | 54.0 ms | **6.1×** | — |
| `vc-print-root-log` (entire GNU Emacs history) — total wall | **2.68 s** | 14.3 s | **5.3×** | `0.21×` |
| Jump `M->` and `M-<` in `xdisp.c` (`c-ts-mode`) | **1.02 ms** | 5.02 ms | **4.9×** | `0.10×` |
| Jump `goto-line` forward / back in `xdisp.c` (`c-ts-mode`) | **1.52 / 1.43 ms** | 6.34 / 5.50 ms | **4.2× / 3.8×** | `0.17× / 0.12×` |
| `M-x` (`fido-vertical` in both, per key) | **4.32 ms** | 15.6 ms | **3.6×** | `0.45×` |
| `C-x C-f` 5,000 files (`fido-vertical` in both, per key) | **34.5 ms** | 88.2 ms | **2.6×** | `0.35×` |
| Switch theme, first visit (wall / UI freeze) | **11.4 / 11.4 ms** | 26.6 / 25.5 ms | **2.3× / 2.2×** | `4.31×` |
| Switch theme, cycled (wall / UI freeze) | **3.27 / 3.21 ms** | 6.26 / 5.68 ms | **1.9× / 1.8×** | — |
| Scroll `C-v` in `subr.el` (`emacs-lisp-mode`) | **1.26 ms** | 2.28 ms | **1.8×** | `0.52×` |
| Scroll `C-v` in `xdisp.c` (`c-ts-mode`) | **1.19 ms** | 1.95 ms | **1.6×** | `0.68×` |
| Key `self-insert` in plain text | **751 µs** | 1.07 ms | **1.4×** | `0.20×` |
| Launch GUI to idle (`launch to first paint`: **281 ms**) | **311 ms** | 434 ms | **1.4×** | — |
| Key `C-n` in plain text¹ | 603 µs | **278 µs** | 0.46× | `0.23×` |
| Key `self-insert` in `subr.el` (`emacs-lisp-mode`)¹ | 1.16 ms | **496 µs** | 0.43× | `0.23×` |
| Key `C-f` in plain text¹ | 523 µs | **80.7 µs** | 0.15× | `0.17×` |

¹ Romacs executes **4–6× fewer CPU instructions** (`0.17×–0.23×`) on these
sub-millisecond keys; the ~0.5 ms wall floor comes from headless Wayland/llvmpipe
frame submission rather than CPU work.

### Large-File I/O & Bulk Operations (Batch)

| Workload | Romacs | GNU Emacs | Speedup (wall) | Instr (R/G) |
| --- | ---: | ---: | ---: | ---: |
| `undo flush-lines` 23.4 MB (20K Occur markers) | **329 ms** | 9.59 s | **29×** | `0.31×` |
| `undo keep-lines` 23.4 MB (20K Occur markers) | **409 ms** | 10.86 s | **27×** | `0.34×` |
| `keep-lines` 23.4 MB plain | **423 ms** | 5.22 s | **12×** | `0.07×` |
| First `M->` / first key at end of 8.13 MB Elisp | **60.9 / 60.5 ms** | 237 / 242 ms | **3.9× / 4.0×** | `0.23×` |
| `flush-lines` 23.4 MB (20K Occur markers) | **6.05 s** | 18.9 s | **3.1×** | `1.84×` |
| `keep-lines` 23.4 MB (20K Occur markers) | **9.03 s** | 26.5 s | **2.9×** | `0.65×` |
| Visit, edit, save 100 MB (peak RSS: 215 vs 153 MiB) | **118 ms** | 202 ms | **1.7×** | `0.20×` |
| Visit, edit, save 1 GB (peak RSS: 1.17 vs 0.99 GiB) | **1.37 s** | 1.90 s | **1.4×** | `0.17×` |
| `flush-lines` 23.4 MB plain | 323 ms | **137 ms** | 0.43× | `1.96×` |
| `undo keep-lines` 23.4 MB plain (no markers) | 387 ms | **48.4 ms** | 0.13× | `8.21×` |
| `undo flush-lines` 23.4 MB plain (no markers) | 312 ms | **34.1 ms** | 0.11× | `7.99×` |

### Syntax, Font-Lock, Search & Everyday Batch Commands

| Workload | Romacs | GNU Emacs | Speedup (wall) | Instr (R/G) |
| --- | ---: | ---: | ---: | ---: |
| `syntax-ppss` `xdisp.c` (`c-ts-mode`, 10 edits) | **594 µs** | 108 ms | **181×** | `0.004×` |
| `syntax-ppss` `fileio.c` (`c-ts-mode`, 10 edits) | **354 µs** | 19.0 ms | **54×** | `0.01×` |
| Uncompiled Lisp (`dolist 10` / named call / arithmetic)² | **85.4 / 7.7 / 7.8 ns** | 2.71 µs / 225 / 146 ns | **32× / 29× / 19×** | `0.03–0.04×` |
| `font-lock-ensure` `fileio.c` (vs GNU CC Mode reference) | **56.8 ms** | 858 ms | **15×** | `0.07×` |
| `syntax-ppss` `subr.el` (`emacs-lisp-mode`, 10 edits) | **11.0 ms** | 97.2 ms | **8.8×** | `0.09×` |
| `key in the middle` `fileio.c` (`c-ts-mode`, 20 keys) | **124 ms** | 410 ms | **3.3×** | `0.26×` |
| `key in the middle` `xdisp.c` (`c-ts-mode`, 20 keys) | **91.5 ms** | 270 ms | **3.0×** | `0.29×` |
| `font-lock-ensure` `fileio.c` (`c-ts-mode`) | **56.0 ms** | 162 ms | **2.9×** | `0.31×` |
| `font-lock-ensure` `xdisp.c` (`c-ts-mode`) | **303 ms** | 831 ms | **2.7×** | `0.33×` |
| `scan-lists` `xdisp.c` (`c-ts-mode`, 500×) | **43.3 ms** | 102 ms | **2.4×** | `0.44×` |
| `dired` 5,000 files | **64.5 ms** | 106 ms | **1.6×** | `0.46×` |
| `font-lock-ensure` `subr.el` (`emacs-lisp-mode`) | **86.6 ms** | 122 ms | **1.4×** | `0.54×` |
| `forward-comment` `subr.el` (`emacs-lisp-mode`, 1000×) | **20.5 ms** | 28.7 ms | **1.4×** | `0.67×` |
| `scan-lists` `subr.el` (`emacs-lisp-mode`, 500×) | **5.00 ms** | 6.74 ms | **1.3×** | `0.53×` |
| `occur` over `xdisp.c` | **15.3 ms** | 18.9 ms | **1.2×** | `0.57×` |
| `project-find-regexp` over repository | **331 ms** | 395 ms | **1.2×** | `0.76×` |
| `describe-function` `find-file` | **41.7 ms** | 45.7 ms | **1.1×** | `0.78×` |
| `shell-command-to-string` (20 runs) | 27.0 ms | **24.8 ms** | 0.92× | `1.09×` |
| `font-lock-ensure` `ORG-NEWS` | 155 ms | **114 ms** | 0.73× | `1.01×` |
| `startup -Q --batch` (process to exit) | 90.6 ms | **62.1 ms** | 0.69× | `0.87×` |
| `forward-comment` `fileio.c` (`c-ts-mode`, 1000×) | 22.9 ms | **13.8 ms** | 0.60× | `1.60×` |
| `forward-comment` `xdisp.c` (`c-ts-mode`, 1000×) | 36.1 ms | **15.6 ms** | 0.43× | `2.09×` |

² GNU interprets uncompiled `.el` files; Romacs compiles them on load into its
compiled store.

### Mail (`romacs-mail` vs `notmuch 0.40` & GNU `smtpmail`)

Synthetic deterministic 5,000-message / 1,000-thread RFC 5322 Maildir (exact
count, ordered `(subject, total)`, per-`Message-ID` body, and tag-mutation
parity verified across both engines).  SMTP send measures UI-thread block time
against a deterministic local loopback `127.0.0.1` server with a 50 ms delay.

| Workload | Romacs (`romacs-mail`) | Reference (`notmuch` / `smtpmail`) | Speedup (wall) | Instr (R/Ref) |
| --- | ---: | ---: | ---: | ---: |
| SMTP send UI block (async spool vs blocking `smtpmail`) | **1.16 ms** | 134 ms | **116×** | `0.01×` |
| Cold index 5,000 msgs (DB: **4.24 MiB** vs 12.27 MiB) | **175 ms** | 1.43 s | **8.1×** | `0.11×` |
| `count tag:inbox` | **10.2 ms** | 37.5 ms | **3.7×** | `0.003×` |
| `tag -inbox +archived` (1 thread) | **9.30 ms** | 34.4 ms | **3.7×** | `0.06×` |
| `search tag:inbox` (top 50 threads) | **10.7 ms** | 15.7 ms | **1.5×** | `0.08×` |
| `search` common FTS token (~20% corpus) | **11.4 ms** | 16.2 ms | **1.4×** | `0.07×` |
| `show` 5-message thread (full bodies) | **9.52 ms** | 12.9 ms | **1.4×** | `0.06×` |
| Incremental index (+100 new messages) | **50.0 ms** | 66.4 ms | **1.3×** | `0.43×` |
| `search` rare FTS token (3 threads) | **10.5 ms** | 12.2 ms | **1.2×** | `0.15×` |

*(The CLI `romacs-mail` commands above include process spawn; in live UI use,
`romacs-mail.el` speaks over a persistent Unix socket + read-only SQLite WAL
with sub-millisecond query latency.)*

### Pure-Lisp Compute: GNU ELPA `elisp-benchmarks 1.16`

Romacs's bytecode VM (compiled store, no JIT yet) against GNU `.elc` bytecode
and GNU native compilation (`libgccjit`).  20 of 22 members ran on both
engines (`elb-bytecomp` skipped for missing `read-positioning-symbols`;
`elb-scroll` skipped for missing `elb-scroll-entry`).

| Member | Romacs | GNU `.elc` | GNU native | R / `.elc` wall (instr) | R / native wall |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Geometric mean (20 members)** | 1.96 s | **1.81 s** | — | 1.08× (**0.92×** instr) | — |
| **Median ratio (20 members)** | — | — | — | 1.05× (**0.80×** instr) | 2.88× |
| `fibn-named-let` | **1.07 s** | 1.79 s | 856 ms | **0.60×** (`0.46×`) | 1.25× |
| `fibn` | **861 ms** | 1.42 s | 11.4 µs | **0.61×** (`0.41×`) | 75,231× |
| `bubble-no-cons` | **4.07 s** | 5.83 s | 593 ms | **0.70×** (`0.57×`) | 6.86× |
| `fibn-rec` | **1.44 s** | 1.91 s | 11.4 µs | **0.75×** (`0.69×`) | 125,397× |
| `fibn-tc` | **1.25 s** | 1.64 s | 2.49 ms | **0.77×** (`0.64×`) | 504× |
| `inclist-type-hints` | **5.80 s** | 7.50 s | 418 ms | **0.77×** (`0.69×`) | 13.9× |
| `inclist` | **5.74 s** | 7.19 s | 616 ms | **0.80×** (`0.69×`) | 9.33× |
| `flet` | **3.59 s** | 4.02 s | 969 ms | **0.89×** (`0.70×`) | 3.71× |
| `bubble` | **2.15 s** | 2.33 s | 660 ms | **0.92×** (`0.86×`) | 3.26× |
| `listlen-tc` | 1.60 s | **1.57 s** | 83.3 ms | 1.02× (`0.75×`) | 19.2× |
| `pcase` | 4.15 s | **3.84 s** | 1.66 s | 1.08× (`1.11×`) | 2.51× |
| `nbody` | 2.44 s | **2.14 s** | 1.24 s | 1.14× (`1.40×`) | 1.97× |
| `font-lock` | 487 ms | **414 ms** | 409 ms | 1.18× (`0.93×`) | 1.19× |
| `eieio` | 904 ms | **761 ms** | 749 ms | 1.19× (`1.19×`) | 1.21× |
| `map-closure` | 3.98 s | **3.31 s** | 3.01 s | 1.20× (`0.73×`) | 1.32× |
| `smie` | 1.26 s | **896 ms** | 885 ms | 1.41× (`1.03×`) | 1.43× |
| `pack-unpack` | 326 ms | **210 ms** | 208 ms | 1.55× (`1.49×`) | 1.57× |
| `dhrystone` | 3.61 s | **2.20 s** | 1.51 s | 1.64× (`1.25×`) | 2.40× |
| `pidigits` | 7.52 s | **3.11 s** | 3.05 s | 2.42× (`3.40×`) | 2.46× |
| `pack-unpack-old` | 1.21 s | **367 ms** | 370 ms | 3.31× (`2.28×`) | 3.28× |

---

## ThinkPad X220 (Intel Core i5-2520M, 2011)

Same release build `f97cd95b4503` and pinned GNU Emacs `32.0.50` (`45b0f769`,
native-comp) on a 15-year-old 2-core / 4-thread laptop (15 GiB RAM, encrypted
btrfs).  Even on 2011 mobile hardware, `keep-lines` UI freeze drops from
**11.6 s to 10.3 ms (1,120×)** — still under one 60 Hz frame.

### Interactive Responsiveness & Session Operations (GUI)

| Workload | Romacs | GNU Emacs | Speedup (wall) | Instr (R/G) |
| --- | ---: | ---: | ---: | ---: |
| Type during `keep-lines` on 6.5 MB — UI freeze | **10.3 ms** | 11.6 s | **1,120×** | — |
| Type during `keep-lines` on 6.5 MB — total wall | **817 ms** | 11.4 s | **14×** | `0.05×` |
| Open 15 MB C header (`c-ts-mode`) — total wall | **40.0 ms** | 5.47 s | **137×** | `0.14×` |
| Open 15 MB C header (`c-ts-mode`) — UI freeze | **39.5 ms** | 5.35 s | **136×** | — |
| Open `xdisp.c` (40K lines, `c-ts-mode`) — UI freeze | **34.1 ms** | 1.02 s | **30×** | — |
| Fuzzy file-find 5,000 files (`romacs-complete` vs GNU `fido`) | **7.57 ms** | 210 ms | **28×** | `0.01×` |
| Type a key in `xdisp.c` (`c-ts-mode`, GUI) | **2.43 ms** | 46.4 ms | **19×** | `0.27×` |
| Open `xdisp.c` (40K lines, `c-ts-mode`) — total wall | **60.7 ms** | 1.07 s | **18×** | `0.31×` |
| Jump `goto-line` back / forward in `xdisp.c` (`c-ts-mode`) | **4.28 / 4.95 ms** | 39.6 / 16.2 ms | **9.2× / 3.3×** | `0.03× / 0.09×` |
| Jump `M->` and `M-<` in `xdisp.c` (`c-ts-mode`) | **2.38 ms** | 14.3 ms | **6.0×** | — |
| Key `self-insert` in plain text | **1.95 ms** | 7.09 ms | **3.6×** | `0.06×` |
| `vc-print-root-log` (entire GNU Emacs history) — wall / UI freeze | **8.62 s / 36.1 ms** | 30.3 s / 121 ms | **3.5× / 3.4×** | `0.20×` |
| Scroll `C-v` in `subr.el` / `xdisp.c` | **3.79 / 4.47 ms** | 11.2 / 12.6 ms | **3.0× / 2.8×** | `0.39× / 0.56×` |
| `M-x` (`fido-vertical` in both, per key) | **15.6 ms** | 40.0 ms | **2.6×** | `0.35×` |
| `C-x C-f` 5,000 files (`fido-vertical` in both, per key) | **102 ms** | 210 ms | **2.1×** | `0.34×` |
| Launch GUI to idle (`launch to first paint`: **532 ms**) | **597 ms** | 869 ms | **1.5×** | `0.75×` |
| Switch theme, first visit (wall / UI freeze) | **40.2 / 39.7 ms** | 54.4 / 51.0 ms | **1.4× / 1.3×** | `10.5×` |
| Key `C-n` in plain text | 1.43 ms | **1.17 ms** | 0.82× | `0.01×` |
| Switch theme, cycled (wall / UI freeze) | 10.5 / 10.2 ms | **7.54 / 5.76 ms** | 0.72× / 0.57× | — |
| Key `self-insert` in `subr.el` (`emacs-lisp-mode`) | 3.18 ms | **1.76 ms** | 0.55× | `0.01×` |
| Key `C-f` in plain text | 1.26 ms | **287 µs** | 0.23× | — |

### Large-File I/O, Bulk & Batch Operations

| Workload | Romacs | GNU Emacs | Speedup (wall) | Instr (R/G) |
| --- | ---: | ---: | ---: | ---: |
| `syntax-ppss` `xdisp.c` (`c-ts-mode`, 10 edits) | **1.48 ms** | 257 ms | **173×** | `0.004×` |
| `undo keep-lines` 23.4 MB (20K Occur markers) | **946 ms** | timeout (>45 s) | **>48×** | — |
| `syntax-ppss` `fileio.c` (`c-ts-mode`, 10 edits) | **1.00 ms** | 46.3 ms | **46×** | `0.01×` |
| `undo flush-lines` 23.4 MB (20K Occur markers) | **753 ms** | 12.6 s | **17×** | `0.31×` |
| `keep-lines` 23.4 MB plain | **1.14 s** | 13.4 s | **12×** | `0.07×` |
| `syntax-ppss` `subr.el` (`emacs-lisp-mode`, 10 edits) | **30.1 ms** | 227 ms | **7.5×** | `0.09×` |
| First `M->` / first key at end of 8.13 MB Elisp | **152 / 153 ms** | 542 / 562 ms | **3.6× / 3.7×** | `0.23×` |
| `font-lock-ensure` `xdisp.c` (`c-ts-mode`) | **755 ms** | 2.01 s | **2.7×** | `0.33×` |
| `keep-lines` / `flush-lines` 23.4 MB (20K Occur markers) | **19.3 / 13.1 s** | 42.0 / 27.0 s | **2.2× / 2.1×** | `0.65× / 1.84×` |
| Visit, edit, save 100 MB (peak RSS: 235 vs 154 MiB) | **483 ms** | 686 ms | **1.4×** | `0.24×` |
| Visit, edit, save 1 GB³ (peak RSS: 1.30 vs 0.99 GiB, 0 swap-out) | **4.65 s** | 6.44 s | **1.4×** | `0.18×` |
| `dired` 5,000 files | **144 ms** | 199 ms | **1.4×** | `0.46×` |
| `occur` `xdisp.c` / `project-find-regexp` repo | **39.3 / 741 ms** | 46.7 / 804 ms | **1.2× / 1.1×** | `0.59× / 0.79×` |
| `startup -Q --batch` (process to exit) | 171 ms | **114 ms** | 0.67× | `0.95×` |
| `font-lock-ensure` `ORG-NEWS` | 445 ms | **256 ms** | 0.58× | `1.02×` |
| `flush-lines` 23.4 MB plain | 862 ms | **320 ms** | 0.37× | `1.96×` |
| `undo keep-lines` / `flush-lines` 23.4 MB plain (no markers) | 896 / 727 ms | **92.6 / 71.9 ms** | 0.10× / 0.10× | `8.20× / 7.97×` |

³ Raw 3-run median (its own 6 × 1 GB encrypted-btrfs writeback pushed 1-min loadavg to 4.1 over the harness's 4.0 quiet-host threshold).

### Mail & `elisp-benchmarks 1.16` (X220)

| Workload | Romacs | Reference | Speedup (wall) | Instr (R/Ref) |
| --- | ---: | ---: | ---: | ---: |
| Mail SMTP send UI block (vs blocking `smtpmail`) | **2.12 ms** | 185 ms | **87×** | `0.01×` |
| Mail cold index 5,000 msgs (DB: **4.24** vs 12.27 MiB) | **295 ms** | 2.96 s | **10×** | `0.10×` |
| Mail `count` / `tag` / `search` / `show` (vs `notmuch 0.40`) | **17.4–22.7 ms** | 26.3–82.3 ms | **1.5–4.2×** | `0.003–0.15×` |
| Mail incremental index (+100 messages) | **66.1 ms** | 110 ms | **1.7×** | `0.39×` |
| `elisp-benchmarks` (20 members, median vs GNU `.elc` / native) | — | — | **1.01×** / 0.32× | **`0.80×`** (`.elc`) |
| `elisp-benchmarks` (20 members, geomean vs GNU `.elc`) | 4.21 s | **3.76 s** | 0.89× | **`0.92×`** |
