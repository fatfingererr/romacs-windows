# 第 3 课：搬走计算，还是停止原地等待？

Worker VM 与 parked turn 都能改善响应能力，但解决的是不同瓶颈。

> Worker 改变**谁来计算**；parking 改变**等待时主 VM 是否必须留在原地**。

## 1. 先找出时间花在哪里

### CPU 密集型工作

```text
主 VM：计算计算计算……
```

例如分析大型冻结输入、搜索大型文本快照或转换数据。如果任务纯粹且可隔离，worker 可能有帮助。

### I/O 密集型工作

```text
主 VM：发送请求 → 等外部结果
```

例如 Git、语言服务器、HTTP、文件或网络 I/O。主要问题是等待，因此需要异步完成；若保留原命令等待结果，也可能使用 parked turn。

## 2. Worker 的实际 API 与示例

任务需要符合这些条件：

1. 昂贵部分主要是 CPU 计算。
2. 输入可以冻结。
3. 输出是数据，不是任意修改活动状态。
4. 所有者能附加版本并拒绝过期结果。

```text
冻结输入 → worker 纯计算 → 有版本的数据 → 所有者验证
```

Romacs 提供 `isolate-spawn` 在 worker isolate 执行函数并返回 future。以下示例沿用官方性能指南的 TODO 计数器：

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

这段代码同时展示四件重要的事：

- `buffer-snapshot` 与 `snapshot-string` 把输入冻结，worker 不会一边搜索、主 VM 一边修改同一份文本。
- `isolate-spawn` 接受符号或 quoted lambda form；这里把纯文本交给 worker 计算 TODO 数量。
- `isolate-await` 等待 future 的结果。等待期间宿主可以执行其他命令，不代表主 VM 忙等。
- 应用结果前，`buffer-snapshot-current-p` 与 narrowing 范围检查确保来源仍符合快照；未完成工作则在 `unwind-protect` 中取消。

小型 `setq`、在当前 point 编辑，或任意依赖上下文的 `:eval`，不会只因为可能很慢就变成 worker 任务。

## 3. 等待与让出的实际 API

| 需求 | 已核实的 API | 作用 |
| --- | --- | --- |
| 在 worker 执行纯计算 | `isolate-spawn` | 建立工作并返回 future |
| 保留原命令并等待 worker | `isolate-await` | 取得结果；等待时宿主可执行其他命令 |
| 以完成通知处理 worker 结果 | `isolate-on-done` | 注册 callback；callback 可用 `(isolate-await done 0)` 取结果 |
| 等待外部进程输出 | `accept-process-output`、`call-process` | 在可停驻 turn 中，支持的等待点可自动 parking |
| 主 VM 长命令分批让出 | `romacs-yield` | 在可停驻边界主动让出，不是等待某个 HTTP 响应 |

不能在任何代码外层包一个自创名称，就让任意计算变成可恢复的异步工作。必须使用 Romacs 实际提供、且支持当前等待方式的 API。

Parking 需要三层合作：

| 层 | 职责 |
| --- | --- |
| Elisp | 到达由支持停驻的 API 提供的等待点 |
| Rust VM | 判断当前 run 能否停驻，保存可恢复 engine 与回合状态 |
| Host | 启用可停驻执行，保存 turn ID，调度其他工作并以完成事件恢复 |

任意同步 API 仍可能阻塞；连续两秒的 CPU `:eval` 也没有可以停驻的外部等待点。概念上 parking 类似 `async/await`：Elisp 到达支持的等待点，VM 保存 continuation，host 之后恢复原计算。

## 4. 选择指南

| 任务 | 优先模型 | 原因 |
| --- | --- | --- |
| 对 20 MB 冻结文本做纯搜索 | Worker VM | CPU 工作，输入输出都是数据 |
| 向语言服务器请求诊断 | 异步 callback，或支持的等待点＋parked turn | 主要时间是外部等待 |
| 在当前 point 插入字符 | 主 VM | 修改权威状态并依赖活动上下文 |
| 便宜的 mode line 格式化 | 主 VM | 隔离成本会超过工作本身 |
| 根据冻结数据计算昂贵 mode line 摘要 | 重设计后可用 worker | 必须定义过渡显示与新鲜度 |
| 使用活动上下文的任意 mode line `:eval` | 除非重设计，否则主 VM | Worker 无法透明重现活动上下文 |

## 5. 两种机制可以组合

主 VM 可以把工作交给 worker，并以 `isolate-await` 等待结果。Worker 搬走计算，parking 避免原地等结果。若改用 `isolate-on-done`，原命令可以先结束，完成后再执行 callback，不需要保存原 turn。

并非每个 worker 任务都需要 parking，也不是每个 parked turn 都涉及 worker。两种模型都需要取消、有界队列、完成身份、新鲜度检查，以及明确的可见效果所有者。

## 6. 常见误解

- **“Parking 能让任意 Lisp 异步。”** 只有支持的等待点可以停驻。
- **“`romacs-yield` 就是等待特定请求完成。”** 它是长命令分批让出的机制。
- **“Worker 完成后能直接更新真实 buffer。”** 所有者必须验证并应用结果。
- **“每个慢操作都需要 worker。”** I/O 等待需要另一项机制。
- **“A 停驻、B 运行，就代表它们在主 VM 平行执行。”** VM 只在明确边界交错执行回合。

## 自测

1. 为什么冻结文本搜索比 Git 请求更适合 worker？
2. `isolate-await` 与 `isolate-on-done` 对原命令的生命周期有什么不同要求？
3. 为什么存在 parking 时，同步 I/O 仍可能阻塞？
4. 为什么把 mode line 计算交给 worker 后，必须定义过渡期显示？

下一课：[航班查询](/zh/tutorial/flight-query)。
