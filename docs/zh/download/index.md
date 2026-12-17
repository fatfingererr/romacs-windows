# 下载与验证

Windows 构件通过 GitHub Releases 分发。验证链条从构件字节开始，依次经过校验和清单、分离签名与签名密钥指纹。

```mermaid
flowchart LR
    Release[GitHub Release] --> Artifact[安装程序或便携压缩包]
    Release --> Sums[SHA256SUMS]
    Release --> Signature[分离签名]
    Release --> Key[公开签名密钥]
    Artifact --> Hash[SHA-256 比较]
    Sums --> Hash
    Hash --> Verify[签名验证]
    Signature --> Verify
    Key --> Fingerprint[完整指纹比较]
    Fingerprint --> Verify
```

**阅读路径。**

1. [构件类型](/zh/download/artifacts)说明安装程序、便携版、源码与清单文件。
2. [SHA-256 校验](/zh/download/sha256)检查下载字节。
3. [签名验证](/zh/download/signatures)验证构件与清单的来源。
4. [签名密钥](/zh/download/signing-key)说明指纹验证。
5. [下载常见问题](/zh/download/faq)回答分发问题。
6. [发布检查清单](/zh/download/release-checklist)定义维护者契约。

**分发位置。** Windows 构件使用 [Windows 仓库 Releases](https://github.com/fatfingererr/romacs-windows/releases)，上游构件使用[上游 Releases](https://github.com/romacs-org/romacs/releases)。
