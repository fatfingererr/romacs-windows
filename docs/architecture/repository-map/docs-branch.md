# Documentation Site

The `docs/windows` branch is a standalone bilingual documentation site. It references source code through immutable GitHub links instead of carrying the source tree.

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

**Content structure.**

- English pages live at the documentation root.
- Simplified Chinese pages mirror the same paths under `zh/`.
- Architecture, Porting, Download, and Reference have independent learning paths.
- Source citations use complete commit hashes and immutable GitHub links.

**Independent documentation.** Readers can understand the design and follow source references without downloading the Romacs source tree. The documentation branch contains the site rather than a copy of the application repository.

---

**Immutable source references:** [Windows source overview at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
