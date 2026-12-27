# Release Checklist

A release is complete when its files, its signatures, this site and the program itself describe the same version. For each release the maintainer:

1. Builds once, from the signed release commit, and records the commit, the tree and the programs' sums in `BUILD-INFO.txt`.
2. Makes the complete corresponding source archive from the same commit, every Rust package vendored.
3. Writes `SHA256SUMS` for the zip, its BUILD-INFO and the source, and signs it with the release key (`ssh-keygen -Y sign`, namespace `file`).
4. Signs the release tag `vVERSION` (for example `v0.3.0-win.alpha.1`) with the same key; its message repeats the commit, the tree and the three sums.
5. Tests the zip on Windows before publication, and says on which systems.
6. Uploads the six files to that one tag's GitHub release, downloads them back, and checks their sums, the signature and their sizes.
7. Gives each file's immutable address, `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`.
8. Checks that this site's file names, sizes, commands and fingerprint match the release.

<ArchifyDiagram name="download-release-checklist" />
