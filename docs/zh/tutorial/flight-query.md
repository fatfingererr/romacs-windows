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

## 6. 为什么不用 worker VM？

昂贵部分是等待远程服务，不是 Romacs 内部的 CPU 计算。CPU worker 不会让网络更快响应，主要示例也不需要让原命令 parked。

如果服务之后返回大型冻结数据集，需要昂贵的纯分析，那个独立分析步骤可以用 `isolate-spawn` 交给 worker。主 VM 仍要验证并应用最终结果。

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
