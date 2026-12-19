# 第 4 课：查询航班，但不原地等待

这一课把前面的概念组合成一个 Elisp 风格示例：查询航班，在网络请求等待期间让其他编辑工作继续，最后只发布最新请求的结果。

::: warning 教学伪代码
以下 `romacs-await` 与航班辅助函数都是示例名称，不是已核实的 Romacs API。本课重点是执行顺序与所有权，不是可直接复制的网络代码。
:::

## 1. 命令示例

```lisp
(defvar my-flight-request-serial 0)

(defun my-query-flight (flight-number)
  (interactive "sFlight number: ")

  ;; 新命令让旧请求失效。
  (setq my-flight-request-serial
        (1+ my-flight-request-serial))

  (let ((request-id my-flight-request-serial)
        (request
         (my-start-flight-request flight-number)))

    (message "正在查询 %s ..." flight-number)

    ;; 仅用于教学的停驻点。
    (let ((response (romacs-await request)))

      ;; 恢复后，只发布最新请求的结果。
      (when (= request-id my-flight-request-serial)
        (with-current-buffer (get-buffer-create "*Flight Status*")
          (erase-buffer)
          (insert
           (format "航班：%s\n状态：%s\n预计时间：%s\n"
                   (my-flight-number response)
                   (my-flight-status response)
                   (my-flight-eta response))))
        (display-buffer "*Flight Status*")))))
```

成功结果可能是：

```text
航班：BR712
状态：准时
预计时间：14:35
```

## 2. 跟随执行顺序

```text
1. 主 VM 执行 my-query-flight
2. 命令启动外部航班请求
3. Elisp 到达 romacs-await
4. VM 保存回合，宿主记住 turn ID
5. 主 VM 处理其他编辑命令
6. 航班服务回应
7. 宿主根据完成事件恢复保存的回合
8. Elisp 从 romacs-await 后继续
9. 主 VM 验证 request-id 并更新 *Flight Status*
10. 准备新的显示快照
```

```text
主 VM：
查询 BR712 → 停驻 → 用户编辑 → 恢复 → 显示结果

外部：
             航班请求执行中 ─→ 回应
```

原命令与编辑命令不是在主 VM 上平行执行，而是在明确等待点让出，之后再恢复。

## 3. 为什么检查序号？

假设连续发出两次查询：

```text
第一次：BR712
第二次：CI100
```

网络按以下顺序回应：

```text
CI100 先到达
BR712 后到达
```

如果不检查身份，较晚到达的 BR712 可能覆盖更新的 CI100 结果。

```lisp
(when (= request-id my-flight-request-serial)
  ...)
```

这个条件表示：**只有它仍是用户最新请求时才发布结果。** 第二次命令递增序号，所以第一次结果恢复时已经过期。

## 4. 每一步由谁负责？

| 步骤 | 所有者 |
| --- | --- |
| 启动命令并捕获请求 ID | 主 VM |
| 执行 HTTP 请求 | 外部请求运行时或进程 |
| 保存与恢复停驻计算 | VM 与宿主 |
| 等待期间接收无关键盘输入 | 宿主 |
| 等待期间执行无关编辑命令 | 第一回合停驻后的主 VM |
| 判断结果是否最新 | 恢复后的主 VM |
| 修改 `*Flight Status*` | 主 VM |
| 绘制更新后的缓冲区 | 新快照之后的呈现层 |

航班服务不能直接编辑结果缓冲区；宿主收到回应，也不能证明结果仍然最新。

## 5. 对比同步命令

同步版本概念上是：

```lisp
(let ((response (my-flight-request-sync "BR712")))
  (display-flight-result response))
```

如果同步请求占用主 VM 两秒，其他需要该 VM 的命令也会等待。只在外层加上“park”没有帮助：底层操作必须支持异步完成，VM 也必须允许当前执行边界停驻。

## 6. 为什么不用 worker VM？

昂贵部分是等待远程服务，不是 Romacs 内部的 CPU 计算。CPU worker 不会让网络更快回应。

如果服务之后返回大型冻结数据集，需要昂贵的纯分析，那一个独立分析步骤可以考虑 worker。主 VM 仍要验证并应用最终结果。

## 7. 尝试扩展示例

1. 为每个航班增加独立结果 buffer，更新前应检查什么身份？
2. 新查询开始时取消旧查询；如果取消与完成同时发生，还要做什么？
3. 加入超时；哪一层应该恢复回合，Elisp 恢复后应做什么？
4. 在 mode line 显示“查询中……”；最新有效结果到达前应显示什么过渡值？

## 自测

1. 为什么 `my-query-flight` 等待时，用户仍能编辑？
2. 为什么发出更新的 CI100 查询后，BR712 结果会被忽略？
3. 为什么外部航班服务不能直接更新 `*Flight Status*`？
4. 为什么这个例子使用 parking，而不是 CPU worker？

回到[教学首页](/zh/tutorial/)，或继续阅读[执行轮与等待](/zh/architecture/runtime/turns-and-waits)的架构契约。
