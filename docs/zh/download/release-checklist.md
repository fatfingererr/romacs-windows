# 发布检查清单

当构件、验证数据、文档与安装后行为都描述同一版本时，发布才算完成。

1. 把安装程序、便携压缩包、分离签名、`SHA256SUMS` 与 `SHA256SUMS.asc` 上传到同一个 GitHub 发布标签。
2. 把公开密钥发布为 `docs/public/romacs-windows.asc`，不得包含私钥材料。
3. 记录版本、日期、要求、构件 URL、大小、问题报告位置、密钥用户 ID 与完整指纹。
4. 使用形式为 `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE` 的不可变发布 URL。
5. 在干净 Windows 环境中验证安装程序与便携压缩包。
6. 只使用已发布文件验证 SHA-256、分离签名与完整指纹。
7. 检查文档文件名和命令与发布资产完全一致。

```mermaid
flowchart LR
    Build[构建构件] --> Test[测试安装后行为]
    Test --> Sign[签署构件与清单]
    Sign --> Publish[发布一个发布标签]
    Publish --> Verify[从发布下载验证]
    Verify --> Docs[让文档匹配资产]
```
