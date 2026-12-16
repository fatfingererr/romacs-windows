# Documentation Branch

The `docs/windows` branch is a standalone documentation site with independent history. It references source code through immutable GitHub links instead of carrying the source tree.

```text
docs/
  .vitepress/
  architecture/
  porting/
  download/
  development/
  reference/
  public/
  index.md
.github/workflows/deploy.yml
package.json
package-lock.json
README.md
```

**Branch rules.**

- Fetch only `docs/windows` in this checkout.
- Keep automatic tag following disabled.
- Use `blob:none` to avoid eagerly transferring file content.
- Keep source development in a separate working directory.
- Link to a full commit hash when citing source behavior or structure.

**Why independent history matters.** Documentation changes cannot accidentally merge, rebase, or fetch the full source branch merely to make a source path clickable.

---

**Immutable source references:** [Windows source overview at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
