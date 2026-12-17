# 分发边界

可执行文件、集成编辑器与可分发软件包是不同交付物，各有不同的验证要求。

```mermaid
flowchart LR
    Binary[原生可执行文件] --> Integration[集成编辑器行为]
    Integration --> Package[安装程序或便携压缩包]
    Package --> Checksum[校验和清单]
    Checksum --> Signature[分离签名]
    Signature --> Release[不可变发布构件]
```

**软件包契约。** 要求、文件布局、原生依赖与启动行为必须明确。

**验证契约。** 构件校验和与签名把分发字节绑定到发布版本和签名身份。

**范围规则。** GUI 行为不能证明工作虚拟机、活动映像、keeper、远程、浏览器或外部调用能力。每项能力都有自己的契约与源码证据。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
