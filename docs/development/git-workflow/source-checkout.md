# Separate Source Checkout

Source development belongs in its own partial, single-branch clone so source objects never enter the documentation object store.

```sh
git clone --filter=blob:none --single-branch --branch windows/master https://github.com/fatfingererr/romacs-windows.git romacs-windows-source
```

**Why separate.** The source branch has its own history, build dependencies, subsystems, and working-directory requirements. Sharing a documentation checkout would mix two independent development workflows.

**Filter limitation.** `blob:none` avoids eagerly transferring file blobs, but Git still retrieves commits and trees needed by the selected branch. Explicit source cloning is intentionally different from docs-only fetching.

**Read-only alternative.** For isolated inspection, use a full commit hash in a GitHub URL and avoid creating a source checkout at all. See [Source Baseline](/reference/source-baseline).

---

**Immutable source references:** [Windows source overview at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
