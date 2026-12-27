# 发布检查清单

当一次发布的文件、签名、本站与程序本身都描述同一个版本时，这次发布才算完成。每次发布，维护者会：

1. 从已签名的发布 commit 只构建一次，并在 `BUILD-INFO.txt` 中记录 commit、tree 与各程序的校验和。
2. 从同一个 commit 制作完整的对应源码压缩包，每个 Rust 包都已 vendor。
3. 为 zip、其 BUILD-INFO 与源码写出 `SHA256SUMS`，并用发布密钥签名（`ssh-keygen -Y sign`，命名空间 `file`）。
4. 用同一把密钥签署发布标签 `vVERSION`（例如 `v0.3.0-win.alpha.1`）；标签消息重复 commit、tree 与三个校验和。
5. 发布前在 Windows 上测试 zip，并写明在哪些系统上测试过。
6. 把六个文件上传到这个标签的 GitHub 发行版，再下载回来，检查校验和、签名与大小。
7. 给出每个文件不可变的地址：`https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`。
8. 检查本站的文件名、大小、命令与指纹与发行版一致。

<ArchifyDiagram name="download-release-checklist" />
