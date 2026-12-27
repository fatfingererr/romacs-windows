# 下载与验证

**当前 Alpha：0.3.0-win.alpha.1**，2026 年 12 月 27 日发布，基于上游 Romacs `v0.3.0`。[发行说明](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1)（英文）。

Romacs 是一台用 Rust 编写、以 Emacs Lisp 为运行时的 Lisp 机器。这里提供的是 **Romacs for Windows** 的程序包：一个友好的下游移植，逐个版本跟随[上游 Romacs](https://github.com/romacs-org/romacs)，在 Windows 上原生运行。它不是 Romacs 的官方发行版。

::: warning Alpha
0.3.0-win.alpha.1 只在 Windows 11 26H2 上测试过（见[系统要求](#requirements)）。请预期会有缺陷，重要文件请保留副本，依赖它之前请先阅读发行说明的 *Known limitations*（已知限制）。
:::

## 文件

| 文件 | 说明 | 大小 |
| --- | --- | --- |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.zip](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.zip) | Windows x64 便携程序：解压即可运行，不安装任何东西 | 52.9 MiB |
| [romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-0.3.0-win.alpha.1-x86_64-windows.BUILD-INFO.txt) | 构建的 commit、tree 与各程序的校验和，与 zip 内的相同 | 3.8 KiB |
| [SHA256SUMS](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS) | zip、其 BUILD-INFO 与源码的 SHA-256 | 331 字节 |
| [SHA256SUMS.sig](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/SHA256SUMS.sig) | 它的 SSH 签名 | 294 字节 |
| [romacs-windows-allowed-signers](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-windows-allowed-signers) | 签名密钥，供 `ssh-keygen` 使用 | 122 字节 |
| [romacs-9df2f04a4c1c-source.tar.gz](https://github.com/fatfingererr/romacs-windows/releases/download/windows/v0.3.0-win.alpha.1/romacs-9df2f04a4c1c-source.tar.gz) | 完整的对应源码，包含所有 Rust 包 | 170.4 MiB |

这个 Alpha 没有安装程序。请只从本站或本 fork 的 [GitHub Releases](https://github.com/fatfingererr/romacs-windows/releases) 下载，运行前先[验证文件](/zh/download/sha256)。

## 系统要求 {#requirements}

- 64 位（x64）Windows 11。
- 支持 Vulkan 的显卡驱动。没有 Vulkan 时会尝试 Direct3D 12，这一点未经测试。
- 解压后的文件夹约需 180 MB 磁盘空间。
- 运行编辑器不需要其他东西：不需要 Rust、MSYS2 或 WSL。程序在 C 运行库方面只导入 Windows 自带的 Universal CRT（`BUILD-INFO.txt` 列出了它们的导入），因此应当不需要 Visual C++ 可再发行组件；但两台测试电脑都装有该运行库，没有它的电脑未经测试。
- 使用 agent：需要安装并登录 Claude Code 或 Codex。使用版本控制和独立的 agent 工作树：需要 Git for Windows。

**测试环境：** Windows 11 26H2，build 26300.10251，两台电脑：一台 NVIDIA 显卡的笔记本，一台 Intel 集成显卡的迷你电脑。除此之外不作任何声明。

**未测试：** Windows 10、26H2 之前的 Windows 11、虚拟机、远程桌面、软件渲染、Direct3D 12、其他显卡厂商、高 DPI、多显示器。它们也许可以运行，欢迎反馈。早于 Windows 10 1903 版的系统无法运行。没有 Arm 版本。

## Alpha 中可用的功能

| 领域 | 0.3.0-win.alpha.1 |
| --- | --- |
| 编辑器：GPU 窗口、带 CJK 回退的字体、输入法、剪贴板、保留 ACL 与备份的保存 | 可用 |
| Emacs Lisp 运行时；GNU 的 Lisp | 可用 |
| 进程；`M-x shell`；`M-x eshell` | 可用 |
| 终端（ConPTY），本地与经由 `/ssh:` | 可用（经由 `/ssh:`：用较早的构建试过）；终端不会跟随 shell 进入 `\\host\share` 路径（映射的驱动器或指向共享的链接仍会跟随） |
| 经由 `/ssh:` 的远程文件 | 可用（用较早的构建试过） |
| Claude Code 与 Codex 会话、审批（默认由 Romacs 询问你，针对 agent 程序询问的内容）、看板 | 可用 |
| MCP 工具、跨工作树的任务委派 | 可用 |
| 比编辑器活得更久的 agent 会话 | 需手动开启；默认情况下会话随编辑器结束，并在你的下一条消息时继续 |
| 未保存文字的崩溃恢复 | 可用，从最后一个检查点恢复 |
| World 映像、worker VM、比编辑器活得更久的终端 | 尚未提供 |
| Lisp 的网络功能（包仓库、邮件）、浏览器、PDF、在网页浏览器中打开链接 | 尚未提供 |
| 安装程序、Authenticode 签名 | 尚未提供 |

[发行说明](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1)列出了已知限制。最常遇到的几项：

- Windows 可能警告发布者未知（没有 Authenticode）。
- 关闭随 Romacs 打开的控制台窗口会结束 Romacs，且不会询问未保存的缓冲区：请用 `C-x C-c` 退出。
- 注销 Windows 预计会像崩溃一样结束 Romacs（未经测试）：最后一个检查点之后未保存的文字将会丢失。
- 链接还不能在网页浏览器中打开。
- 旧式控制台程序输出的 CJK 文字可能显示错误。

## 接下来阅读

<ArchifyDiagram name="download-index" />

1. [文件类型](/zh/download/artifacts)：六个文件各是什么。
2. [SHA-256 验证](/zh/download/sha256)：文件完整。
3. [签名验证](/zh/download/signatures)：由本项目签名。
4. [签名密钥](/zh/download/signing-key)：要比对的指纹。
5. [下载常见问题](/zh/download/faq)：官方身份、警告、反馈、升级。
6. [发布检查清单](/zh/download/release-checklist)：维护者每次发布要做的事。

## 版本

| 版本 | 日期 | 上游 | 说明 |
| --- | --- | --- | --- |
| [0.3.0-win.alpha.1](https://github.com/fatfingererr/romacs-windows/releases/tag/windows/v0.3.0-win.alpha.1) | 2026-12-27 | v0.3.0 | 第一个 Alpha |

版本号由上游版本号、`-win`、本移植自己的成熟度与序号组成。之前的 "preview" zip 从来不是公开发行版。上游自己的程序包在其 [Releases](https://github.com/romacs-org/romacs/releases)。
