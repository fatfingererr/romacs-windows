# 第 4 课：查询航班，但不原地等待

这一课用已核实的 `url-retrieve` 组合前面的概念：发出异步请求，让原命令先结束；网络等待期间继续编辑，完成后由主 VM 执行 callback，而且只发布最新请求的结果。

::: info 示例范围
命令直接接受航班状态服务的 URL，并把原始 HTTP 响应放进 `*Flight Status*`。实际 endpoint、认证方式与响应格式由航班服务决定，本课不虚构航班数据解析器。
:::

## 1. 可直接研究的命令示例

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

这里使用的都是实际函数：

- `url-retrieve` 发起异步请求，完成时调用 callback。
- callback 的第一个参数是 `status`，后面的 `id` 来自第三个参数 `CBARGS`，也就是 `(list request-id)`。
- `plist-get` 检查 `:error`；成功时，callback 的当前 buffer 是响应 buffer。
- `insert-buffer-substring` 把响应复制到结果 buffer，`display-buffer` 将它显示出来。

这个示例**没有让原命令 parked**。原命令在 `url-retrieve` 返回后就结束，之后执行的是完成 callback。

## 2. 跟随执行顺序

```text
1. 主 VM 执行 my-query-flight
2. url-retrieve 启动外部 HTTP 请求
3. 原命令结束，不保留等待中的 turn
4. 主 VM 处理其他编辑命令
5. 航班服务响应
6. 主 VM 在适当边界执行完成 callback
7. callback 验证 request-id 并更新 *Flight Status*
8. 准备新的显示快照
```

```text
主 VM：
发出查询 → 命令结束 → 用户编辑 → 执行 callback → 显示结果

外部：
           HTTP 请求进行中 ─→ 响应
```

原命令与编辑命令不是在主 VM 上平行执行。网络工作在外部进行，callback 则与其他主 VM 工作依次执行。

## 3. 为什么检查序号？

假设连续发出两次查询：

```text
第一次：BR712 的状态 URL
第二次：CI100 的状态 URL
```

网络按以下顺序响应：

```text
CI100 先到达
BR712 后到达
```

如果不检查身份，较晚到达的 BR712 可能覆盖更新的 CI100 结果。

```lisp
(when (= id my-flight-request-serial)
  ...)
```

这个条件表示：**只有它仍是用户最新请求时才发布结果。** 第二次命令递增序号，所以第一次响应的 callback 执行时已经过期。`CBARGS` 把每次请求自己的 `request-id` 带进 callback，不需要依赖捕获 lexical closure。

## 4. 每一步由谁负责？

| 步骤 | 所有者 |
| --- | --- |
| 启动命令并产生请求 ID | 主 VM |
| 执行 HTTP 请求 | URL 请求运行时与外部进程 |
| 等待期间接收无关键盘输入 | 宿主 |
| 等待期间执行无关编辑命令 | 原命令结束后的主 VM |
| 判断结果是否最新 | 执行 callback 的主 VM |
| 修改 `*Flight Status*` | 主 VM |
| 绘制更新后的缓冲区 | 新快照之后的呈现层 |

航班服务不能直接编辑结果缓冲区；宿主收到响应，也不能证明结果仍然最新。

## 5. 对比同步命令

Romacs 也提供实际的同步接口 `url-retrieve-synchronously`：

```lisp
(let ((response (url-retrieve-synchronously url nil nil 10)))
  (when response
    (with-current-buffer response
      (goto-char (point-min))
      (message "%s" (buffer-string)))))
```

最后一个 `10` 是超时秒数。其等待循环使用 `accept-process-output`；在可停驻 turn 中，这些支持的等待点可以自动 parking，让宿主执行其他工作。这不是“所有环境都保证不阻塞”：当前 run 必须允许停驻，且程序仍保留原命令等待响应。

本课主要示例采用更简单的异步 callback：原命令先结束，因此不需要为它保存与恢复 turn。

## 6. 为什么航班查询不用 worker VM？

昂贵部分是等待远程服务，不是 Romacs 内部的 CPU 计算。CPU worker 不会让网络更快响应，主要示例也不需要让原命令 parked。

如果服务之后返回大型冻结数据集，需要昂贵的纯分析，那个独立分析步骤可以用 `isolate-spawn` 交给 worker。主 VM 仍要验证并应用最终结果。

### 对照示例：用 worker 计算质数

“计算不超过 N 的质数数量”是计算机领域常见的 CPU 密集任务。以下使用**埃拉托斯特尼筛法**：建立布尔向量，从每个质数的平方开始，把它的倍数标记成非质数，最后计算仍为质数的位置。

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

执行 `M-x my-count-primes RET 100000 RET`，完成后会在 echo area 显示：

```text
Primes: 9592
```

这个任务符合 worker 的三个条件：

1. **输入可冻结**：只有整数 `n`，worker 不需要读取会变化的 buffer。
2. **计算纯粹且昂贵**：筛选向量与循环都是 CPU 工作；向量只存在于 worker 的计算中。
3. **输出是数据**：只返回一个整数，不直接修改权威编辑器状态。

执行顺序如下：

```text
主 VM：接收 N → isolate-spawn → 注册 callback → 原命令结束 → 其他编辑 → 显示数量
Worker：             建立筛选向量 → CPU 计算 ───────────────→ 返回整数
```

`isolate-spawn` 返回 future；`isolate-on-done` 注册完成 callback，所以原命令可以先结束。Worker 计算时，主 VM 可以处理其他编辑命令。完成后，主 VM 在适当等待点执行 callback，并以 `(isolate-await job 0)` 取出已完成的结果。

这个示例只显示消息，没有把结果应用到某个 buffer，因此不需要 buffer 版本检查。如果改成更新“当前报告”或 mode line，就仍要加入请求身份与新鲜度检查，避免旧计算覆盖新结果。

## 7. 尝试扩展示例

1. 为每次查询保留独立结果 buffer，更新前应检查什么身份？
2. 新查询开始时取消旧请求；如果取消与完成同时发生，为什么仍需要序号检查？
3. 加入超时与错误响应 buffer 的清理，应由哪一层负责？
4. 在 mode line 显示“查询中……”；最新有效结果到达前应显示什么过渡值？

## 自测

1. 为什么 `url-retrieve` 发出请求后，原命令可以结束？
2. 为什么发出更新的 CI100 查询后，BR712 结果会被忽略？
3. 为什么外部航班服务不能直接更新 `*Flight Status*`？
4. 为什么主要示例不需要 worker VM，也不需要让原命令 parked？

回到[教学首页](/zh/tutorial/)，或继续阅读[执行轮与等待](/zh/architecture/runtime/turns-and-waits)的架构契约。
