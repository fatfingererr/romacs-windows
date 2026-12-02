# Benchmarks

Against pinned, natively compiled GNU Emacs `32.0.50` (`45b0f769`).  Median of
3 runs in private `HOME` directories; losses included.

```sh
python3 -B crates/romacs-vm-gui/harness/perfbench/perfbench.py --romacs BINARY
```

## ThinkPad X220 (Intel Core i5-2520M)

Build `84b42189` (2026-12-02, quiet host, load `0.0 -> 1.0`).

| Workload | Romacs | GNU Emacs | Speedup |
| --- | ---: | ---: | ---: |
| Type during `keep-lines` on 6.5 MB — UI freeze | **8.12 ms** | 11.0 s | **1,357×** |
| Type during `keep-lines` on 6.5 MB — worst key | **37.7 ms** | 11.0 s (10.9 s p99) | **292×** |
| Syntax parse `xdisp.c` (40K lines, 1.3 MB, `c-ts-mode`, 10×) | **1.63 ms** | 256 ms | **157×** |
| Syntax parse Linux `dml2_core_dcn4_calcs.c` (719 KB, 10×) | **1.98 ms** | 168 ms | **85×** |
| Syntax parse Linux `lpfc_sli.c` (685 KB, 10×) | **2.27 ms** | 145 ms | **64×** |
| Syntax parse Linux `dcn_3_2_0_sh_mask.h` (23 MB, 1×) | **8.88 ms** | 480 ms | **54×** |
| `keep-lines` on 6.5 MB (total, while typing) | **248 ms** | 11.0 s | **44×** |
| Syntax parse Linux `kernel/sched/fair.c` (365 KB, 10×) | **1.71 ms** | 75.7 ms | **44×** |
| Syntax parse `fileio.c` after edits (`c-ts-mode`, 10×) | **1.15 ms** | 46.4 ms | **40×** |
| Open 15 MB C header — UI freeze (`c-ts-mode`) | **139 ms** | 5.26 s | **38×** |
| Fuzzy file-find across 5,000 files (`romacs-complete` vs GNU `fido`) | **6.98 ms** | 171 ms | **24×** |
| Type a key in `xdisp.c` (`c-ts-mode`, GUI) | **2.5 ms** | 42.8 ms | **17×** |
| Syntax parse `xdisp.c` (`c-mode`, 10×) | **25.7 ms** | 267 ms | **10×** |
| Open `xdisp.c` — UI freeze (`c-ts-mode`) | **109 ms** | 1.02 s | **9.4×** |
| Syntax parse `subr.el` (`emacs-lisp-mode`, 10×) | **32.2 ms** | 227 ms | **7.1×** |
| Fontify `fileio.c` (`c-ts-mode`) | **142 ms** | 400 ms | **2.8×** |
| Fontify `xdisp.c` (`c-ts-mode`) | **749 ms** | 2.01 s | **2.7×** |
| Open 15 MB C header (`c-ts-mode`) | **2.59 s** | 5.39 s | **2.1×** |
| Open `xdisp.c` (`c-ts-mode`) | **580 ms** | 1.07 s | **1.8×** |
| `scan-lists` `xdisp.c` (`c-ts-mode`, 500×) | **145 ms** | 240 ms | **1.7×** |
| `C-x C-f` 5,000 files (`fido-vertical` in both, per key) | **115 ms** | 171 ms | **1.5×** |
| `forward-comment` `subr.el` (1000×) | **52.3 ms** | 67.8 ms | **1.3×** |
| Fontify `subr.el` (`emacs-lisp-mode`) | 317 ms | **295 ms** | 0.9× |
| Fontify `fileio.c` (`c-mode`) | 3.79 s | **2.16 s** | 0.6× |
| `forward-comment` `xdisp.c` (`c-ts-mode`, 1000×) | 117 ms | **36.4 ms** | 0.3× |

## Modern desktop (AMD Ryzen 9 5950X)

### Key-to-presented-ink at 240 Hz (sentence typing, p50 / p99)

Measured 2026-12-01 on quiet host (load `0.68 -> 0.90`, headless 240 Hz Wayland
compositor, 132 ink-joined keys per mode).

| Mode | Romacs (p50 / p99) | GNU Emacs (p50 / p99) | Zed 1.28 (p50 / p99) |
| --- | ---: | ---: | ---: |
| Org | **3.62 / 5.66 ms** | 3.61 / 22.85 ms | — |
| Python | 3.45 / **6.15 ms** | **3.31** / 13.27 ms | 5.93 / 8.41 ms |
| Emacs Lisp | 3.70 / **6.09 ms** | **3.17** / 11.72 ms | — |
| C (`c-ts-mode`) | 3.45 / 5.95 ms | **3.40 / 5.72 ms** | 5.90 / 8.64 ms |
| Markdown | **3.90 / 5.93 ms** | — | 7.09 / 10.41 ms |
| Rust | **4.10** / 11.58 ms | **3.60** / 15.35 ms | 5.95 / **8.47 ms** |
| C (`c-mode`) | **5.74 / 13.59 ms** | 5.86 / 21.20 ms | — |

### Standing suite

Build `c4f4cebe` (2026-11-14, full standing suite).

| Workload | Romacs | GNU Emacs | Speedup |
| --- | ---: | ---: | ---: |
| Fuzzy file-find across 5,000 files (`romacs-complete` vs GNU `fido`) | **3.63 ms** | 73.1 ms | **20×** |
| Uncompiled Lisp (`dolist 10`) | **158 ns** | 2.73 µs | **17×** |
| Uncompiled Lisp (named call) | **13.4 ns** | 228 ns | **17×** |
| Open 15 MB C header — UI freeze (`c-ts-mode`) | **129 ms** | 1.88 s | **15×** |
| Open `xdisp.c` — UI freeze (`c-ts-mode`) | **43.7 ms** | 407 ms | **9.3×** |
| `vc-print-root-log` (183,254 commits) | **3.0 s** | 14.7 s | **4.9×** |
| Open `xdisp.c` (`c-ts-mode`) | **218 ms** | 436 ms | **2.0×** |
| `M-x` (`fido-vertical`, per key) | **8.35 ms** | 15.9 ms | **1.9×** |
| Open 15 MB C header (`c-ts-mode`) | **1.07 s** | 1.96 s | **1.8×** |
| Switch theme, first visit | **18.7 ms** | 30.2 ms | **1.6×** |
| Launch GUI to idle | **326 ms** | 421 ms | **1.3×** |
| `C-x C-f` 5,000 files (`fido-vertical` in both, per key) | **70.3 ms** | 73.1 ms | **1.0×** |
| `occur` on `xdisp.c` | 32.1 ms | **20.6 ms** | 0.6× |
| `dired` 5,000 files | 210 ms | **110 ms** | 0.5× |
| `elisp-benchmarks` (`smie` / `eieio` / `pack-unpack`) | 3.18 s / 2.98 s / 880 ms | **896 ms / 779 ms / 212 ms** | 0.2–0.3× |
