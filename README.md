# Romacs for Windows: download page

The GitHub Pages site for the Windows packages of
[Romacs](https://github.com/romacs-org/romacs).  This branch, `docs/windows`,
holds the site and nothing else.  It shares no history with the source
branches, so never merge one into the other.

- **`index.html`** is the whole page: plain HTML, no scripts, no build step.
- **`css/water.min.css`** is [Water.css](https://github.com/kognise/water.css)
  2.1.1, unchanged, under the MIT License (`css/water.LICENSE.md`).  It is
  served from here, so the page needs no CDN.
- **`.nojekyll`** makes GitHub Pages publish the files as they are.

## Publish

In the repository's settings, under Pages, deploy from a branch: `docs/windows`,
folder `/ (root)`.  The site is <https://fatfingererr.github.io/romacs-windows/>.

## Release

Every placeholder in `index.html` has `class="pending"`:

```sh
grep -n pending index.html
```

1. Upload the files to GitHub Releases.  The page's verify commands use these
   names, so rename a file in both places or in neither:
   - `romacs-x86_64-windows-setup.exe` and its `.asc`
   - `romacs-x86_64-windows.zip` and its `.asc`
   - `SHA256SUMS` and its `.asc`
2. Export the public key to `romacs-windows.asc` at the root of this branch,
   and fill in its user ID and full fingerprint.  The private key never goes
   here.
3. Fill in the version, date, links, signatures and sizes.  A link names its
   tag, so a size on the page always belongs to the file behind it:
   `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`
4. Fill in the requirements and where to report a problem.  Issues are
   disabled on this repository for now.
5. Delete the `blockquote` that says no package is released yet.
