# Browser ad-blocking resources

`adblock-resources.json` holds the uBlock Origin scriptlet catalogue in
`adblock-rust`'s `Resource` JSON schema. The `romacs-browser` helper reads it
from disk as data (`(expand-file-name "browser/adblock-resources.json"
data-directory)`).

- Upstream: `gorhill/uBlock` tag `1.77.4`
  (`https://codeload.github.com/gorhill/uBlock/tar.gz/refs/tags/1.77.4`)
- Tarball SHA-256:
  `d5ad1ca3be3c6b62a4d21672825ba13b44a2c6c6e66ff6d211b0a4b2026bc200`
- License: `GPL-3.0-or-later`
- Refresh command:

  ```sh
  tools/update-adblock-resources [TAG] [SHA256]
  ```
