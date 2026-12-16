# Fetch Safety Rules

These rules prevent routine documentation work from expanding into a full source-history download.

1. Select `docs/windows` explicitly when cloning for documentation.
2. Never replace the single-branch refspec with a wildcard in this checkout.
3. Do not run `git fetch origin '+refs/heads/*:refs/remotes/origin/*'` here.
4. Keep tag auto-following disabled for this remote.
5. Do not merge or rebase source branches into `docs/windows`.
6. Inspect small numbers of source files through commit-pinned GitHub or raw URLs.
7. Use a separate working directory for full source development.

```mermaid
flowchart TD
    Need[Needed information] --> Kind{Documentation or source?}
    Kind -->|Documentation| Docs[Docs-only checkout]
    Kind -->|A few source files| Web[Commit-pinned GitHub URLs]
    Kind -->|Source development| Separate[Separate source checkout]
```

Partial clone reduces blob transfer, but commits and trees still have a cost. Branch selection remains mandatory.
