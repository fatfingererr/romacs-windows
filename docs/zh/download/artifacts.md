# 文件类型

Romacs for Windows 的每次发布都在同一个标签下发布六个文件。文件名带有版本号；源码压缩包的文件名带有发布 commit 的前十二位。

| 文件 | 作用 |
| --- | --- |
| `romacs-VERSION-x86_64-windows.zip` | Windows x64 便携程序。解压到单独的文件夹，在那里启动 `romacs.cmd`。不安装任何东西。 |
| `romacs-VERSION-x86_64-windows.BUILD-INFO.txt` | 构建的身份：源码 commit 与 tree、编译器、C 运行库、每个程序的大小与 SHA-256、源码压缩包的 SHA-256，以及每个程序导入的 DLL。zip 内有同一个文件。 |
| `romacs-COMMIT12-source.tar.gz` | 完整的对应源码：commit 的 tree、构建链接的每个 Rust 包（已 vendor，可离线构建）以及构建脚本。 |
| `SHA256SUMS` | zip、其 BUILD-INFO 与源码压缩包的 SHA-256。 |
| `SHA256SUMS.sig` | 对 `SHA256SUMS` 的 SSH 签名（命名空间 `file`，principal 为 `romacs-windows-release`）。 |
| `romacs-windows-allowed-signers` | 签名密钥，采用 `ssh-keygen` 的 allowed-signers 格式。它随发行版一起提供，所以单凭它证明不了什么：请把其中的密钥与[签名密钥](/zh/download/signing-key)页比对。 |

对 0.3.0-win.alpha.1 而言，VERSION 是 `0.3.0-win.alpha.1`，COMMIT12 是 `9df2f04a4c1c`。

**没有安装程序。** 这个 Alpha 只有便携 zip。

**GitHub 自动生成的压缩包。** GitHub 会自动为每个发行版加上 "Source code (zip)" 与 "Source code (tar.gz)"。它们只包含标签处的仓库，不含 vendor 的 Rust 包，也不在 `SHA256SUMS` 的覆盖范围内；`-source.tar.gz` 文件才是完整的源码。

**版本对应。** 所有验证文件都要从与 zip 相同的发布标签下载。不要把一个标签的 zip 与另一个标签的清单或签名混用。
