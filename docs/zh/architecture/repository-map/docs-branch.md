# 文档站点

`docs/windows` 分支是独立的双语文档站。它通过不可变 GitHub 链接引用源码，而不携带源码树。

```text
docs/
  .vitepress/
  architecture/
  porting/
  download/
  reference/
  zh/
  public/
  index.md
.github/workflows/deploy.yml
package.json
package-lock.json
README.md
```

**内容结构。**

- 英文页面位于文档根目录。
- 简体中文页面在 `zh/` 下镜像相同路径。
- 架构、移植设计、下载与参考各有独立学习路径。
- 源码引用使用完整 commit hash 与不可变 GitHub 链接。

**独立文档。** 读者无需下载 Romacs 源码树，即可理解设计并跟随源码引用。文档分支包含文档站，而不是应用仓库的副本。

---

**不可变源码引用：**[Windows 源码概览，7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md)。
