# Release Checklist

A release is complete when its artifacts, verification data, documentation, and installed behavior all describe the same version.

1. Upload the installer, portable archive, detached signatures, `SHA256SUMS`, and `SHA256SUMS.asc` to one GitHub release tag.
2. Publish the public key as `docs/public/romacs-windows.asc` without including private key material.
3. Record version, date, requirements, artifact URLs, sizes, issue destination, key user ID, and full fingerprint.
4. Use immutable release URLs of the form `https://github.com/fatfingererr/romacs-windows/releases/download/TAG/FILE`.
5. Verify the installer and portable archive in clean Windows environments.
6. Verify SHA-256, detached signatures, and the complete fingerprint using only published files.
7. Check that documentation filenames and commands exactly match the release assets.

```mermaid
flowchart LR
    Build[Build artifacts] --> Test[Test installed behavior]
    Test --> Sign[Sign artifacts and manifest]
    Sign --> Publish[Publish one release tag]
    Publish --> Verify[Verify from release downloads]
    Verify --> Docs[Match documentation to assets]
```
