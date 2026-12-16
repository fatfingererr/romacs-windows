# Download and Verification

Windows artifacts are distributed through GitHub Releases. Verification follows a chain from the artifact bytes to a checksum manifest, a detached signature, and a signing-key fingerprint.

```mermaid
flowchart LR
    Release[GitHub Release] --> Artifact[Installer or portable archive]
    Release --> Sums[SHA256SUMS]
    Release --> Signature[Detached signatures]
    Release --> Key[Public signing key]
    Artifact --> Hash[SHA-256 comparison]
    Sums --> Hash
    Hash --> Verify[Signature verification]
    Signature --> Verify
    Key --> Fingerprint[Full fingerprint comparison]
    Fingerprint --> Verify
```

**Reading path.**

1. [Artifact Types](/download/artifacts) explains installer, portable, source, and manifest files.
2. [SHA-256 Verification](/download/sha256) checks downloaded bytes.
3. [Signature Verification](/download/signatures) authenticates the artifact and manifest.
4. [Signing Key](/download/signing-key) explains fingerprint verification.
5. [Download FAQ](/download/faq) answers distribution questions.
6. [Release Checklist](/download/release-checklist) defines the maintainer contract.

**Distribution locations.** Use the [Windows repository releases](https://github.com/fatfingererr/romacs-windows/releases) for Windows artifacts and the [upstream releases](https://github.com/romacs-org/romacs/releases) for upstream artifacts.
