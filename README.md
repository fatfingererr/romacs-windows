# Romacs for Windows documentation

A progressive VitePress guide to Romacs architecture and native Windows design. The independent `docs/windows` branch contains only this documentation site and immutable GitHub references to source commits.

## Local development

Requirements: Node.js 24 or a compatible current Node.js release and npm.

```sh
npm ci
npm run dev
```

Create a production build with `npm run build`. The output is written to `docs/.vitepress/dist`; use `npm run preview` to inspect it locally.

## Content model

- `docs/architecture/`: shared Rust, Emacs Lisp, editor-state, rendering, concurrency, service, and repository design.
- `docs/porting/`: native Windows path, identity, file, memory, GUI, process, and agent contracts.
- `docs/download/`: artifact, checksum, signature, signing-key, and release guidance.
- `docs/development/git-workflow/`: docs-only cloning, fetching, verification, and safe cleanup.
- `docs/reference/`: immutable source commits and diagram notation.
- `docs/.vitepress/`: navigation, generated sidebars, Mermaid configuration, and site metadata.

Every conceptual section has its own page. Parent indexes provide learning order and relationship diagrams; leaf pages use one H1 and explain one concept. All documentation content is written in English.

## Source references

Citations use complete commit hashes and GitHub permalinks. Static design statements rely on immutable source evidence rather than process metadata or mutable branch contents. See `docs/reference/source-baseline.md`.

## Publish

GitHub Pages uses **GitHub Actions**. A push to `docs/windows` builds VitePress and deploys `docs/.vitepress/dist`.

## Keep fetches small

This checkout fetches only `docs/windows`, disables automatic tags, and uses Git's `blob:none` partial-clone filter. Do not replace its single-branch refspec with a wildcard.

```sh
git clone --depth 1 --filter=blob:none --single-branch --branch docs/windows https://github.com/fatfingererr/romacs-windows.git
```

See `docs/development/git-workflow/` before fetching another branch. Source development belongs in a separate working directory.
