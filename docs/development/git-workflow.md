# Docs-only Git Workflow

The `romacs-windows` remote contains both a full Romacs source tree and the small, independent `docs/windows` documentation branch. A normal clone selects the remote's default source branch and can download a large pack. Fetching every branch or tag brings in still more source history.

The documentation checkout must therefore remain single-branch. Its Git configuration is part of the development workflow, not an incidental local preference.

## Recommended fresh clone

```sh
git clone --depth 1 --filter=blob:none --single-branch --branch docs/windows https://github.com/fatfingererr/romacs-windows.git
```

The options have separate jobs:

- `--single-branch --branch docs/windows` fetches only the documentation branch instead of the default source branch;
- `--depth 1` omits older commits from the initial fetch;
- `--filter=blob:none` asks the server to omit file blobs until Git actually needs them.

For routine documentation work, the shallow, single-branch clone is the simplest option. The partial-clone filter is an additional safeguard, not a replacement for selecting the right branch.

## Configuration for an existing checkout

Run these commands from the documentation repository root:

```sh
git config --replace-all remote.origin.fetch +refs/heads/docs/windows:refs/remotes/origin/docs/windows
git config remote.origin.tagOpt --no-tags
git config remote.origin.promisor true
git config remote.origin.partialclonefilter blob:none
git config extensions.partialclone origin
git config fetch.prune true
git config fetch.pruneTags true
```

Then update only the documentation branch:

```sh
git fetch --depth 1 --filter=blob:none --no-tags origin docs/windows
git pull --ff-only
```

The refspec is deliberately not `+refs/heads/*:refs/remotes/origin/*`. With the restricted refspec, ordinary `git fetch`, `git pull`, and `git fetch --all` do not collect every source branch from this remote. `--no-tags` prevents tag auto-following from adding unrelated source objects.

## Verify the configuration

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

The expected partial-clone filter is `blob:none`, and the only remote-tracking branch required by this checkout is `origin/docs/windows`.

## Rules that prevent a large download

1. Do not clone the repository without selecting `docs/windows` when only documentation is needed.
2. Do not replace the single-branch refspec with a wildcard.
3. Do not run `git fetch origin '+refs/heads/*:refs/remotes/origin/*'` in the documentation checkout.
4. Do not enable tag auto-following for this remote.
5. Do not merge or rebase source branches into `docs/windows`; their histories are intentionally independent.
6. Use GitHub's web or raw-file URLs to inspect a small number of source files without fetching the source branch.
7. Use a separate working directory when full source development is actually required.

## If another branch is necessary

Create a separate partial, single-branch clone for that branch. For example:

```sh
git clone --filter=blob:none --single-branch --branch windows/master https://github.com/fatfingererr/romacs-windows.git romacs-windows-source
```

This keeps source objects out of the documentation repository. The filter avoids eagerly transferring file blobs, but Git still needs commits and trees; explicitly fetching a large source history is never equivalent to a docs-only fetch.

## Local object cleanup

Configuration changes prevent future downloads but do not automatically remove objects already fetched. If a documentation checkout has accidentally collected source branches, the safest recovery is usually to delete that disposable checkout and make a fresh docs-only clone after saving any uncommitted work elsewhere.

Do not run aggressive garbage collection or prune commands in a checkout containing work you need. Partial clones can also have promised objects that are intentionally absent locally.
