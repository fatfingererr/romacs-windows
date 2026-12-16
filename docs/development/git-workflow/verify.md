# Verify the Configuration

Verification checks the actual refspec, filter, remote-tracking branches, and object-store size rather than assuming configuration intent.

```sh
git config --get-all remote.origin.fetch
git config --get remote.origin.partialclonefilter
git branch --remotes
git count-objects -vH
```

The expected fetch refspec is exactly:

```text
+refs/heads/docs/windows:refs/remotes/origin/docs/windows
```

**Expected properties.**

- The partial-clone filter is `blob:none`.
- Tag auto-following is disabled.
- `origin/docs/windows` is the only required remote-tracking branch.
- Object-store size is consistent with a documentation checkout rather than a full source tree.

**Diff verification.** `git status`, `git diff`, and `git diff --cached` distinguish real file changes from index or line-ending metadata before any cleanup operation.
