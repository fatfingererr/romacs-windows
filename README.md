# Romacs for Windows documentation

VitePress documentation for Romacs architecture and its native Windows port. The `docs/windows` branch contains only this documentation site. It has independent history and must not be merged with the source branches.

## Local development

Requirements: Node.js 24 or a compatible current Node.js release and npm.

```sh
npm ci
npm run dev
```

Create a production build with `npm run build`. The output is written to `docs/.vitepress/dist`; use `npm run preview` to inspect it locally.

## Structure

- `docs/index.md`: site home page.
- `docs/architecture/`: shared Emacs Lisp, Rust runtime, rendering, concurrency, and service design.
- `docs/porting/`: round-by-round native Windows compatibility decisions, validation, and limitations.
- `docs/download.md`: Windows downloads, checksums, signatures, and release placeholders.
- `docs/development/git-workflow.md`: safe cloning and fetching for this multi-branch repository.
- `docs/.vitepress/config.mts`: navigation, sidebar, search, and site metadata.
- `.github/workflows/deploy.yml`: GitHub Pages build and deployment.

All documentation content is written in English.

## Publish

Set the repository's GitHub Pages source to **GitHub Actions**. A push to `docs/windows` then builds VitePress and deploys `docs/.vitepress/dist`. The previous **Deploy from a branch** setting serves source files directly and is not compatible with this VitePress setup.

## Keep fetches small

This checkout is configured to fetch only `docs/windows`, without automatic tags, and to use Git's `blob:none` partial-clone filter. Do not replace its single-branch refspec with a wildcard.

For a fresh docs-only clone:

```sh
git clone --depth 1 --filter=blob:none --single-branch --branch docs/windows https://github.com/fatfingererr/romacs-windows.git
```

See [the Git workflow](docs/development/git-workflow.md) before fetching another branch. A full source checkout belongs in a separate working directory.
