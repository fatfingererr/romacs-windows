# Fresh Docs-only Clone

A fresh clone is the simplest way to establish a shallow, single-branch documentation object store.

```sh
git clone --depth 1 --filter=blob:none --single-branch --branch docs/windows https://github.com/fatfingererr/romacs-windows.git
```

| Option | Purpose |
| --- | --- |
| `--single-branch --branch docs/windows` | Select only the documentation branch |
| `--depth 1` | Omit older commits from the initial fetch |
| `--filter=blob:none` | Request commits and trees without eagerly fetching file blobs |

```mermaid
flowchart LR
    Clone[Clone command] --> Branch[Only docs/windows]
    Clone --> Depth[One commit]
    Clone --> Blobs[Blobs on demand]
    Branch --> Store[Documentation object store]
    Depth --> Store
    Blobs --> Store
```

The resulting checkout contains the documentation working files and GitHub links to source, not the full source history.
