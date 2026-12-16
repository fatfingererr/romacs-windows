# Existing Checkout Configuration

An existing documentation checkout can restrict future fetches by replacing the remote refspec and enabling the partial-clone and pruning settings.

Run from the documentation repository root:

```sh
git config --replace-all remote.origin.fetch +refs/heads/docs/windows:refs/remotes/origin/docs/windows
git config remote.origin.tagOpt --no-tags
git config remote.origin.promisor true
git config remote.origin.partialclonefilter blob:none
git config extensions.partialclone origin
git config fetch.prune true
git config fetch.pruneTags true
```

Update only the documentation branch:

```sh
git fetch --depth 1 --filter=blob:none --no-tags origin docs/windows
git pull --ff-only
```

**Refspec rule.** The value is deliberately not `+refs/heads/*:refs/remotes/origin/*`. Ordinary fetch, pull, and `fetch --all` therefore remain scoped to the documentation branch for this remote.
