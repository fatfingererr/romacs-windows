# Romacs 入门教学

这套教学帮助 Emacs 初学者建立理解 Romacs 所需的心智模型，而不是一开始就读实现细节。你只需要知道 buffer、命令与少量 Elisp，不需要并发或 Rust 背景。

每课都按同一方式展开：直觉比喻、具体例子、流程图、常见误解与简短自测。

## 学习路线

| 课程 | 问题 | 学完后能解释什么 |
| --- | --- | --- |
| [第 1 课：不可变帧](/zh/tutorial/immutable-frames) | 旧画面正在绘制时，编辑器怎样继续变化？ | 稳定显示版本、过期帧，以及为什么丢帧不会丢编辑 |
| [第 2 课：执行环境](/zh/tutorial/execution-environment) | 谁执行命令、后台计算或绘制画面？ | 宿主、主 VM、编辑器状态、worker、渲染器与外部进程的角色 |
| [第 3 课：计算或等待](/zh/tutorial/computation-or-waiting) | 慢工作该用 worker VM 还是 parked turn？ | CPU 与 I/O 瓶颈、冻结输入和明确等待点 |
| [第 4 课：航班查询](/zh/tutorial/flight-query) | 一个完整的异步命令长什么样？ | 发起请求、执行完成 callback、检查新鲜度并更新 buffer |

## 怎样学习

1. 每次读一课，用自己的话画出流程。
2. 先回答自测，再进入下一课。
3. 不要只背 API 名称，重点是所有权、等待点与结果新鲜度。
4. 心智模型清楚后，再读架构契约。

## 教学与架构指南

教学负责说明**怎样理解系统**；架构章节记录更精确的契约。可以搭配[不可变帧架构指南](/zh/architecture/learning-from-emacs)与[执行环境架构指南](/zh/architecture/execution-environment)。

从[第 1 课：不可变帧](/zh/tutorial/immutable-frames)开始。
