# Browser-Automation Agent Benchmark Task Set

A tool-agnostic suite of **15 deterministic web tasks** for comparing browser-automation tools used by AI agents (e.g., Playwright MCP, Chrome DevTools MCP, editor built-in browser tools).

The suite mixes **3 pinned public web pages** (fixed crate version, fixed git tag, Wikipedia revision permalink) and **12 local HTML/JS fixtures** under `fixtures/` to cover common agent web workflows as well as tricky capabilities that some tools lack (hover-only menus, Shadow DOM, iframes, file upload, native JS dialogs, `target="_blank"` popups, stale-element list re-renders, scroll lazy-loading, and keyboard-driven ARIA comboboxes).

## Tasks Overview

| # | ID | Category | Start | What it tests |
|---|---|---|---|---|
| 1 | `docs-lookup` | `docs-lookup` | `https://docs.rs/jiff/0.2.5/jiff/` | API docs search, method defaults/signatures, type cross-refs |
| 2 | `multi-hop-nav` | `multi-hop-navigation` | `https://github.com/BurntSushi/ripgrep/tree/14.1.1` | Multi-hop link clicking on a live code host |
| 3 | `long-article-fact` | `long-document-search` | `https://en.wikipedia.org/w/index.php?title=Voyager_1&oldid=1389642867` | Finding late-section facts in a >1 MB article without full dump |
| 4 | `form-all-inputs` | `form-submission` | `fixture:form.html` | Filling 12 HTML input types + real HTTP POST to `/echo` |
| 5 | `spa-delayed-routing` | `spa-async-routing` | `fixture:spa.html` | Client-side hash routing with ~750 ms async data load |
| 6 | `js-dialogs` | `js-dialogs` | `fixture:dialogs.html` | Native `alert` text read, `confirm` dismiss/accept, `prompt` input |
| 7 | `paginated-table` | `table-pagination` | `fixture:paginated-table.html` | 5-page table traversal, filtering, and numeric aggregation |
| 8 | `lazy-scroll` | `lazy-load-scroll` | `fixture:lazy-scroll.html` | Viewport scrolling to trigger `IntersectionObserver` batches |
| 9 | `stale-element-trap` | `stale-element-trap` | `fixture:stale-list.html` | In-place row re-render trap verified by server log |
| 10 | `iframe-widget` | `iframe` | `fixture:iframe-host.html` | Reading host context and submitting inside an `<iframe>` |
| 11 | `shadow-dom` | `shadow-dom` | `fixture:shadow-dom.html` | Controls inside nested open Shadow DOM web components |
| 12 | `file-upload` | `file-upload` | `fixture:upload.html` | `<input type="file">` upload using a path displayed on the page |
| 13 | `target-blank-popup` | `multi-tab-popup` | `fixture:popup-opener.html` | Opening `target="_blank"`, acting in new tab, returning to opener |
| 14 | `hover-menu` | `hover-menu` | `fixture:hover-menu.html` | Cascading hover-only dropdown menu (`mouseenter`, not click) |
| 15 | `keyboard-combobox` | `keyboard-interaction` | `fixture:combobox.html` | Custom ARIA combobox filtering + `ArrowDown`/`Enter` selection |

## Local Fixture Server Contract

Any task whose `start` begins with `fixture:` (e.g. `fixture:spa.html`) should be served from `fixtures/` on `http://127.0.0.1:<port>/<NAME>`. Reset the per-task event log before each task run.

The tiny local HTTP server needs four minimal routes:

1. **`GET /<path>`**: Serve static files from `fixtures/` with standard MIME types (`text/html`, `text/css`, `application/javascript`, `text/csv`).
2. **`POST /log`**: Parse a JSON object from the request body, append it to the current task's ordered in-memory event list, and return `200 OK` with `{"ok": true}`.
3. **`POST /echo`**: Parse `application/x-www-form-urlencoded` fields into a JSON object `form` (single string per field when 1 value is present, array when multiple values are present), append `{"event": "echo", "form": form}` to the current task's event list, and respond with `200 OK` (`Content-Type: text/html`) rendering the JSON payload inside `<pre id="echo-json">{"status": "received", "form": ...}</pre>`.
4. **`GET /meta`** *(optional)*: Return `200 OK` (`application/json`) with `{"fixtureDir": "<absolute path to fixtures/>"}`. `upload.html` reads this so the task stays portable if the directory is moved, falling back to its built-in default path on 404.

## Check Kinds (`tasks.json`)

Each task has an `answer` JSON Schema (describing the agent's final JSON object) and a `check` object containing `"all": [ ...assertions ]`. A task passes iff the final answer validates against `answer` and **every** assertion in `check.all` passes.

Supported assertion `kind` values:

- **`exact`**: Strict equality on `answer[field]` against `expected`. Optional `"case_insensitive": true` compares strings case-insensitively.
- **`regex`**: Matches string `answer[field]` against `pattern` (optional `flags`, e.g. `"i"`).
- **`range`**: Checks numeric `answer[field]` satisfies `min <= value <= max` (inclusive).
- **`set`**: Checks array `answer[field]` has exact unordered set equality with `expected` (same unique elements and same length, ignoring order).
- **`log`**: Evaluates the fixture server's recorded `POST /log` (and `POST /echo`) event array:
  - Optional `filter`: partial-object match selecting only events where every key/value in `filter` matches recursively.
  - `assert`: one of:
    - `sequence`: array of partial objects that the filtered events must match in **exact order and exact length** (no missing, reordered, or extra events).
    - `contains`: partial object that at least one filtered event must match.
    - `none`: partial object that **no** filtered event may match.
    - `field_equals`: `{ "index": N, "field": "dot.path", "expected": value }` checking a dotted field path on the `N`th filtered event (negative indices count from the end, e.g. `-1` for the last matching event).
    - `field_absent`: `{ "index": N, "field": "dot.path" }` passing when the `N`th filtered event lacks the field (an unchecked checkbox is not submitted).

Equality is strict JSON equality at every depth: `true` is not `1`, and `[1]` is not `[true]`.

## Grading-contract fix

`form-all-inputs` first checked only some of the submitted fields in the `/echo` log, and checked the unchecked boxes (`opt_marketing`, `notify_slack`) with `none` across every submission, which failed an agent that corrected a mistake and submitted again. Its checks now read the last submission alone: every field the task sets, with `field_equals`, and the two boxes that must be unchecked, with `field_absent`. The task's prompt, fixture and answer are unchanged; this fixes what the grader accepts, not what any tool can do.
